//! Giải mã cả tài khoản, dựng DB tổng hợp, xuất HTML, backup.

use crate::brand;
use crate::cipher::{self, Outcome};
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub type Logger<'a> = &'a mut dyn FnMut(&str);
pub type Progress<'a> = &'a mut dyn FnMut(usize, usize);

/// Mở DB chỉ-đọc, ép SQLite sắp xếp/tạo bảng tạm trong RAM. Nếu để mặc định, SQLite ghi
/// file tạm vào thư mục TEMP của Windows; nơi nào TEMP bị chặn ghi thì truy vấn `ORDER BY`
/// báo lỗi và cả hội thoại bị bỏ sót mà không ai hay.
fn open_ro(path: &Path) -> rusqlite::Result<Connection> {
    let con = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let _ = con.execute_batch("PRAGMA temp_store=MEMORY;");
    Ok(con)
}

// ── chọn thư mục xuất ─────────────────────────────────────────────────────
#[cfg(windows)]
pub fn free_bytes(root: &str) -> u64 {
    extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if ok != 0 {
        avail
    } else {
        0
    }
}

#[cfg(not(windows))]
pub fn free_bytes(_root: &str) -> u64 {
    0
}

/// Ổ còn nhiều chỗ nhất — dữ liệu giải mã ra khá nặng.
pub fn default_out() -> String {
    let mut best: Option<(String, u64)> = None;
    for letter in 'C'..='N' {
        let root = format!("{letter}:\\");
        if !Path::new(&root).is_dir() {
            continue;
        }
        let free = free_bytes(&root);
        if best.as_ref().map_or(true, |(_, f)| free > *f) {
            best = Some((format!("{root}ZExport"), free));
        }
    }
    if let Some((p, _)) = best {
        return p;
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    format!("{home}\\ZExport")
}

pub fn can_write_dir(p: &Path) -> bool {
    if fs::create_dir_all(p).is_err() {
        return false;
    }
    let probe = p.join(".zreader_write_test");
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Trả về thư mục ghi được đầu tiên. Windows có thể chặn vài vị trí (ACL,
/// Defender, hoặc tiến trình chạy trong ngữ cảnh hạn chế).
pub fn resolve_out(preferred: Option<&str>, log: Logger) -> PathBuf {
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Some(p) = preferred {
        if !p.trim().is_empty() {
            cands.push(PathBuf::from(p.trim()));
        }
    }
    cands.push(PathBuf::from(default_out()));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join("ZExport"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join("ZExport"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        cands.push(PathBuf::from(local).join("ZExport"));
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for c in cands {
        if c.as_os_str().is_empty() || seen.contains(&c) {
            continue;
        }
        seen.push(c.clone());
        if can_write_dir(&c) {
            return c;
        }
        log(&format!("  · cannot write: {}", c.display()));
    }
    PathBuf::from("ZExport")
}

const STRUCTURED: [i64; 12] = [2, 6, 19, 20, 21, 22, 24, 25, 31, 32, 46, 52];

/// Ứng dụng lưu cùng một cột bằng nhiều kiểu (TEXT/BLOB/INTEGER tuỳ bản), nên phải
/// đọc thô rồi tự ép kiểu thay vì yêu cầu đúng kiểu ngay từ SQLite.
fn v_text(v: &SqlValue) -> String {
    match v {
        SqlValue::Text(s) => s.clone(),
        SqlValue::Integer(i) => i.to_string(),
        SqlValue::Real(f) => f.to_string(),
        SqlValue::Blob(b) => String::from_utf8_lossy(b).to_string(),
        SqlValue::Null => String::new(),
    }
}

fn v_i64(v: &SqlValue) -> i64 {
    match v {
        SqlValue::Integer(i) => *i,
        SqlValue::Real(f) => *f as i64,
        SqlValue::Text(s) => s.trim().parse().unwrap_or(0),
        SqlValue::Blob(b) => String::from_utf8_lossy(b).trim().parse().unwrap_or(0),
        SqlValue::Null => 0,
    }
}

// ── thời gian (không kéo thêm crate) ──────────────────────────────────────
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Mốc thời gian trong ứng dụng là ms UNIX (UTC). Người dùng Việt Nam đọc giờ +07,
/// nên quy đổi ngay tại đây để mọi chỗ hiển thị (HTML, sent_at, tên file zip) đều là giờ VN.
const VN_OFFSET_MS: i64 = 7 * 3_600_000;

fn split_ms(ms: i64) -> (i64, u32, u32, u32, u32, u32) {
    let secs = (ms + VN_OFFSET_MS).div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

pub fn fmt_dt(ms: i64) -> String {
    let (y, m, d, hh, mm, ss) = split_ms(ms);
    format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
}

pub fn fmt_vn(ms: i64) -> String {
    let (y, m, d, hh, mm, _) = split_ms(ms);
    format!("{d:02}/{m:02}/{y:04} {hh:02}:{mm:02}")
}

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

// ── bước 1a: giải mã toàn bộ file .db ─────────────────────────────────────
#[derive(Default, Debug)]
pub struct DecryptStats {
    pub ok: u64,
    pub plain: u64,
    pub skipped: u64,
    pub failed: u64,
}

pub fn decrypt_account(
    acct: &Path,
    out_dir: &Path,
    pass: &[u8],
    log: Logger,
    progress: Progress,
) -> Result<DecryptStats, String> {
    let mut files: Vec<PathBuf> = WalkDir::new(acct)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && e.path().extension().map_or(false, |x| x == "db"))
        .map(|e| e.path().to_path_buf())
        .collect();
    files.sort();
    log(&format!("  {} .db files to process", files.len()));

    let total_src: u64 = files.iter().filter_map(|f| fs::metadata(f).ok()).map(|m| m.len()).sum();
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("create output dir {}: {e}", out_dir.display()))?;
    log(&format!(
        "  source {} · output {}",
        crate::scan::human(total_src as f64),
        out_dir.display()
    ));

    use rayon::prelude::*;
    let mut st = DecryptStats::default();
    let mut done = 0usize;
    // Giải mã song song theo lô: mỗi file độc lập, PBKDF2 tốn CPU nên chạy nhiều luồng
    // rút ngắn đáng kể thời gian. Progress vẫn cập nhật tuần tự sau mỗi lô.
    let batch = 24usize;
    for chunk in files.chunks(batch) {
        let results: Vec<(String, Result<Outcome, String>)> = chunk
            .par_iter()
            .map(|src| {
                let rel = src.strip_prefix(acct).unwrap_or(src);
                let dst = out_dir.join(rel);
                let r = cipher::decrypt_file(src, &dst, pass);
                (rel.display().to_string(), r)
            })
            .collect();
        for (rel, r) in results {
            match r {
                Ok(Outcome::Decrypted) => st.ok += 1,
                Ok(Outcome::AlreadyPlain) => st.plain += 1,
                Ok(Outcome::Skipped) => st.skipped += 1,
                Err(e) => {
                    st.failed += 1;
                    if st.failed <= 5 {
                        log(&format!("  ✗ {rel}: {e}"));
                    }
                }
            }
        }
        done += chunk.len();
        progress(done, files.len());
    }
    log(&format!(
        "  done: decrypted {} · already plain {} · skipped {} · failed {}",
        st.ok, st.plain, st.skipped, st.failed
    ));
    Ok(st)
}

// ── bước 1b: dựng DB tổng hợp ─────────────────────────────────────────────
fn load_names(dec: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let idx = dec.join("Core").join("Index.db");
    let Ok(con) = open_ro(&idx) else {
        return names;
    };
    let sql_friends = format!(
        "SELECT userId, displayName, {} FROM friends_info",
        brand::name_col()
    );
    if let Ok(mut st) = con.prepare(&sql_friends) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((
                v_text(&r.get::<_, SqlValue>(0)?),
                v_text(&r.get::<_, SqlValue>(1)?),
                v_text(&r.get::<_, SqlValue>(2)?),
            ))
        }) {
            for (uid, dn, zn) in rows.flatten() {
                let n = if dn.trim().is_empty() { zn } else { dn };
                if !uid.is_empty() && !n.trim().is_empty() {
                    names.insert(uid, n.trim().to_string());
                }
            }
        }
    }
    if let Ok(mut st) = con.prepare("SELECT userId, displayName FROM \"group\"") {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((
                v_text(&r.get::<_, SqlValue>(0)?),
                v_text(&r.get::<_, SqlValue>(1)?),
            ))
        }) {
            for (uid, dn) in rows.flatten() {
                if !uid.is_empty() && !dn.trim().is_empty() {
                    names.insert(uid, dn.trim().to_string());
                }
            }
        }
    }
    names
}

fn probe_key(dec: &Path, key: &str) -> (f64, usize) {
    let msg_dir = dec.join("Core").join("Message");
    let Ok(rd) = fs::read_dir(&msg_dir) else { return (1.0, 0) };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.path().extension().map_or(false, |x| x == "db"))
        .map(|e| e.path())
        .collect();
    files.sort();
    let mut structured_ok = 0usize;
    let mut structured_all = 0usize;
    let mut text_ok = 0usize;
    let mut text_all = 0usize;

    for f in files.iter().take(15) {
        let Ok(con) = open_ro(f) else {
            continue;
        };
        let Ok(mut st) = con.prepare("SELECT msgType, message FROM message LIMIT 12") else { continue };
        let Ok(rows) = st.query_map([], |r| {
            Ok((v_i64(&r.get::<_, SqlValue>(0)?), v_text(&r.get::<_, SqlValue>(1)?)))
        }) else { continue };
        for (mt, raw) in rows.flatten() {
            let txt = cipher::decrypt_field(&raw, key);
            if STRUCTURED.contains(&mt) {
                structured_all += 1;
                if txt.starts_with('{') || txt.starts_with('[') {
                    structured_ok += 1;
                }
            } else {
                text_all += 1;
                if cipher::printable_ratio(&txt) >= 0.9 {
                    text_ok += 1;
                }
            }
        }
        if structured_all + text_all >= 120 {
            break;
        }
    }
    if structured_all >= 3 {
        (structured_ok as f64 / structured_all as f64, structured_all)
    } else if text_all > 0 {
        (text_ok as f64 / text_all as f64, text_all)
    } else {
        (1.0, 0)
    }
}

pub struct BuildStats {
    pub messages: u64,
    pub media: u64,
    pub conversations: u64,
}

pub fn build_db(
    dec: &Path,
    out_db: &Path,
    key: &str,
    own_uid: &str,
    log: Logger,
    progress: Progress,
) -> Result<BuildStats, String> {
    let (ok, n) = probe_key(dec, key);
    log(&format!("  key check: {:.0}% messages readable ({n} samples)", ok * 100.0));
    if n > 0 && ok < 0.6 {
        log("  ⚠ KEY DOES NOT MATCH this account - content will be garbage.");
    }

    let names = load_names(dec);
    log(&format!("  contacts: {} names", names.len()));

    let mut convs: HashMap<String, (i64, i64)> = HashMap::new();
    let idx = dec.join("Core").join("Index.db");
    if let Ok(con) = open_ro(&idx) {
        if let Ok(mut st) = con.prepare("SELECT userId, isGroup, numMsg FROM conversation") {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            }) {
                for (uid, isg, nm) in rows.flatten() {
                    if let Some(u) = uid {
                        convs.insert(u, (isg.unwrap_or(0), nm.unwrap_or(0)));
                    }
                }
            }
        }
    }

    if convs.is_empty() {
        log("  ⚠ could not read Index.db - conversation names will come from messages");
    }

    if out_db.exists() {
        let stamp = fmt_dt(now_ms()).replace([' ', ':'], "_");
        let bak = out_db.with_extension(format!("db.{stamp}.bak"));
        let _ = fs::rename(out_db, &bak);
        log(&format!("  (old DB renamed to {})", bak.file_name().unwrap_or_default().to_string_lossy()));
    }
    let con = Connection::open(out_db).map_err(|e| format!("create DB: {e}"))?;
    con.execute_batch(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY;
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE conversations(conv_id TEXT PRIMARY KEY, name TEXT,
             is_group INTEGER, num_msg INTEGER, exported INTEGER DEFAULT 0);
         CREATE TABLE messages(row_id INTEGER PRIMARY KEY AUTOINCREMENT, msg_id TEXT,
             cli_msg_id TEXT, conv_id TEXT, conv_name TEXT, sender_id TEXT,
             sender_name TEXT, is_me INTEGER, ts_ms INTEGER, sent_at TEXT,
             msg_type INTEGER, text TEXT, raw_text TEXT);
         CREATE UNIQUE INDEX ux_msg_cli ON messages(conv_id, cli_msg_id)
             WHERE cli_msg_id <> '';
         CREATE TABLE media(conv_id TEXT, cli_msg_id TEXT, kind TEXT, title TEXT,
             url TEXT, local_path TEXT, file_exists INTEGER);",
    )
    .map_err(|e| e.to_string())?;

    {
        let mut st = con
            .prepare("INSERT OR REPLACE INTO conversations VALUES (?,?,?,?,0)")
            .map_err(|e| e.to_string())?;
        for (cid, (isg, nm)) in &convs {
            let name = names.get(cid).cloned().unwrap_or_else(|| cid.clone());
            let _ = st.execute(params![cid, name, isg, nm]);
        }
    }

    // media
    let mut media_n: u64 = 0;
    let mut media_db = dec.join("Core").join("Media.db");
    if !media_db.exists() {
        media_db = dec.join("Media.db");
    }
    if media_db.exists() {
        match open_ro(&media_db) {
            Ok(m) => {
                let mut rows_out: Vec<(String, String, String, String, String, String, i64)> = Vec::new();
                for (tab, kind) in [("image", "image"), ("file", "file"), ("link", "link")] {
                    // bảng `link` không có cột localPath
                    let sql_with = format!("SELECT convId, cliMsgId, content, localPath FROM \"{tab}\"");
                    let sql_without = format!("SELECT convId, cliMsgId, content, '' FROM \"{tab}\"");
                    let mut st = match m.prepare(&sql_with) {
                        Ok(s) => s,
                        Err(_) => match m.prepare(&sql_without) {
                            Ok(s) => s,
                            Err(_) => continue,
                        },
                    };
                    let Ok(rows) = st.query_map([], |r| {
                        Ok((
                            v_text(&r.get::<_, SqlValue>(0)?),
                            v_text(&r.get::<_, SqlValue>(1)?),
                            v_text(&r.get::<_, SqlValue>(2)?),
                            v_text(&r.get::<_, SqlValue>(3)?),
                        ))
                    }) else { continue };
                    for (conv, cli, content, local) in rows.flatten() {
                        let info = if content.is_empty() {
                            Value::Null
                        } else {
                            serde_json::from_str::<Value>(&cipher::decrypt_field(&content, key))
                                .unwrap_or(Value::Null)
                        };
                        let title = info["title"].as_str().unwrap_or("").to_string();
                        let url = ["hdUrl", "href", "normalUrl"]
                            .iter()
                            .find_map(|k| info[*k].as_str())
                            .unwrap_or("")
                            .to_string();
                        let path = if local.is_empty() {
                            String::new()
                        } else {
                            cipher::decrypt_field(&local, key)
                        };
                        let exists = (!path.is_empty() && Path::new(&path).exists()) as i64;
                        rows_out.push((conv, cli, kind.to_string(), title, url, path, exists));
                    }
                }
                if !rows_out.is_empty() {
                    let tx = con.unchecked_transaction().map_err(|e| e.to_string())?;
                    {
                        let mut st = tx
                            .prepare("INSERT INTO media VALUES (?,?,?,?,?,?,?)")
                            .map_err(|e| e.to_string())?;
                        for row in &rows_out {
                            let _ = st.execute(params![
                                row.0, row.1, row.2, row.3, row.4, row.5, row.6
                            ]);
                        }
                    }
                    tx.commit().map_err(|e| e.to_string())?;
                    media_n = rows_out.len() as u64;
                }
            }
            Err(e) => log(&format!("  ! media: {e}")),
        }
    }
    log(&format!("  media: {media_n}"));

    // messages
    let msg_dir = dec.join("Core").join("Message");
    let mut files: Vec<PathBuf> = fs::read_dir(&msg_dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().map_or(false, |x| x == "db"))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    log(&format!("  conversations with data: {}", files.len()));

    let mut total: u64 = 0;
    {
        let tx = con.unchecked_transaction().map_err(|e| e.to_string())?;
        {
            let mut ins = tx
                .prepare(
                    "INSERT OR IGNORE INTO messages(msg_id,cli_msg_id,conv_id,conv_name,sender_id,
                     sender_name,is_me,ts_ms,sent_at,msg_type,text,raw_text)
                     VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
                )
                .map_err(|e| e.to_string())?;
            for (i, f) in files.iter().enumerate() {
                let conv = f
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let cname = names.get(&conv).cloned().unwrap_or_else(|| conv.clone());
                let src = match open_ro(f) {
                    Ok(c) => c,
                    Err(e) => {
                        log(&format!("  ✗ skip {conv}: cannot open ({e})"));
                        continue;
                    }
                };
                let mut st = match src.prepare(
                    "SELECT msgId, cliMsgId, msgType, sendDttm, fromUid, dName, message
                     FROM message ORDER BY CAST(sendDttm AS INTEGER) ASC",
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        log(&format!("  ✗ skip {conv}: cannot read message table ({e})"));
                        continue;
                    }
                };
                let Ok(rows) = st.query_map([], |r| {
                    Ok((
                        v_text(&r.get::<_, SqlValue>(0)?),
                        v_text(&r.get::<_, SqlValue>(1)?),
                        v_i64(&r.get::<_, SqlValue>(2)?),
                        v_i64(&r.get::<_, SqlValue>(3)?),
                        v_text(&r.get::<_, SqlValue>(4)?),
                        v_text(&r.get::<_, SqlValue>(5)?),
                        v_text(&r.get::<_, SqlValue>(6)?),
                    ))
                }) else { continue };

                let mut bad_rows = 0u64;
                for row in rows {
                    let Ok((mid, cli, mti, ts_i, fuid, dname, raw)) = row else {
                        bad_rows += 1;
                        continue;
                    };
                    if mti < 0 {
                        continue;
                    }
                    let txt = cipher::decrypt_field(&raw, key);
                    let me = fuid == own_uid || fuid == "0";
                    let who = if me {
                        "Me".to_string()
                    } else {
                        names
                            .get(&fuid)
                            .cloned()
                            .filter(|s| !s.is_empty())
                            .or_else(|| Some(dname.trim().to_string()).filter(|s| !s.is_empty()))
                            .unwrap_or_else(|| fuid.clone())
                    };
                    let clean = humanize(mti, &txt);
                    let n = ins
                        .execute(params![
                            mid,
                            cli,
                            conv,
                            cname,
                            fuid,
                            who,
                            me as i64,
                            ts_i,
                            fmt_dt(ts_i),
                            mti,
                            clean,
                            txt
                        ])
                        .unwrap_or(0);
                    total += n as u64;
                }
                if bad_rows > 0 {
                    log(&format!("  ! {conv}: {bad_rows} unreadable rows"));
                }
                if i % 10 == 0 || i + 1 == files.len() {
                    progress(i + 1, files.len());
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    con.execute_batch(
        "CREATE INDEX idx_msg_conv ON messages(conv_id, ts_ms);
         CREATE INDEX idx_msg_ts ON messages(ts_ms);
         CREATE INDEX idx_media_conv ON media(conv_id);
         -- Index.db co the khong doc duoc (khac phien ban ung dung / thieu file), khi do
         -- bang conversations rong va HTML se ra 0 hoi thoai. Dung lai danh sach
         -- hoi thoai tu chinh bang messages de khong phu thuoc vao Index.db.
         INSERT OR IGNORE INTO conversations(conv_id, name, is_group, num_msg, exported)
             SELECT conv_id, COALESCE(MAX(conv_name), conv_id), 0, COUNT(*), 1
             FROM messages GROUP BY conv_id;
         UPDATE conversations SET exported=1
             WHERE conv_id IN (SELECT DISTINCT conv_id FROM messages);",
  )
    .map_err(|e| e.to_string())?;

    // Ten hoi thoai bi bo trong Index.db: thay bang ten nguoi doi thoai xuat hien nhieu nhat.
    con.execute_batch(
        "UPDATE conversations SET name = (
             SELECT m.sender_name FROM messages m
              WHERE m.conv_id = conversations.conv_id
                AND m.is_me = 0 AND m.sender_name <> ''
                AND m.sender_name GLOB '*[^0-9]*'
                AND m.sender_name <> conversations.conv_id
              GROUP BY m.sender_name ORDER BY COUNT(*) DESC LIMIT 1)
         WHERE (name GLOB '[0-9]*' AND name NOT GLOB '*[^0-9]*')
           AND EXISTS (
             SELECT 1 FROM messages m
              WHERE m.conv_id = conversations.conv_id
                AND m.is_me = 0 AND m.sender_name <> ''
                AND m.sender_name GLOB '*[^0-9]*'
                AND m.sender_name <> conversations.conv_id);
         UPDATE messages SET conv_name = (
             SELECT c.name FROM conversations c WHERE c.conv_id = messages.conv_id)
         WHERE conv_name GLOB '[0-9]*' AND conv_name NOT GLOB '*[^0-9]*';",
    )
    .map_err(|e| e.to_string())?;
    {
        let mut st = con
            .prepare("INSERT OR REPLACE INTO meta VALUES (?,?)")
            .map_err(|e| e.to_string())?;
        let _ = st.execute(params!["messages", total.to_string()]);
        let _ = st.execute(params!["media", media_n.to_string()]);
        let _ = st.execute(params!["created", fmt_dt(now_ms())]);
        let _ = st.execute(params!["tool", "z-reader 1.0 (rust)"]);
    }

    let size = fs::metadata(out_db).map(|m| m.len()).unwrap_or(0);
    if total == 0 {
        log(&format!(
            "  ✗ DB: {} ({:.1} MB, 0 messages)",
            out_db.display(),
            size as f64 / 1_048_576.0
        ));
        log("  ✗ no messages could be read");
        log("    the key may not match this account, or the DB format differs.");
        log("    get the correct key from memory while the app is open, or pass --pass.");
        return Err("no messages read: wrong key or unsupported DB format".into());
    }
    log(&format!(
        "  ✔ DB: {} ({:.1} MB, {total} messages)",
        out_db.display(),
        size as f64 / 1_048_576.0
    ));
    Ok(BuildStats { messages: total, media: media_n, conversations: files.len() as u64 })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ── bước 2: xuất HTML ─────────────────────────────────────────────────────
fn card_try(v: &Value, out: &mut Vec<String>) -> bool {
    let Some(o) = v.as_object() else { return false };
    let get = |k: &str| o.get(k).and_then(|x| x.as_str()).unwrap_or("");
    let title = ["title", "name"].iter().map(|k| get(k)).find(|s| !s.is_empty()).unwrap_or("");
    let desc = ["description", "desc"].iter().map(|k| get(k)).find(|s| !s.is_empty()).unwrap_or("");
    let href = ["href", "normalUrl", "hdUrl", "thumb", "thumbUrl", "src"]
        .iter()
        .map(|k| get(k))
        .find(|s| s.starts_with("http"))
        .unwrap_or("");
    if !href.is_empty() {
        let label = if title.is_empty() { href } else { title };
        let mut s = format!(
            "<a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a>",
            esc(href),
            esc(label)
        );
        if !desc.is_empty() {
            s.push_str(&format!("<div class=\"d\">{}</div>", esc(desc)));
        }
        out.push(s);
        return true;
    }
    if !title.is_empty() || !desc.is_empty() {
        out.push(esc(if title.is_empty() { desc } else { title }));
        return true;
    }
    false
}

fn extract_texts(v: &Value, depth: usize, out: &mut Vec<String>) {
    if depth > 4 || out.len() >= 3 {
        return;
    }
    match v {
        Value::Object(o) => {
            for k in ["title", "description", "text", "name", "caption", "msg"] {
                if let Some(s) = o.get(k).and_then(|x| x.as_str()) {
                    let t = s.trim();
                    if !t.is_empty() && t.chars().count() < 400 && !out.iter().any(|x| x == t) {
                        out.push(t.to_string());
                    }
                }
            }
            for (_, val) in o {
                extract_texts(val, depth + 1, out);
            }
        }
        Value::Array(a) => {
            for val in a.iter().take(12) {
                extract_texts(val, depth + 1, out);
            }
        }
        _ => {}
    }
}

pub fn render_body(txt: &str, depth: usize) -> String {
    let s = txt.trim();
    if s.is_empty() {
        return String::new();
    }
    let (pre, js) = if s.starts_with('{') || s.starts_with('[') {
        (String::new(), Some(s.to_string()))
    } else if let Some(i) = s.find('{') {
        let head = s[..i].trim_end();
        if i > 0 && i <= 120 && head.ends_with(':') {
            (head[..head.len() - 1].trim().to_string(), Some(s[i..].to_string()))
        } else {
            (String::new(), None)
        }
    } else {
        (String::new(), None)
    };

    if let Some(js) = js {
        if let Ok(v) = serde_json::from_str::<Value>(&js) {
            let items: Vec<&Value> = match &v {
                Value::Array(a) => a.iter().collect(),
                other => vec![other],
            };
            let mut parts = Vec::new();
            let all_ok = !items.is_empty() && items.iter().all(|it| card_try(it, &mut parts));
            if all_ok && !parts.is_empty() {
                let head = if pre.is_empty() {
                    String::new()
                } else {
                    format!("<div class=\"d\"><b>{}</b></div>", esc(&pre))
                };
                return format!("<div class=\"t\">{}{}</div>", head, parts.join("<br>"));
            }
            if depth < 5 {
                if let Some(nested) = items.first().and_then(|i| i.get("title")).and_then(|t| t.as_str()) {
                    if !nested.is_empty() {
                        return render_body(nested, depth + 1);
                    }
                }
            }
            let mut texts = Vec::new();
            extract_texts(&v, 0, &mut texts);
            if !texts.is_empty() {
                let head = if pre.is_empty() {
                    String::new()
                } else {
                    format!("<div class=\"d\"><b>{}</b></div>", esc(&pre))
                };
                let body: Vec<String> = texts.iter().map(|t| esc(t)).collect();
                return format!("<div class=\"t\">{}{}</div>", head, body.join("<br>"));
            }
            if js.chars().count() > 120 {
                return "<div class=\"t k\">[content card]</div>".to_string();
            }
        }
    }
    format!("<div class=\"t\">{}</div>", esc(txt))
}

const CSS: &str = "body{font-family:Segoe UI,system-ui,sans-serif;background:#f0f2f5;margin:0;padding:24px;color:#111}\
.wrap{max-width:900px;margin:0 auto}h1{font-size:20px;margin:0 0 4px}\
.meta{color:#667;font-size:13px;margin-bottom:16px}\
.m{background:#fff;border-radius:10px;padding:8px 14px;margin:6px 0;box-shadow:0 1px 2px rgba(0,0,0,.05)}\
.h{font-size:12px;color:#5a6b8c;margin-bottom:3px}\
.t{white-space:pre-wrap;word-break:break-word;font-size:14px;line-height:1.45}\
.k{color:#999;font-size:11px}.d{color:#445;font-size:13px;margin-top:3px}a{color:#0b62d6}";

fn type_label(mt: i64) -> &'static str {
    match mt {
        2 | 3 | 31 | 32 => "image",
        6 | 10 => "sticker",
        11 => "voice",
        19 => "video",
        20 | 21 | 22 => "file",
        23 => "gif",
        24 => "link",
        46 => "poll",
        _ => "",
    }
}

/// Chuyển payload JSON của ứng dụng thành chữ đọc được. Giữ nguyên bản gốc ở cột raw_text.
fn humanize(mt: i64, txt: &str) -> String {
    let t = txt.trim();
    if mt == 20 {
        return "Message recalled".to_string();
    }
    if t.starts_with('[') {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(t) {
            let mut parts: Vec<String> = Vec::new();
            for it in items.iter().take(3) {
                let title = it["title"].as_str().unwrap_or("").trim().to_string();
                let href = it["href"].as_str().unwrap_or("");
                if !title.is_empty() {
                    parts.push(if href.starts_with("http") {
                        format!("{title} · {href}")
                    } else {
                        title
                    });
                }
            }
            if !parts.is_empty() {
                return parts.join("\n");
            }
        }
        return txt.to_string();
    }
    if !t.starts_with('{') {
        return txt.to_string();
    }
    let Ok(v) = serde_json::from_str::<Value>(t) else {
        return txt.to_string();
    };
    let action = v["action"].as_str().unwrap_or("");
    let title = v["title"].as_str().unwrap_or("").trim().to_string();
    let desc = v["description"].as_str().unwrap_or("").trim().to_string();
    let url = ["href", "hdUrl", "normalUrl", "thumb"]
        .iter()
        .filter_map(|k| v[*k].as_str())
        .find(|s| s.starts_with("http"))
        .unwrap_or("")
        .to_string();

    if action == "recommened.calltime" {
        return "Call".to_string();
    }
    if action == "recommened.misscall" {
        return "Missed call".to_string();
    }
    if action == "recommened.user" {
        return if title.is_empty() { "Contact card".into() } else { format!("Contact card · {title}") };
    }
    if action == "show.profile" {
        return if desc.is_empty() { "Account info".into() } else { format!("Account info · {desc}") };
    }
    if action.starts_with("zinstant.") {
        return "QR / transfer card".to_string();
    }
    if mt == 4 {
        return "Sticker / emoji".to_string();
    }
    if mt == 52 {
        return "QR / transfer card".to_string();
    }
    if title == "sendBubbleMessage" {
        return if desc.is_empty() { "Call".into() } else { desc };
    }
    if matches!(mt, 2 | 3 | 31 | 32) {
        return if url.is_empty() { "Image".into() } else { format!("Image · {url}") };
    }
    if mt == 18 {
        let d = v["duration"].as_i64().unwrap_or(0);
        return if d > 0 { format!("Video / media · {}s", d / 1000) } else { "Video / media".into() };
    }
    if !title.is_empty() && !url.is_empty() {
        return format!("{title} · {url}");
    }
    if !title.is_empty() && !desc.is_empty() {
        return format!("{title}\n{desc}");
    }
    if !title.is_empty() && !title.starts_with('{') {
        return title;
    }
    if !desc.is_empty() && !desc.starts_with('{') {
        return desc;
    }
    if !url.is_empty() {
        return url;
    }
    String::new()
}

pub fn export_html(
    db: &Path,
    out_dir: &Path,
    with_media: bool,
    log: Logger,
    progress: Progress,
) -> Result<(usize, u64), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("create dir: {e}"))?;
    let con = open_ro(db)
        .map_err(|e| format!("open DB: {e}"))?;

    let mut media: HashMap<String, Vec<(String, String, String, String, i64)>> = HashMap::new();
    if with_media {
        if let Ok(mut st) = con.prepare("SELECT conv_id,kind,title,url,local_path,file_exists FROM media") {
            if let Ok(rows) = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            }) {
                for (c, k, t, u, l, e) in rows.flatten() {
                    media.entry(c).or_default().push((k, t, u, l, e));
                }
            }
        }
    }

    // Lay danh sach hoi thoai tu bang messages (nguon chac chan co du lieu), ten
    // uu tien lay tu bang conversations, roi den conv_name, cuoi cung la conv_id.
    let mut convs: Vec<(String, String)> = Vec::new();
    let sql_convs = "SELECT m.conv_id,
                            COALESCE(
                              NULLIF((SELECT c.name FROM conversations c
                                      WHERE c.conv_id = m.conv_id), ''),
                              NULLIF(MAX(m.conv_name), ''),
                              m.conv_id)
                     FROM messages m
                     GROUP BY m.conv_id
                     ORDER BY 2";
    if let Ok(mut st) = con.prepare(sql_convs) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))
        }) {
            convs.extend(rows.flatten());
        }
    }
    if convs.is_empty() {
        log("  ⚠ DB has no messages - check step 1");
        return Err("DB has no messages, cannot export HTML".into());
    }
    log(&format!("  {} conversations", convs.len()));

    let mut index: Vec<(String, String, u64)> = Vec::new();
    let mut total: u64 = 0;

    for (i, (cid, name)) in convs.iter().enumerate() {
        let mut body = String::new();
        let mut count: u64 = 0;
        if let Ok(mut st) = con.prepare(
            "SELECT sender_name, ts_ms, msg_type, text FROM messages WHERE conv_id=? ORDER BY ts_ms ASC",
        ) {
            if let Ok(rows) = st.query_map([cid.as_str()], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                ))
            }) {
                for (who, ts, mt, txt) in rows.flatten() {
                    let label = type_label(mt);
                    let extra = if label.is_empty() {
                        String::new()
                    } else {
                        format!("<span class=\"k\">[{}]</span>", label)
                    };
                    body.push_str(&format!(
                        "<div class=\"m\"><div class=\"h\"><b>{}</b> · {} {}</div>{}</div>",
                        esc(&who),
                        fmt_vn(ts),
                        extra,
                        render_body(&txt, 0)
                    ));
                    count += 1;
                }
            }
        }
        if count == 0 {
            continue;
        }
        if let Some(list) = media.get(cid) {
            for (kind, title, url, local, exists) in list {
                let label = match kind.as_str() {
                    "image" => "🖼 image",
                    "file" => "📎 file",
                    "link" => "🔗 link",
                    _ => kind.as_str(),
                };
                let detail = if !local.is_empty() && *exists != 0 {
                    format!("<div class=\"d\">{}</div>", esc(local.rsplit(['\\', '/']).next().unwrap_or(local)))
                } else if !url.is_empty() {
                    format!(
                        "<div class=\"d\"><a href=\"{}\" target=\"_blank\">{}</a></div>",
                        esc(url),
                        esc(if title.is_empty() { url } else { title })
                    )
                } else {
                    format!("<div class=\"d\">{}</div>", esc(title))
                };
                body.push_str(&format!("<div class=\"m\"><div class=\"h\">{label}</div>{detail}</div>"));
            }
        }

        let title = if name.is_empty() { cid } else { name };
        let doc = format!(
            "<!doctype html><html lang=\"vi\"><head><meta charset=\"utf-8\"><title>{}</title>\
<style>{}</style></head><body><div class=\"wrap\"><h1>{}</h1>\
<div class=\"meta\">{} messages · {}</div>{}</div></body></html>",
            esc(title),
            CSS,
            esc(title),
            count,
            esc(cid),
            body
        );
        let fname = format!("{i:04}_{cid}.html");
        fs::write(out_dir.join(&fname), doc).map_err(|e| format!("ghi HTML: {e}"))?;
        index.push((title.to_string(), fname, count));
        total += count;
        if i % 10 == 0 || i + 1 == convs.len() {
            progress(i + 1, convs.len());
        }
    }

    index.sort_by(|a, b| b.2.cmp(&a.2));
    let mut li = String::new();
    for (t, f, n) in &index {
        li.push_str(&format!("<li><a href=\"{}\">{}</a> — {} messages</li>", esc(f), esc(t), n));
    }
    let idx_html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Z-reader export</title><style>{}</style>\
<div class=\"wrap\"><h1>Z-reader — toàn bộ hội thoại</h1>\
<p>{} hội thoại · {} tin nhắn</p><ol>{}</ol></div>",
        CSS,
        index.len(),
        total,
        li
    );
    fs::write(out_dir.join("index.html"), idx_html).map_err(|e| format!("ghi index: {e}"))?;
    log(&format!(
        "  ✔ HTML: {} ({} hội thoại, {total} tin)",
        out_dir.display(),
        index.len()
    ));
    Ok((index.len(), total))
}

// ── bước 3: backup zip ────────────────────────────────────────────────────
pub fn backup(src: &Path, zip_path: &Path, log: Logger, progress: Progress) -> Result<String, String> {
    let files: Vec<PathBuf> = WalkDir::new(src)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    log(&format!("  {} file cần nén", files.len()));
    if let Some(p) = zip_path.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let f = fs::File::create(zip_path).map_err(|e| format!("tạo zip: {e}"))?;
    let mut zw = zip::ZipWriter::new(f);
    let opts: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for (i, p) in files.iter().enumerate() {
        let rel = p.strip_prefix(src).unwrap_or(p);
        let name = rel.to_string_lossy().replace('\\', "/");
        if zw.start_file(name, opts).is_ok() {
            if let Ok(data) = fs::read(p) {
                let _ = zw.write_all(&data);
            }
        }
        if i % 20 == 0 || i + 1 == files.len() {
            progress(i + 1, files.len());
        }
    }
    zw.finish().map_err(|e| format!("đóng zip: {e}"))?;
    let size = fs::metadata(zip_path).map(|m| m.len()).unwrap_or(0);
    log(&format!(
        "  ✔ backup: {} ({:.1} MB)",
        zip_path.display(),
        size as f64 / 1_048_576.0
    ));
    Ok(zip_path.display().to_string())
}

// ── bước 4: nén gọn kết quả rồi dọn thư mục xuất ──────────────────────────
/// Nén toàn bộ `work_dir` thành `zip_path` (mỗi file nằm dưới thư mục `prefix/`),
/// kiểm tra lại file zip, rồi mới xoá `work_dir`. Zip hỏng/thiếu thì KHÔNG xoá gì.
pub fn pack_and_clean(
    work_dir: &Path,
    prefix: &str,
    zip_path: &Path,
    log: Logger,
    progress: Progress,
) -> Result<PathBuf, String> {
    let files: Vec<PathBuf> = WalkDir::new(work_dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    if files.is_empty() {
        return Err("không có file nào để nén".into());
    }
    log(&format!("  nén {} file → {}", files.len(), zip_path.display()));

    let part = zip_path.with_extension("zip.part");
    let _ = fs::remove_file(&part);
    let result: Result<(), String> = (|| {
        let f = fs::File::create(&part).map_err(|e| format!("tạo {}: {e}", part.display()))?;
        let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(f));
        for (i, p) in files.iter().enumerate() {
            let rel = p.strip_prefix(work_dir).unwrap_or(p);
            let name = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
            let len =fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .compression_level(Some(1))
                .large_file(len >= 0xFFFF_FFFF);
            zw.start_file(name, opts).map_err(|e| format!("zip: {e}"))?;
            let mut src = fs::File::open(p).map_err(|e| format!("đọc {}: {e}", p.display()))?;
            std::io::copy(&mut src, &mut zw).map_err(|e| format!("ghi zip: {e}"))?;
            if i % 20 == 0 || i + 1 == files.len() {
                progress(i + 1, files.len());
            }
        }
        zw.finish().map_err(|e| format!("đóng zip: {e}"))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&part);
        return Err(e);
    }

    // kiểm tra: mở lại zip, đủ số mục và đúng dung lượng từng file
    let verify: Result<(), String> = (|| {
        let f = fs::File::open(&part).map_err(|e| e.to_string())?;
        let mut za = zip::ZipArchive::new(f).map_err(|e| format!("zip hỏng: {e}"))?;
        if za.len() != files.len() {
            return Err(format!("zip có {} mục, cần {}", za.len(), files.len()));
        }
        let mut want: HashMap<String, u64> = HashMap::new();
        for p in &files {
            let rel = p.strip_prefix(work_dir).unwrap_or(p);
            let name = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
            want.insert(name, fs::metadata(p).map(|m| m.len()).unwrap_or(0));
        }
        for i in 0..za.len() {
            let ze = za.by_index_raw(i).map_err(|e| format!("zip hỏng: {e}"))?;
            match want.get(ze.name()) {
                Some(&sz) if sz == ze.size() => {}
                _ => return Err(format!("zip lệch ở mục {}", ze.name())),
            }
        }
        Ok(())
    })();
    if let Err(e) = verify {
        let _ = fs::remove_file(&part);
        return Err(format!("kiểm tra zip thất bại, giữ nguyên thư mục xuất: {e}"));
    }

    let _ = fs::remove_file(zip_path);
    fs::rename(&part, zip_path).map_err(|e| format!("đổi tên zip: {e}"))?;
    let size = fs::metadata(zip_path).map(|m| m.len()).unwrap_or(0);
    log(&format!("  ✔ zip: {} ({:.1} MB)", zip_path.display(), size as f64 / 1_048_576.0));

    fs::remove_dir_all(work_dir).map_err(|e| {
        format!("zip đã xong nhưng không xoá được {}: {e}", work_dir.display())
    })?;
    log(&format!("  ✔ đã dọn {}", work_dir.display()));
    Ok(zip_path.to_path_buf())
}
