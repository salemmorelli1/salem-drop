# Direct transfer sessions

This interface connects two computers running SalemDrop. For iPhone Files, follow the [folder guide](iphone.md) instead. Examples use Git Bash and the Windows binary. Omit `.exe` on Linux.

## Host

In a new folder containing the executable and a test file, run the following. Omit `--offer` to receive only.

```bash
./salem-drop.exe serve --offer "sample.pdf"
```

This listens only on loopback. For two machines on your own private network, replace the example address with the host PC's actual private IPv4 address. Use a trusted private network that already allows the connection. There is no port forwarding, firewall automation or discovery.

```bash
./salem-drop.exe serve --bind 192.168.1.20:45833 --seconds 900 --offer "sample.pdf"
```

The host takes a private snapshot of each offer before printing **Ready**. Keep this terminal open. Pass the generated `session.ticket` file to the other computer privately using a trusted channel such as a personal USB drive. Each person with that file can read the selected snapshots and submit pending files until the server stops. Never publish a ticket, email it to unknown parties or put it in a shared directory.

## Peer

Use a separate machine or a second terminal. Replace the ticket path and ID below. For a one-computer experiment use `--home "$HOME/SalemDrop-TestPeer"` on each peer command to separate the data folders.

```bash
./salem-drop.exe peer "session.ticket" list
./salem-drop.exe peer "session.ticket" pull OFFER_ID
./salem-drop.exe peer "session.ticket" send "photo.jpg" "report.pdf"
```

Each line of `list` or `send` is an independent JSON receipt with `id`, `name`, `bytes` and `sha256`. A local pull is an explicit download. The peer checks the downloaded length and digest before saving in its own Received folder. Sending queues a copy for local approval on the host. If a batch fails, earlier successful items remain. Check the queue before retrying.

## Host approval and shutdown

In another host terminal, run `./salem-drop.exe pending`, then `./salem-drop.exe accept ID` or `./salem-drop.exe reject ID`. To end the session, press Ctrl+C in the server terminal. Otherwise it stops automatically when the timer expires, including any in-flight streams. The default is 900 seconds and the maximum is 3,600. Pending items survive shutdown. Delete any external copies of the ticket.

## Wire format

- Rustls negotiates TLS 1.3 over TCP with HTTP/1.1. Each session creates a fresh server key and self-signed certificate for the bound IP. The client trusts only the ticket certificate for that connection. The OS trust store is unchanged. Use a ticket from a known sender.
- Authentication uses a session bearer value in the Authorization header. It is generated independently from the certificate. The ticket contains both the certificate and bearer, plus the address and expiry. It does not contain the server signing key.
- One request per connection. The host accepts up to eight active connections. The TLS handshake and HTTP header each have a ten-second limit. Incoming body reads time out after 45 seconds of inactivity. The host stops all work at expiry.
- The socket accepts only loopback or private IPv4 peers. A private address is not proof of identity. Treat the ticket as a secret, including copies made during testing.

| Request | Response |
| --- | --- |
| `GET /v1/offers` | 200 and an array of current offer receipts |
| `GET /v1/offers/{id}` | 200, byte length, X-Content-SHA256 and attachment bytes for an exact offered ID |
| `PUT /v1/inbox/{name}` | 201 and one pending receipt. Use a percent-encoded UTF-8 filename, Content-Length and lowercase hexadecimal X-Content-SHA256. The body is raw file data. |

There is no remote endpoint for review, approval or deletion. Status 401 means authentication failed. 400 indicates an invalid name or digest, 411 missing size, 413 a size above 2 GiB, 422 a failed stream, integrity or storage check, and 429 an exhausted session allowance. The CLI can start additional sessions, so these are per-session limits.

## Failure boundaries

Review is a decision to save an already received private copy. It does not prevent disk use. A digest verifies bytes, not the trustworthiness of their content. Use your OS malware protections. No file is executed by the receiver.

The CLI uses a temporary staging directory and renames it into the queue after recording the digest. Ordinary errors and cancellations drop incomplete copies. A force kill or power failure can leave private temporary files. After all sessions are stopped, inspect leftover `.receiving-*`, `.salem-*.part` and `sessions/session-*` folders or files locally. Do not remove unreviewed queue entries. An interrupted transfer starts over. The protocol has no automatic retry or exactly-once delivery guarantee.

The private home must be on a local filesystem, owned by the current user and protected against other writers. Keep the exchange separate and restrict write access to trusted accounts. The folder adapter runs after an SMB copy, so SMB credentials, encryption, free space and session management are separate from the direct TLS service.
