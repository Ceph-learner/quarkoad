use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use vault_crypt::{
    ciphertext_size, ciphertext_span_for_plaintext_range, decrypt_chunk, export_rclone_conf,
    generate_random_salt, obscure, reveal, DecryptingReader, EncryptingReader, FilenameEncoding,
    VaultCipher, CHUNK_DATA_SIZE,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("quarkoad-m1-{prefix}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir under TMPDIR");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn find_rclone() -> PathBuf {
    if let Ok(explicit) = std::env::var("RCLONE_BIN") {
        let p = PathBuf::from(explicit);
        assert!(p.is_file(), "RCLONE_BIN does not point to a file: {p:?}");
        return p;
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("rclone");
            if candidate.is_file() {
                return candidate;
            }
        }
    }

    let deck_default = PathBuf::from("/home/deck/workspace/.quarkoad-build/bin/rclone");
    assert!(
        deck_default.is_file(),
        "rclone binary not found in RCLONE_BIN, PATH, or {deck_default:?}"
    );
    deck_default
}

fn deterministic_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push((state & 0xFF) as u8);
    }
    out
}

fn collect_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(cur).expect("read_dir") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path
                    .strip_prefix(base)
                    .expect("strip prefix")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&path).expect("read file"));
            }
        }
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn run_rclone(rclone: &Path, args: &[&str]) -> String {
    let output = Command::new(rclone)
        .args(args)
        .output()
        .expect("spawn rclone");
    assert!(
        output.status.success(),
        "rclone {args:?} failed ({}):\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf8 stdout")
}

#[test]
fn obscure_and_reveal_match_official_rclone() {
    let rclone = find_rclone();
    let samples = [
        "",
        "a",
        "quarkoad-password-2026!",
        "hello-quarkoad-测试中文密码",
        &"Z9!@".repeat(25),
    ];

    for sample in samples {
        let ours = obscure(sample).expect("obscure");
        let rclone_revealed = run_rclone(&rclone, &["reveal", "--", &ours]);
        assert_eq!(rclone_revealed.trim_end_matches(['\r', '\n']), sample);

        let rclone_obscured = run_rclone(&rclone, &["obscure", "--", sample]);
        let our_revealed =
            reveal(rclone_obscured.trim_end_matches(['\r', '\n'])).expect("our reveal");
        assert_eq!(our_revealed, sample);
    }
}

#[test]
fn bidirectional_crypt_matrix_with_official_rclone() {
    let rclone = find_rclone();
    let long_cn_path =
        "2026年度旅行/北京_故宫_4K_HDR_杜比视界_第01集_最终剪辑版_超长中文测试文件名.mp4";
    let fixtures: [(&str, usize); 6] = [
        ("empty.bin", 0),
        ("one.dat", 1),
        ("boundary_65535.bin", 65_535),
        ("boundary_65536.bin", 65_536),
        ("boundary_65537.bin", 65_537),
        (long_cn_path, 300_000),
    ];

    let custom_salt = generate_random_salt().expect("random salt");
    let cases = [
        (FilenameEncoding::Base32Hex, Some(custom_salt.as_str())),
        (FilenameEncoding::Base32Hex, None),
        (FilenameEncoding::Base64Url, Some(custom_salt.as_str())),
        (FilenameEncoding::Base64Url, None),
    ];

    for (case_idx, (encoding, salt)) in cases.into_iter().enumerate() {
        let tmp = TempDirGuard::new(&format!("matrix-{case_idx}"));
        let password = "Quarkoad-Test-Password-测试!2026";
        let cipher = VaultCipher::new(password, salt, encoding).expect("cipher");

        // Direction A: Quarkoad encrypt -> rclone decrypt
        let enc_a = tmp.path().join("enc_from_quarkoad");
        let dec_a = tmp.path().join("dec_by_rclone");
        fs::create_dir_all(&enc_a).unwrap();
        fs::create_dir_all(&dec_a).unwrap();

        let mut expected = BTreeMap::new();
        for (idx, (rel_path, size)) in fixtures.iter().enumerate() {
            let plain = deterministic_bytes((case_idx * 100 + idx) as u64, *size);
            let enc_rel = cipher.encrypt_path(rel_path).expect("encrypt path");
            assert_ne!(enc_rel, *rel_path);
            let out_file = enc_a.join(&enc_rel);
            fs::create_dir_all(out_file.parent().unwrap()).unwrap();

            let mut reader =
                EncryptingReader::new_random(std::io::Cursor::new(&plain), cipher.clone())
                    .expect("enc reader");
            let mut ct = Vec::new();
            reader.read_to_end(&mut ct).expect("encrypt stream");
            assert_eq!(ct.len() as u64, ciphertext_size(*size as u64));
            fs::write(&out_file, ct).unwrap();

            expected.insert((*rel_path).to_owned(), plain);
        }

        let conf_a = tmp.path().join("rclone-a.conf");
        let conf_a_text =
            export_rclone_conf("vault", &enc_a.to_string_lossy(), password, salt, encoding)
                .expect("export conf");
        fs::write(&conf_a, conf_a_text).unwrap();

        run_rclone(
            &rclone,
            &[
                "--config",
                conf_a.to_str().unwrap(),
                "copy",
                "vault:",
                dec_a.to_str().unwrap(),
            ],
        );

        let actual_a = collect_files(&dec_a);
        assert_eq!(
            actual_a.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>(),
            "Direction A filenames mismatch for encoding={encoding:?} salt={}",
            salt.is_some()
        );
        for (name, exp_bytes) in &expected {
            assert_eq!(
                actual_a.get(name).unwrap(),
                exp_bytes,
                "Direction A bytes mismatch for {name}"
            );
        }

        // Direction B: rclone encrypt -> Quarkoad decrypt (including random Seek + range slice)
        let src_b = tmp.path().join("src_for_rclone");
        let enc_b = tmp.path().join("enc_from_rclone");
        fs::create_dir_all(&src_b).unwrap();
        fs::create_dir_all(&enc_b).unwrap();

        for (rel_path, exp_bytes) in &expected {
            let p = src_b.join(rel_path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, exp_bytes).unwrap();
        }

        let conf_b = tmp.path().join("rclone-b.conf");
        let conf_b_text =
            export_rclone_conf("vault", &enc_b.to_string_lossy(), password, salt, encoding)
                .expect("export conf b");
        fs::write(&conf_b, conf_b_text).unwrap();

        run_rclone(
            &rclone,
            &[
                "--config",
                conf_b.to_str().unwrap(),
                "copy",
                src_b.to_str().unwrap(),
                "vault:",
            ],
        );

        let encrypted_on_disk = collect_files(&enc_b);
        assert_eq!(encrypted_on_disk.len(), expected.len());

        let mut actual_b = BTreeMap::new();
        for (enc_rel, ct_bytes) in &encrypted_on_disk {
            let dec_rel = cipher.decrypt_path(enc_rel).expect("decrypt path");
            let file_path = enc_b.join(enc_rel);
            let f = File::open(&file_path).unwrap();
            let mut dec = DecryptingReader::new(f, cipher.clone(), ct_bytes.len() as u64)
                .expect("open decrypt");
            let mut plain = Vec::new();
            dec.read_to_end(&mut plain).expect("read decrypted");
            actual_b.insert(dec_rel, plain);
        }
        assert_eq!(actual_b, expected, "Direction B mismatch for {encoding:?}");

        // Verify O(1) Seek & ciphertext_span_for_plaintext_range on the 300,000B rclone-encrypted file
        if case_idx == 0 {
            let enc_long = cipher.encrypt_path(long_cn_path).unwrap();
            let ct_path = enc_b.join(&enc_long);
            let ct_bytes = fs::read(&ct_path).unwrap();
            let exp_bytes = expected.get(long_cn_path).unwrap();

            let mut reader = DecryptingReader::new(
                File::open(&ct_path).unwrap(),
                cipher.clone(),
                ct_bytes.len() as u64,
            )
            .unwrap();

            let checks: &[(SeekFrom, usize)] = &[
                (SeekFrom::Start(0), 1),
                (SeekFrom::Start(1), 17),
                (SeekFrom::Start(15), 4096),
                (SeekFrom::Start(65_535), 2),
                (SeekFrom::Start(65_536), 64),
                (SeekFrom::Start(65_537), 70_000),
                (SeekFrom::Start(131_071), 50),
                (SeekFrom::Start(131_072), 16),
                (SeekFrom::Start(131_073), 4096),
                (SeekFrom::Start(200_000), 12_345),
                (SeekFrom::Start(299_999), 1),
                (SeekFrom::Start(300_000), 0),
                (SeekFrom::End(-1), 1),
                (SeekFrom::End(-65_537), 1000),
                (SeekFrom::Start(100_000), 100),
                (SeekFrom::Current(-1_000), 256),
                (SeekFrom::Current(50_000), 512),
                (SeekFrom::Start(0), 70_000),
            ];

            for (seek_from, read_len) in checks {
                let pos = reader.seek(*seek_from).expect("seek") as usize;
                let mut buf = vec![0u8; *read_len];
                let mut filled = 0;
                while filled < *read_len && pos + filled < exp_bytes.len() {
                    let n = reader.read(&mut buf[filled..]).expect("read");
                    if n == 0 {
                        break;
                    }
                    filled += n;
                }
                assert_eq!(
                    &buf[..filled],
                    &exp_bytes[pos..pos + filled],
                    "seek {seek_from:?} read_len={read_len} mismatch at pos={pos}"
                );
            }

            // Invalid seeks must fail
            assert!(reader.seek(SeekFrom::End(1)).is_err());
            assert!(reader.seek(SeekFrom::Start(300_001)).is_err());
            reader.seek(SeekFrom::Start(0)).unwrap();
            assert!(reader.seek(SeekFrom::Current(-1)).is_err());

            // Verify raw ciphertext span + decrypt_chunk across 1, 2, and 3 chunks
            let mut initial_nonce = [0u8; 24];
            initial_nonce.copy_from_slice(&ct_bytes[8..32]);
            let ranges: &[(u64, u64)] = &[
                (0, 0),
                (500, 1024),
                (65_530, 65_540),
                (65_536, 196_607),
                (100_000, 299_999),
            ];
            for (start, end_incl) in ranges {
                let span =
                    ciphertext_span_for_plaintext_range(*start, *end_incl, exp_bytes.len() as u64)
                        .expect("span");
                let slice = &ct_bytes
                    [span.ciphertext_start as usize..=span.ciphertext_end_inclusive as usize];

                let mut assembled = Vec::new();
                let mut offset = 0usize;
                for block in span.start_block..=span.end_block_inclusive {
                    let block_plain_len = (exp_bytes.len() as u64 - block * CHUNK_DATA_SIZE as u64)
                        .min(CHUNK_DATA_SIZE as u64)
                        as usize;
                    let block_ct_len = 16 + block_plain_len;
                    let dec_block = decrypt_chunk(
                        cipher.keys(),
                        &initial_nonce,
                        block,
                        &slice[offset..offset + block_ct_len],
                    )
                    .expect("decrypt raw chunk");
                    assembled.extend_from_slice(&dec_block);
                    offset += block_ct_len;
                }
                assert_eq!(offset, slice.len());
                let want_len = (*end_incl - *start + 1) as usize;
                assert_eq!(
                    &assembled[span.first_block_skip..span.first_block_skip + want_len],
                    &exp_bytes[*start as usize..=*end_incl as usize]
                );
            }

            // Sanity-check wrong salt fails
            let wrong_salt = VaultCipher::new(password, Some("wrong-salt"), encoding).unwrap();
            let mut wrong_dec = DecryptingReader::new(
                File::open(&ct_path).unwrap(),
                wrong_salt,
                ct_bytes.len() as u64,
            )
            .unwrap();
            assert!(wrong_dec.read_to_end(&mut Vec::new()).is_err());

            // Ensure file handle closed cleanly before next iteration
            let mut dummy = File::open(&ct_path).unwrap();
            let mut magic = [0u8; 8];
            dummy.read_exact(&mut magic).unwrap();
            assert_eq!(&magic, b"RCLONE\0\0");
        }
    }
}
