# SalemDrop

[![Windows and Linux](https://github.com/salemmorelli1/salem-drop/actions/workflows/ci.yml/badge.svg)](https://github.com/salemmorelli1/salem-drop/actions/workflows/ci.yml)

Move a file on a private network, review the incoming copy and verify its contents before saving. This is the **Phase 2 Rust command-line engine** for a Windows and iPhone transfer project.

| I have | Start here | How it works |
| --- | --- | --- |
| An iPhone and Windows PC | [Files guide](docs/iphone.md) | iOS Files connects to a dedicated Windows SMB share. SalemDrop stages completed files and publishes selected copies. |
| Two computers | [Direct session guide](docs/protocol.md) | Both run SalemDrop. A short-lived ticket authorizes TLS 1.3 uploads and downloads. |
| One computer | Run `self-test` below | A temporary host and client exchange a sample over loopback, then check the two folder directions. |

The two transports are independent. An iPhone running Files uses the first row. It cannot read a SalemDrop ticket. Native AirDrop discovery, a desktop GUI, Shortcuts, browser pairing and partial transfer resume are outside this release. No custom Wi-Fi driver, background service or cloud account is required.

## Run on Windows

1. Sign in to GitHub. Open the latest successful [Transfer checks run](https://github.com/salemmorelli1/salem-drop/actions/workflows/ci.yml) on `main`.
2. Under **Artifacts**, download **SalemDrop-Windows-x64**. Extract the ZIP to a new folder. This is an unsigned development build. Review the source or build it yourself if Windows blocks execution. Keep Windows security protections enabled.
3. Open Git Bash in that folder. The command below checks the binary, runs a local transfer test if the checksum matches and exits automatically.

```bash
sha256sum -c SHA256SUMS.txt && ./salem-drop.exe self-test
```

Expect three PASS lines. This exercises the binary on your computer without changing network settings or accessing personal files. The checksum checks extraction against the packaged digest. Use GitHub's artifact digest for archive verification.

For the first iPhone transfer, open [docs/iphone.md](docs/iphone.md) in the extracted folder. It explains how to prepare the exchange, connect through Files, test a copy and disconnect.

### Build from source

Install stable Rust with Cargo. Windows developers should use the x64 MSVC toolchain with the Visual Studio C++ build tools and Windows SDK. Linux needs a C compiler and standard build tools.

```bash
git clone https://github.com/salemmorelli1/salem-drop.git
cd salem-drop
cargo build --release --locked
cargo run --release --locked -- self-test
```

In an existing clean checkout, use `git pull --ff-only`. Windows Git Bash users can run `bash scripts/windows.sh` to build and test or `bash scripts/windows.sh paths` to see their folders. Source builds put the executable in `target/release`.

## How a file arrives

A pending item is a private copy awaiting review. Incoming files already consume disk space at this point. Run these commands from the folder containing the binary. On Windows use `./salem-drop.exe`.

```bash
./salem-drop pending
./salem-drop accept TRANSFER_ID
./salem-drop paths
```

Replace `TRANSFER_ID` with the 32-character ID shown by `pending`. To discard a pending copy, use `./salem-drop reject TRANSFER_ID`. Only the local CLI makes these decisions. Explicit `peer pull` and `files publish` commands already express consent to save a copy.

- The private data folder defaults to `%LOCALAPPDATA%\SalemDrop` on Windows or `~/.local/share/salem-drop` on Linux. Keep it outside the shared folder and source checkout. `--home` selects another private local directory.
- Approved files go in `Received`. Duplicate names receive a numbered suffix. SalemDrop never opens the file for you.
- Each copy streams in bounded memory. The application checks the byte count and computes SHA-256. An independent sender digest is available for direct transfers. In Files mode the first digest covers the file that has already arrived in Windows.
- Limits are 2 GiB per file, 100 offers totaling 4 GiB, and 100 validated upload attempts totaling 4 GiB per direct session. Allocate space for staging and final copies. The Windows share itself has separate operating system permissions and capacity limits.
- Eligible extensions include JPG, JPEG, PNG, HEIC, HEIF, DNG, AVIF, GIF, WebP, TIFF, TIF, MOV, M4V, MP4, WAV, MP3, M4A, PDF, TXT, CSV, DOCX, XLSX and PPTX. Files use UTF-8 names up to 180 bytes. Windows device names, hidden names, path separators and control characters are refused. Passing an extension check does not establish file safety.

## Verify a checkout

```bash
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --locked --release
python tests/system.py
```

The Python 3.10+ suite uses the standard library to check the release binary and TLS interoperability. Windows and Linux CI set `SALEM_LARGE=1` to transfer a synthetic 1 GiB file in each direction over loopback. To repeat that test locally, run `SALEM_LARGE=1 python tests/system.py` in Bash with at least 4 GiB of free temporary space. Lab tests cannot measure your wireless throughput. See [device validation](docs/iphone.md#device-checklist) before relying on the program for original photos.

## Project layout

| Module | Responsibility |
| --- | --- |
| `src/store.rs` | Private staging, streaming hashes, decision lock and collision-safe saves |
| `src/model.rs` | Portable names, limits and receipts |
| `src/net` | Direct TLS client, server and session tickets |
| `src/files.rs` | Local folder adapter for a preconfigured share |
| `src/verify.rs` | One-command self-test |
| `tests` | Rust regression and cross-process interoperability tests |

Phase 2 is an independent implementation. It includes no NekoDrop driver, Apple credentials or AirDrop protocol code. Treat the CLI as a development build and keep original files backed up.
