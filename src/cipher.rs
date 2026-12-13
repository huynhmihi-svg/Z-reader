//! Giải mã dữ liệu ứng dụng chat: lớp SQLCipher trên file .db và lớp XOR trên nội dung.

use aes::Aes256;
use cbc::cipher::{block_padding::NoPadding, BlockDecryptMut, KeyIvInit};
use pbkdf2::pbkdf2_hmac;
use sha2::Sha512;
use std::fs;
use std::path::Path;

type Aes256CbcDec = cbc::Decryptor<Aes256>;

pub const MAGIC: &[u8] = b"SQLite format 3\0";
pub const PAGE: usize = 4096;
pub const RESERVE: usize = 80;
pub const IV_OFF: usize = PAGE - RESERVE;
pub const BODY: usize = PAGE - RESERVE;
/// Khoá mặc định của phiên bản ứng dụng đang dùng, KHÔNG nằm trong mã nguồn.
///
/// Truyền lúc build để exe dùng được ngay khi ứng dụng chưa mở:
///     set ZREADER_DEFAULT_PASS=<32 hex>
///     cargo build --release
///
/// Không truyền thì công cụ lấy khoá từ tham số --pass, biến ZREADER_PASS,
/// hoặc quét bộ nhớ tiến trình ứng dụng đang chạy.
pub fn default_pass() -> Option<&'static str> {
    option_env!("ZREADER_DEFAULT_PASS")
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Decrypted,
    AlreadyPlain,
    Skipped,
}

/// XOR theo UTF-16 code unit — đúng như `charCodeAt()` của JS.
/// Ký tự ngoài BMP chiếm 2 code unit, nên nếu XOR theo `char` sẽ lệch khoá.
pub fn xor_utf16(s: &str, key: &str) -> String {
    let k: Vec<u16> = key.encode_utf16().collect();
    if k.is_empty() {
        return s.to_string();
    }
    let out: Vec<u16> = s
        .encode_utf16()
        .enumerate()
        .map(|(i, cu)| cu ^ k[i % k.len()])
        .collect();
    match String::from_utf16(&out) {
        Ok(v) => v,
        Err(_) => String::from_utf16_lossy(&out),
    }
}

fn json_unescape(s: &str) -> String {
    if s.starts_with('"') {
        if let Ok(v) = serde_json::from_str::<String>(s) {
            return v;
        }
        let t = s.trim_matches('"');
        return t.to_string();
    }
    s.to_string()
}

/// Giải mã một trường nội dung: bỏ escape JSON -> XOR -> bỏ escape lần nữa.
pub fn decrypt_field(raw: &str, key: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let s = json_unescape(raw);
    let d = xor_utf16(&s, key);
    if d.starts_with('"') {
        json_unescape(&d)
    } else {
        d
    }
}

fn derive_key(pass: &[u8], salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha512>(pass, salt, 256_000, &mut key);
    key
}

/// Kiểm tra nhanh một khoá có mở được file SQLCipher này không (chỉ giải mã trang 1).
/// File đã là SQLite sạch thì khoá nào cũng "đúng" nên trả về `None` — không đủ dữ kiện.
pub fn key_matches(src: &Path, pass: &[u8]) -> Option<bool> {
    use std::io::Read;
    let mut page = vec![0u8; PAGE];
    let mut f = fs::File::open(src).ok()?;
    f.read_exact(&mut page).ok()?;
    if &page[..16] == MAGIC {
        return None;
    }
    let key = derive_key(pass, &page[..16]);
    let iv = &page[IV_OFF..IV_OFF + 16];
    let mut buf = page[16..BODY].to_vec();
    let dec = Aes256CbcDec::new_from_slices(&key, iv).ok()?;
    let plain = dec.decrypt_padded_mut::<NoPadding>(&mut buf).ok()?;
    let page_size = u16::from_be_bytes([plain[0], plain[1]]) as usize;
    Some(
        page_size == PAGE
            && (1..=2).contains(&plain[2])
            && (1..=2).contains(&plain[3])
            && plain[4] as usize == RESERVE,
    )
}

/// Giải mã 1 file SQLCipher.
pub fn decrypt_file(src: &Path, dst: &Path, pass: &[u8]) -> Result<Outcome, String> {
    let raw = fs::read(src).map_err(|e| format!("read {src:?}: {e}"))?;
    if raw.len() < PAGE {
        return Ok(Outcome::Skipped);
    }
    if &raw[..16] == MAGIC {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(dst, &raw).map_err(|e| e.to_string())?;
        return Ok(Outcome::AlreadyPlain);
    }

    let key = derive_key(pass, &raw[..16]);
    let pages = raw.len() / PAGE;
    let mut out: Vec<u8> = Vec::with_capacity(pages * PAGE);

    for i in 0..pages {
        let page = &raw[i * PAGE..(i + 1) * PAGE];
        let iv = &page[IV_OFF..IV_OFF + 16];
        let mut buf: Vec<u8> = if i == 0 {
            page[16..BODY].to_vec()
        } else {
            page[0..BODY].to_vec()
        };
        let mut dec = Aes256CbcDec::new_from_slices(&key, iv)
            .map_err(|e| format!("AES init: {e}"))?;
        let plain = dec
            .decrypt_padded_mut::<NoPadding>(&mut buf)
            .map_err(|_| "CBC decrypt failed".to_string())?;
        if i == 0 {
            // Page 1: 16 byte đầu file là salt, nên phần giải mã được bắt đầu từ
            // offset 16 của header SQLite (page size, version, reserve...).
            // Phải kiểm tra Ở ĐÂY — không thể kiểm tra "SQLite format 3" vì chính
            // tool tự chèn magic vào, kiểu gì cũng khớp, khoá sai sẽ lọt.
            if plain.len() < 8 {
                return Err("wrong key (page 1 too short)".into());
            }
            let page_size = u16::from_be_bytes([plain[0], plain[1]]) as usize;
            let write_ver = plain[2];
            let read_ver = plain[3];
            let reserved = plain[4];
            if page_size != PAGE
                || !(1..=2).contains(&write_ver)
                || !(1..=2).contains(&read_ver)
                || reserved as usize != RESERVE
            {
                return Err(format!(
                    "wrong key (unexpected header: page_size={page_size} ver={write_ver}/{read_ver} \
                     reserve={reserved}, want {PAGE}/{RESERVE})"
                ));
            }
            out.extend_from_slice(MAGIC);
        }
        out.extend_from_slice(plain);
        out.extend_from_slice(&page[BODY..PAGE]);
    }

    if out.len() < 16 || &out[..16] != MAGIC {
        return Err("wrong key (magic mismatch)".into());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(dst, &out).map_err(|e| e.to_string())?;
    Ok(Outcome::Decrypted)
}

/// Tỉ lệ ký tự in được — dùng để phát hiện khoá sai.
pub fn printable_ratio(s: &str) -> f64 {
    if s.is_empty() {
        return 1.0;
    }
    let head: String = s.chars().take(200).collect();
    let total = head.chars().count();
    if total == 0 {
        return 1.0;
    }
    let ok = head
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ' || matches!(c, '\n' | '\t' | '\r') || !c.is_control())
        .count();
    ok as f64 / total as f64
}
