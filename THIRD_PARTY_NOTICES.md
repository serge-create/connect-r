# Third-Party Notices and Licensing

**Connect-R («Коннект-Р»)** is licensed under the **GNU General Public License v3.0 only (`GPL-3.0-only`)**.
See [LICENSE](LICENSE) for the full license text.

## Trademark & Unofficial Client Disclaimer

Connect-R is an **independent, unofficial, community-developed desktop client** written in Rust and Slint.
It is not affiliated with, endorsed by, sponsored by, or officially connected to **1C**, **Buhphone LLC**, or **1C-Connect**.
All product names, trademarks, and registered trademarks (including *1C-Connect* / *1С-Коннект*, *Windows*, etc.) are the property of their respective owners and are used solely to identify protocol compatibility.

All icons, illustrations, background patterns, and visual branding assets included in this repository (`crates/connect-r/assets/` and `crates/connect-r/ui/assets/`) are original works created specifically for Connect-R and licensed under `GPL-3.0-only`.

## Major Third-Party Components

This project links against or embeds the following open-source libraries (exact pinned versions are recorded in [Cargo.lock](Cargo.lock)):

| Component | Version | License | Role in Connect-R |
| --- | --- | --- | --- |
| **[Slint](https://slint.dev/)** (`slint`, `slint-build`) | 1.19.1 | `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` *(used under `GPL-3.0-only`)* | Native declarative GUI toolkit, software (`softbuffer`) and OpenGL (`femtovg`) renderers |
| **[SQLite3MultipleCiphers](https://github.com/utelle/SQLite3MultipleCiphers)** (`sqlite3mc-src`) | 2.x (crate `208`) | `MIT` (SQLite amalgamation: Public Domain) | Static C bridge for read-only import of encrypted legacy desktop session files |
| **[SQLite](https://www.sqlite.org/)** (`rusqlite` / `libsqlite3-sys` bundled) | 0.33 | `MIT` (SQLite: Public Domain) | Local WAL message, chat, and ticket cache |
| **[Tokio](https://tokio.rs/)** (`tokio`) | 1.43 | `MIT` | Asynchronous I/O runtime |
| **[reqwest](https://github.com/seanmonstar/reqwest)** + **[rustls](https://github.com/rustls/rustls)** | 0.12 | `MIT OR Apache-2.0` | HTTPS REST & FSApi client with native OS root certificates |
| **[tokio-tungstenite](https://github.com/snapview/tokio-tungstenite)** | 0.26 | `MIT` | XMPP over WebSocket (RFC 7395) transport |
| **[Serde](https://serde.rs/)** (`serde`, `serde_json`) | 1.0 | `MIT OR Apache-2.0` | JSON serialization/deserialization |
| **[roxmltree](https://github.com/RazrFalcon/roxmltree)** | 0.20 | `MIT OR Apache-2.0` | XMPP stanza XML parsing |
| **[keyring](https://github.com/hwchen/keyring-rs)** | 3.6 | `MIT OR Apache-2.0` | OS secure credential storage (Windows Credential Manager, macOS Keychain, Linux Secret Service) |
| **[image](https://github.com/image-rs/image)** | 0.25 | `MIT OR Apache-2.0` | Image decoding, thumbnail generation, and headless snapshot verification |
| **[rodio](https://github.com/RustAudio/rodio)** | 0.20 | `MIT OR Apache-2.0` | Audio attachment playback |
| **[qrcode](https://github.com/kennytm/qrcode-rust)** | 0.14 | `MIT OR Apache-2.0` | Login QR code matrix generation |
| **[tray-icon](https://github.com/tauri-apps/tray-icon)** | 0.19 | `MIT OR Apache-2.0` | System tray icon and menu |
| **[tauri-winrt-notification](https://github.com/tauri-apps/winrt-notification)** | 0.7 | `MIT OR Apache-2.0` | Native Windows Toast notifications |
| **[rfd](https://github.com/PolyMeilex/rfd)** | 0.15 | `MIT` | Native file open/save dialogs |
| **[arboard](https://github.com/1Password/arboard)** | 3.4 | `MIT OR Apache-2.0` | Clipboard text and image access |
| **[open](https://github.com/Byron/open-rs)** | 5.x | `MIT` | Opening links and files with system handlers |
| **[chrono](https://github.com/chronotope/chrono)**, **[uuid](https://github.com/uuid-rs/uuid)**, **[url](https://github.com/servo/rust-url)**, **[thiserror](https://github.com/dtolnay/thiserror)**, **[tracing](https://github.com/tokio-rs/tracing)**, **[base64](https://github.com/marshallpierce/rust-base64)**, **[md-5](https://github.com/RustCrypto/hashes)**, **[bytes](https://github.com/tokio-rs/bytes)**, **[tempfile](https://github.com/Stebalien/tempfile)** | see `Cargo.lock` | `MIT OR Apache-2.0` | Core Rust utilities, date/time, URLs, hashing, logging, and temp files |
| **[windows-sys](https://github.com/microsoft/windows-rs)** | 0.59 | `MIT OR Apache-2.0` | Windows Win32 API bindings (DWM, taskbar badge, single-instance guard, idle tracking) |
| **[winresource](https://github.com/mxre/winres)** | 0.1 | `MIT` | Embedding Windows `.ico`, manifest, and `VERSIONINFO` resources at build time |

## Full Dependency Tree

The complete list of direct and transitive Cargo crates and their exact versions is locked in [Cargo.lock](Cargo.lock). You can inspect every crate's license locally with `cargo metadata` or `cargo-about`.
