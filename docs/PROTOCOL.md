# Protocol Specification

## 1. `rclone crypt` Compatible Format (`crates/vault-crypt`)

- **Cipher**: **XSalsa20-Poly1305** (NaCl SecretBox) — never AES-CTR.
- **KDF**: `scrypt(password_utf8, salt_bytes, N=16384, r=8, p=1, dkLen=80)`
  - Empty salt falls back to rclone's default 16-byte salt:
    `[0xA8, 0x0D, 0xF4, 0x3A, 0x8F, 0xBD, 0x03, 0x08, 0xA7, 0xCA, 0xB8, 0x3E, 0x58, 0x1F, 0x86, 0xB1]`
  - Key split: `data_key = out[0..32]`, `name_key = out[32..64]`, `name_tweak = out[64..80]`.
- **File Layout**:
  - Header (`32 B`): magic `b"RCLONE\x00\x00"` (8 B) + CSPRNG `initial_nonce` (24 B).
  - Chunks: `65,536 B` (64 KiB) plaintext max per chunk; encrypted as `16 B Poly1305 MAC + ciphertext` (`65,552 B` full chunk).
  - Nonce increment: chunk `i` (0-indexed) adds `i` to `initial_nonce` in 24-byte **little-endian** order with carry.
  - Ciphertext size: `C_size = 32 + ceil(P_size / 65536) * 16 + P_size`.
  - O(1) seek: plaintext offset `P_off` maps to `block_idx = P_off / 65536`, `in_block = P_off % 65536`, ciphertext start `32 + block_idx * 65552`.
- **Standard Filename Encryption**:
  - Split path by `/`, PKCS#7 pad each segment to a multiple of 16 bytes, encrypt with **AES-256-EME** (`name_key`, `name_tweak`), encode as lowercase unpadded `base32hex` (default) or optional unpadded `base64url`.
  - Decrypted decoded buffer validation: non-empty, multiple of 16 bytes, `<= 2048 B`.

## 2. Quark Drive API Overview (`crates/quark-client`, planned M2–M3)

- **QR Login**:
  - `GET https://uop.quark.cn/cas/ajax/getTokenForQrcodeLogin`
  - Poll `GET https://uop.quark.cn/cas/ajax/getServiceTicketByQrcodeToken` every 1.5s
  - Exchange cookie `GET https://pan.quark.cn/account/info?st=<service_ticket>&lw=scan`
  - Member/quota `GET https://drive-pc.quark.cn/1/clouddrive/member?pr=ucpro&fr=pc&fetch_subscribe=true`
- **WebView Fallback**: Embedded Tauri window opening `https://pan.quark.cn`, reading cookies via `webview.cookies_for_url(...)`.
- **PC Download Link**: `POST https://drive-pc.quark.cn/1/clouddrive/file/download?pr=ucpro&fr=pc&sys=win32&ve=2.5.56&ut=&guid=`
- **Streaming Multipart Upload**: `pre` → `update/hash` → `upload/auth` → OSS part `PUT` → `CompleteMultipartUpload` XML → `upload/finish` (with persisted `initial_nonce` and part `ETag`s in SQLite).
