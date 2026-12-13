//! Chế độ tự động: tìm dữ liệu + chọn đúng khoá → giải mã → DB → HTML → nén zip → dọn.
//! Kết quả cuối cùng chỉ còn file zip nằm cạnh exe.

use crate::{cipher, db, keyfind, scan};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct Opts {
    pub pass: Option<String>,
    pub src: Option<PathBuf>,
    pub out: Option<String>,
    pub keep_decrypted: bool,
    pub no_html: bool,
    pub no_zip: bool,
    pub all: bool,
}

fn say(m: &str) {
    crate::log::emit(m);
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

fn stamp() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // fmt_vn: "dd/mm/yyyy hh:mm" → "yyyymmdd_hhmm" (an toàn làm tên file)
    let s = db::fmt_vn(ms);
    format!("{}{}{}_{}{}", &s[6..10], &s[3..5], &s[0..2], &s[11..13], &s[14..16])
}

/// Mỗi tài khoản (UID) chỉ lấy bản có nhiều file nhất — tránh xử lý trùng bản sao lưu.
fn collect_accounts(sources: Vec<scan::Source>) -> Vec<scan::Account> {
    let mut by_uid: HashMap<String, scan::Account> = HashMap::new();
    for s in sources {
        for a in s.accounts {
            let better = by_uid.get(&a.uid).map_or(true, |o| a.files > o.files);
            if better {
                by_uid.insert(a.uid.clone(), a);
            }
        }
    }
    let mut v: Vec<scan::Account> = by_uid.into_values().collect();
    v.sort_by(|a, b| b.files.cmp(&a.files));
    v
}

/// Thời điểm ghi gần nhất trong thư mục dữ liệu của tài khoản (giây UNIX).
fn newest_secs(a: &scan::Account) -> u64 {
    let mut best = 0u64;
    for sub in ["Core\\Message", "Core"] {
        let dir = a.path.join(sub);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let Ok(t) = md.modified() else { continue };
            let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) else { continue };
            best = best.max(d.as_secs());
        }
    }
    best
}

fn find_accounts(o: &Opts) -> Vec<scan::Account> {
    if let Some(p) = &o.src {
        say(&format!("source: {}", p.display()));
        return collect_accounts(scan::resolve_source(p));
    }
    // dữ liệu được mang sang máy khác thường nằm ngay cạnh exe
    if let Some(d) = exe_dir() {
        let near = collect_accounts(scan::resolve_source(&d));
        if !near.is_empty() {
            say(&format!("found data next to exe: {}", d.display()));
            return near;
        }
    }
    collect_accounts(scan::detect_all(|m| say(&format!("  {m}"))))
}

/// Chọn khoá mở được tài khoản này: --pass, ZREADER_PASS, khoá mặc định, rồi mới quét RAM ứng dụng.
fn pick_key(acct: &scan::Account, o: &Opts, mem_key: &mut Option<Option<String>>) -> Option<String> {
    let probes: Vec<PathBuf> = WalkDir::new(&acct.path)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && e.path().extension().map_or(false, |x| x == "db"))
        .map(|e| e.path().to_path_buf())
        .take(40)
        .collect();

    let fits = |k: &str| -> Option<bool> {
        let mut seen_any = false;
        for p in &probes {
            match cipher::key_matches(p, k.as_bytes()) {
                Some(true) => return Some(true),
                Some(false) => seen_any = true,
                None => {}
            }
        }
        if seen_any { Some(false) } else { None }
    };

    let mut cands: Vec<String> = Vec::new();
    for k in [
        o.pass.clone(),
        std::env::var("ZREADER_PASS").ok(),
        cipher::default_pass().map(str::to_string),
    ]
    .into_iter()
    .flatten()
    {
        if !cands.contains(&k) {
            cands.push(k);
        }
    }
    for k in &cands {
        match fits(k) {
            Some(true) => return Some(k.clone()),
            None => return Some(k.clone()), // toàn file sạch: khoá nào cũng được
            Some(false) => {}
        }
    }

    let mem = mem_key.get_or_insert_with(|| {
        say("  built-in keys did not match - scanning app memory...");
        keyfind::find_key()
    });
    if mem.is_none() && !keyfind::app_running() {
        say("  App is not running - trying to launch it to read the key from memory...");
        if keyfind::launch_app() {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if let Some(k) = keyfind::find_key() {
                    *mem = Some(k);
                    break;
                }
            }
        }
    }
    if let Some(k) = mem.clone() {
        if fits(&k) == Some(true) {
            return Some(k);
        }
    }
    None
}

pub fn run(o: Opts) -> Result<(), String> {
    let accounts = find_accounts(&o);
    if accounts.is_empty() {
        return Err("No data found. Put the data folder (with `_production` or \
                    an account folder) next to the exe, or drop it onto the exe."
            .into());
    }
    let mut accounts = accounts;
    say(&format!("found {} account(s):", accounts.len()));
    for a in &accounts {
        say(&format!("  {} · {} file · {}", a.uid, a.files, scan::human(a.bytes as f64)));
    }
    if !o.all {
        // Chỉ hỗ trợ tài khoản đang đăng nhập trên máy này: ứng dụng phải đang chạy và
        // tài khoản hoạt động là tài khoản có dữ liệu ghi gần nhất.
        let app_on = keyfind::app_running();
        say("\n=== APP STATUS ===");
        say(&format!("  App: {}", if app_on { "running" } else { "NOT running" }));
        if !app_on && o.src.is_none() {
            return Err("App is not running. This tool only reads the account signed in on this machine -
                        open the app and try again. (To process a copied data folder,
                        drop it onto the exe or use --src.)"
                .into());
        }
        accounts.sort_by_key(|a| std::cmp::Reverse((newest_secs(a), a.bytes)));
        let top = &accounts[0];
        crate::log::marker("app", if app_on { "running" } else { "stopped" });
        crate::log::marker("uid", &top.uid);
        say(&format!("  Active account: {}", top.uid));
        let last = db::fmt_vn((newest_secs(top) as i64) * 1000);
        crate::log::marker("last", &last);
        crate::log::marker("files", &format!("{}", top.files));
        crate::log::marker("size", &scan::human(top.bytes as f64));
        say(&format!("  Last write: {last} · {} files · {}", top.files, scan::human(top.bytes as f64)));
        say("  (--all to export every account; drop a folder to process a copy)");
        accounts.truncate(1);
    }

    let out_root = db::resolve_out(o.out.as_deref(), &mut |m| say(m));
    let zip_dir = exe_dir()
        .filter(|d| db::can_write_dir(d))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let stamp = stamp();
    let mut mem_key: Option<Option<String>> = None;
    let mut done: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();

    for a in &accounts {
        say(&format!("\n■ account {}", a.uid));
        let Some(key) = pick_key(a, &o, &mut mem_key) else {
            let msg = format!("{}: no key matches this data", a.uid);
            say(&format!("  ✗ {msg}"));
            say("    Use --pass <32-char key> (key from the original machine/account), or open the app");
            say("    on this machine and run again so the tool can read the key from memory.");
            failed.push(msg);
            continue;
        };
        say(&format!("  key: matched ({}...)", &key[..key.len().min(6)]));

        let base = if o.no_zip {
            out_root.join(&a.uid)
        } else {
            out_root.join(format!("work_{stamp}_{}", a.uid))
        };
        let dec = base.join("decrypted");
        let db_path = base.join("z_all.db");

        let step: Result<(), String> = (|| {
            let st = db::decrypt_account(
                &a.path,
                &dec,
                key.as_bytes(),
                &mut |m| say(m),
                &mut |d, t| crate::log::progress(d, t),
            )?;
            if st.ok + st.plain == 0 {
                return Err("no file could be decrypted".into());
            }
            db::build_db(&dec, &db_path, &key, &a.uid, &mut |m| say(m), &mut |_, _| {})?;
            if !o.no_html {
                let (c, m) = db::export_html(&db_path, &base.join("html"), true, &mut |m| say(m), &mut |_, _| {})?;
                say(&format!("  {c} conversations · {m} messages"));
            }
            Ok(())
        })();
        if let Err(e) = step {
            // dọn dữ liệu plaintext dang dở
            if !o.no_zip {
                let _ = fs::remove_dir_all(&base);
            }
            say(&format!("  ✗ ERROR: {e}"));
            failed.push(format!("{}: {e}", a.uid));
            continue;
        }
        if !o.keep_decrypted {
            let _ = fs::remove_dir_all(&dec);
        }

        if o.no_zip {
            say(&format!("  ✔ done: {}", base.display()));
            done.push(base.display().to_string());
            continue;
        }
        let zip = zip_dir.join(format!("ZExport_{}_{stamp}.zip", a.uid));
        match db::pack_and_clean(&base, &a.uid, &zip, &mut |m| say(m), &mut |_, _| {}) {
            Ok(p) => done.push(p.display().to_string()),
            Err(e) => {
                say(&format!("  ✗ {e}"));
                failed.push(format!("{}: {e}", a.uid));
            }
        }
    }
    // thư mục xuất rỗng thì bỏ luôn (remove_dir không xoá được thư mục còn nội dung)
    let _ = fs::remove_dir(&out_root);

    say("\n=== RESULT ===");
    for d in &done {
        say(&format!("  ✔ {d}"));
    }
    for f in &failed {
        say(&format!("  ✗ {f}"));
    }
    if done.is_empty() {
        return Err("no account was processed successfully".into());
    }
    Ok(())
}
