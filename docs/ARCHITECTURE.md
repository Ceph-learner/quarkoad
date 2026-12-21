# Architecture

## Crate Dependency Graph

```mermaid
flowchart TD
    UI["apps/desktop (SolidJS 1.9 + Vite 6)"] --> TAURI["apps/desktop/src-tauri (Tauri v2)"]
    TAURI --> CRYPT["crates/vault-crypt"]
    TAURI --> STORE["crates/vault-store"]
    TAURI --> PLAYER["crates/player-engine"]
    TAURI -. "M2+" .-> CLIENT["crates/quark-client"]
    TAURI -. "M3+" .-> TRANSFER["crates/transfer-manager"]
    TAURI -. "M4+" .-> PROXY["crates/stream-proxy"]

    TRANSFER --> CRYPT
    TRANSFER --> CLIENT
    TRANSFER --> STORE

    PROXY --> CRYPT
    PROXY --> CLIENT

    DAEMON["crates/dev-daemon (Linux UI dev)"]
```

## Core Security Boundaries

1. **Client-Side Encryption (`vault-crypt`)**: Only ciphertext bytes and encrypted filenames leave the user's PC. Key material uses `zeroize` on drop.
2. **Credential Storage (`vault-store`)**: Cookies (`__pus`, `__puus`), master passwords, and salts are abstracted behind `CredentialStore`, targeting Windows Credential Manager / DPAPI via `keyring` (`windows-native`). Secrets are never persisted to SQLite, logs, or config files.
3. **Log Redaction (`quark-client`)**: Sensitive headers, cookies, tokens, and tickets are masked via `redact_secret()` before tracing output.
4. **Loopback Decryption Proxy (`stream-proxy`)**: Strictly validates binding to `127.0.0.1` on an ephemeral port with a per-launch CSPRNG path token. L2 disk cache stores **ciphertext chunks only** — plaintext never touches disk.
5. **Dynamic Player Engine (`player-engine`)**: Loads LGPL-2.1+ `libmpv-2.dll` dynamically via `libloading` so it remains user-replaceable and never statically linked.

## Transparent WebView2 + Native HWND Composition (Target: M5)

On Windows, the Tauri v2 main window sets `transparent: true` and renders the SolidJS HUD with CSS transparency over a child Win32 `HWND` driven by `libmpv --wid=<hwnd> --vo=gpu-next --hwdec=auto-safe`. Glassmorphism (`backdrop-filter`) is restricted to floating bars, control capsules, and dialogs—never applied across poster grid cards.
