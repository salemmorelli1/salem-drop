"""End-to-end CLI tests using Python's independent TLS implementation. Python 3.10+."""
from __future__ import annotations

import contextlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXE = ROOT / "target/release" / ("salem-drop.exe" if os.name == "nt" else "salem-drop")


def run(home, *args, fail=False):
    proc = subprocess.run(
        [EXE, "--home", home, *args],
        text=True, encoding="utf-8", capture_output=True, timeout=300,
    )
    if bool(proc.returncode) != fail:
        raise AssertionError(f"Unexpected exit {proc.returncode}. {proc.stderr}")
    return proc.stdout.strip()


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(256 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


@contextlib.contextmanager
def serve(home, *offers, seconds=120):
    bind = os.environ.get("SALEM_TEST_IP", "127.0.0.1")
    args = [EXE, "--home", home, "serve", "--bind", bind + ":0", "--seconds", str(seconds)]
    for path in offers:
        args.extend(["--offer", path])
    with subprocess.Popen(args, stdout=subprocess.PIPE, text=True, encoding="utf-8") as proc:
        try:
            assert proc.stdout.readline().startswith("Address  ")
            message = proc.stdout.readline()
            assert message.startswith("Private ticket  ")
            path = Path(message.split("  ", 1)[1].strip())
            assert proc.stdout.readline().startswith("Ready for ")
            yield proc, path, json.loads(path.read_text(encoding="utf-8"))
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)


def api(ticket, method, route, body=None, *, authorized=True, headers=None):
    # Only trust the certificate in this temporary, private ticket.
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_3
    ctx.load_verify_locations(cadata=ssl.DER_cert_to_PEM_cert(bytes.fromhex(ticket["certificate"])))
    host, port = ticket["address"].split(":")
    conn = http.client.HTTPSConnection(host, int(port), context=ctx, timeout=10)
    h = dict(headers or {})
    if authorized:
        h["Authorization"] = "Bearer " + ticket["token"]
    try:
        conn.request(method, route, body, h)
        response = conn.getresponse()
        return response.status, response.read()
    finally:
        conn.close()


class Transfers(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.base = Path(root.name)
        self.pc = self.base / "host"
        self.peer = self.base / "client"

    def test_startup_and_closed_defaults(self):
        self.assertIn("Local self-test complete", run(self.pc, "self-test"))
        self.assertFalse(self.pc.exists())
        for addr in ["0.0.0.0:0", "8.8.8.8:0", "[::]:0"]:
            run(self.pc, "serve", "--bind", addr, fail=True)

    def test_interoperability_and_rejections(self):
        with serve(self.pc) as (_, path, t):
            route = "/v1/inbox/Beach%20day.HEIC"
            data = b"example-media"
            sha = hashlib.sha256(data).hexdigest()
            h = {"X-Content-SHA256": sha}
            self.assertEqual(api(t, "GET", "/v1/offers", authorized=False)[0], 401)
            self.assertEqual(api(t, "PUT", route, data, authorized=False, headers=h)[0], 401)
            self.assertEqual(api(dict(t, token="0"*64), "GET", "/v1/offers")[0], 401)
            self.assertEqual(api(t, "GET", "/v1/offers/unknown")[0], 404)
            for name in ("..%2Fbad.txt", "C%3Aevil.txt", "test.exe", "con.txt"):
                self.assertEqual(api(t, "PUT", "/v1/inbox/" + name, data, headers=h)[0], 400)
            self.assertEqual(api(t, "PUT", route, data)[0], 400)
            self.assertEqual(api(t, "PUT", route, b"bad", headers=h)[0], 422)
            self.assertEqual(api(t, "PUT", route, b"", headers={**h, "Content-Length": str(2**31+1)})[0], 413)
            self.assertFalse(run(self.pc, "pending"))
            code, receipt = api(t, "PUT", route, data, headers=h)
            self.assertEqual(code, 201)
            r = json.loads(receipt)
            self.assertEqual((r["sha256"], r["name"]), (sha, "Beach day.HEIC"))
            self.assertEqual(json.loads(run(self.pc, "pending")), r)
            self.assertFalse(any((self.pc / "Received").iterdir()))
            self.assertEqual(api(t, "POST", "/v1/accept/" + r["id"], b"")[0], 404)
            run(self.pc, "accept", r["id"])
            self.assertEqual((self.pc / "Received" / r["name"]).read_bytes(), data)
            self.assertNotIn(t["token"], run(self.peer, "peer", path, "list"))

    def test_send_and_pull_snapshots(self):
        sample = self.base / "Page 1.pdf"
        sample.write_bytes(b"first version")
        video = self.base / "clip.mov"
        video.write_bytes(bytes(range(256)) * 8193)
        with serve(self.pc, sample) as (_, ticket, _):
            sample.write_bytes(b"changed")
            peer = ("peer", ticket)
            item = json.loads(run(self.peer, *peer, "list"))
            run(self.peer, *peer, "pull", item["id"])
            self.assertEqual((self.peer / "Received" / sample.name).read_bytes(), b"first version")
            receipts = [json.loads(x) for x in run(self.peer, *peer, "send", video, sample).splitlines()]
            self.assertEqual(len(receipts), 2)
            for r in receipts:
                run(self.pc, "accept", r["id"])
                self.assertEqual(digest(self.pc / "Received" / r["name"]), digest(self.base / r["name"]))

    def test_wrong_certificate_and_expiry(self):
        with serve(self.pc, seconds=4) as (proc, path, t):
            with serve(self.peer) as (_, _, other):
                broken = self.base / "wrong.ticket"
                broken.write_text(json.dumps(dict(t, certificate=other["certificate"])))
                run(self.peer,"peer",broken,"list",fail=True)
                with self.assertRaises(ssl.SSLCertVerificationError):
                    api(dict(t, certificate=other["certificate"]), "GET", "/v1/offers")
            copied = self.base / "copy.ticket"
            copied.write_bytes(path.read_bytes())
            proc.wait(timeout=12)
            self.assertEqual(proc.returncode, 0)
            self.assertFalse(path.exists())
            run(self.peer, "peer", copied, "list", fail=True)

    def test_files_hand_off(self):
        exchange = self.base / "phone"
        f = ("files", exchange)
        run(self.pc, *f, "init")
        sample = self.base / "photo.heic"
        sample.write_bytes(b"picture")
        run(self.pc, *f, "publish", sample)
        self.assertEqual((exchange / "From PC" / sample.name).read_bytes(), sample.read_bytes())
        received = exchange / "To PC" / sample.name
        received.write_bytes(b"different")
        self.assertEqual(run(self.pc,*f,"list"), sample.name)
        entry = json.loads(run(self.pc,*f,"import",sample.name))
        run(self.pc,"reject",entry["id"])
        self.assertEqual(received.read_bytes(), b"different")
        self.assertFalse(run(self.pc,"pending"))

    @unittest.skipUnless(os.environ.get("SALEM_LARGE") == "1", "set SALEM_LARGE=1 for 1 GiB")
    def test_gibibyte(self):
        video = self.base / "large.mov"
        with video.open("wb") as f:
            f.write(b"synthetic transfer fixture")
            f.seek(1024**3 - 5)
            f.write(b"final")
        expected = digest(video)
        with serve(self.pc, seconds=420) as (_, ticket, _):
            r = json.loads(run(self.peer, "peer", ticket, "send", video))
            self.assertEqual((r["sha256"],r["bytes"]), (expected, 1024**3))
            run(self.pc,"accept",r["id"])
            received = self.pc / "Received" / video.name
            self.assertEqual(digest(received), expected)
            received.unlink()
        with serve(self.pc, video, seconds=420) as (_, ticket, _):
            offer = json.loads(run(self.peer, "peer", ticket, "list"))
            run(self.peer, "peer", ticket, "pull", offer["id"])
            self.assertEqual(digest(self.peer / "Received" / video.name),expected)


if __name__ == "__main__":
    unittest.main(verbosity=2)
