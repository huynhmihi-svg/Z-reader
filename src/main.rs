//! Z-reader — công cụ đọc lại tin nhắn ứng dụng chat từ dữ liệu cục bộ.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod auto;
mod brand;
mod cipher;
mod db;
mod gui;
mod keyfind;
mod log;
mod scan;
mod web;

use std::path::PathBuf;
use std::process::exit;

fn usage() {
    println!(
        "z-reader 1.2 — đọc lại tin nhắn từ dữ liệu cục bộ

CÁCH DÙNG
  z-reader                        TỰ ĐỘNG (nhấp đúp): kiểm tra ứng dụng đang chạy,
                                     giải mã tài khoản đang đăng nhập → DB + HTML → zip → dọn
  z-reader <thư mục dữ liệu>      như trên, nguồn là thư mục kéo thả vào exe
  z-reader auto [thư mục xuất]    như trên, chọn thư mục làm việc tạm
  z-reader gui                    mở giao diện web
  z-reader scan                   liệt kê thư mục dữ liệu tìm được
  z-reader key                    chỉ tìm khoá trong bộ nhớ ứng dụng đang chạy
  z-reader all  <acct> <out>      giải mã + dựng DB + xuất HTML
  z-reader decrypt <acct> <out>   chỉ giải mã ra thư mục plaintext
  z-reader build <dec> <out.db> [--own UID]
  z-reader html  <out.db> <dir>
  z-reader backup <dir> <file.zip>

TÙY CHỌN
  --pass <khoá>   khoá giải mã (mặc định: khoá của phiên bản ứng dụng)
  --keep          giữ lại thư mục decrypted sau khi dựng DB
  --no-html       bỏ qua bước xuất HTML
  --src <thư mục> nguồn dữ liệu (thư mục gốc, `_production` hoặc 1 tài khoản)
  --no-zip        (auto) không nén/dọn, để nguyên thư mục xuất
  --all           (auto) xuất MỌI tài khoản trên máy, mặc định chỉ tài khoản đang hoạt động
"
    );
}

fn default_pass() -> String {
    std::env::var("ZREADER_PASS")
        .ok()
        .or_else(|| cipher::default_pass().map(str::to_string))
        .unwrap_or_default()
}

/// Bản GUI chạy ở subsystem "windows" nên không có cửa sổ console.
/// Khi gọi bằng dòng lệnh, gắn vào console của tiến trình cha để vẫn in được.
#[cfg(windows)]
fn attach_console() {
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}

#[cfg(windows)]
fn utf8_console() {
    extern "system" {
        fn SetConsoleOutputCP(cp: u32) -> i32;
    }
    unsafe {
        SetConsoleOutputCP(65001);
    }
}

#[cfg(not(windows))]
fn utf8_console() {}

fn auto_opts(
    pass: &str,
    pass_given: bool,
    src: Option<PathBuf>,
    out: Option<String>,
    keep: bool,
    no_html: bool,
    no_zip: bool,
    all: bool,
) -> auto::Opts {
    auto::Opts {
        pass: if pass_given { Some(pass.to_string()) } else { None },
        src,
        out,
        keep_decrypted: keep,
        no_html,
        no_zip,
        all,
    }
}

fn run_auto(o: auto::Opts) -> i32 {
    match auto::run(o) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("
LỖI: {e}");
            1
        }
    }
}

fn wait_enter() {
    println!("
Nhấn Enter để đóng…");
    let mut s = String::new();
    let _ = std::io::stdin().read_line(&mut s);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_console();
    }
    utf8_console();
    if args.is_empty() {
        // nhấp đúp: mở giao diện
        let code = match gui::run() {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("LỖI giao diện: {e}");
                1
            }
        };
        exit(code);
    }

    let mut pass = default_pass();
    let mut keep = false;
    let mut no_html = false;
    let mut no_zip = false;
    let mut all = false;
    let mut src: Option<PathBuf> = None;
    let mut pass_given = false;
    let mut own = String::new();
    let mut pos: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pass" => {
                if i + 1 < args.len() {
                    pass = args[i + 1].clone();
                    pass_given = true;
                    i += 1;
                }
            }
            "--keep" => keep = true,
            "--no-html" => no_html = true,
            "--no-zip" => no_zip = true,
            "--all" => all = true,
            "--src" => {
                if i + 1 < args.len() {
                    src = Some(PathBuf::from(&args[i + 1]));
                    i += 1;
                }
            }
            "--own" => {
                if i + 1 < args.len() {
                    own = args[i + 1].clone();
                    i += 1;
                }
            }
            "-h" | "--help" => {
                usage();
                return;
            }
            other => pos.push(other.to_string()),
        }
        i += 1;
    }
    if pos.is_empty() {
        let code = run_auto(auto_opts(&pass, pass_given, src, None, keep, no_html, no_zip, all));
        exit(code);
    }

    let log = |m: &str| println!("{m}");
    let mut nop = |_: usize, _: usize| {};

    match pos[0].as_str() {
        "key" => {
            let ps = keyfind::app_pids();
            eprintln!("ứng dụng pids: {} tiến trình", ps.len());
            for &pid in &ps {
                match keyfind::process_mem_mb(pid) {
                    Some(mb) => eprintln!("  pid {pid}: {mb} MB"),
                    None => eprintln!("  pid {pid}: (không đọc được dung lượng)"),
                }
            }
            match keyfind::find_key() {
                Some(k) => println!("{k}"),
                None => {
                    eprintln!("Không tìm thấy khoá. Mở ứng dụng, đăng nhập, mở vài cuộc trò chuyện rồi thử lại.");
                    exit(1);
                }
            }
        }
        "gui" => web::run(),
        "auto" => {
            let code = run_auto(auto_opts(&pass, pass_given, src, pos.get(1).cloned(), keep, no_html, no_zip, all));
            exit(code);
        }
        "scan" => {
            let found = scan::detect_all(|m| println!("  {m}"));
            println!("\nTìm thấy {} thư mục dữ liệu:", found.len());
            for s in &found {
                println!("{}", s.prod.display());
                for a in &s.accounts {
                    println!(
                        "   {}  · {} file · {}",
                        a.uid,
                        a.files,
                        scan::human(a.bytes as f64)
                    );
                }
            }
        }
        "decrypt" => {
            if pos.len() < 3 {
                usage();
                exit(2);
            }
            let acct = PathBuf::from(&pos[1]);
            let out = PathBuf::from(&pos[2]);
            match db::decrypt_account(&acct, &out, pass.as_bytes(), &mut |m| log(m), &mut nop) {
                Ok(st) => println!("{st:?}"),
                Err(e) => {
                    eprintln!("LỖI: {e}");
                    exit(1);
                }
            }
        }
        "build" => {
            if pos.len() < 3 {
                usage();
                exit(2);
            }
            let dec = PathBuf::from(&pos[1]);
            let out_db = PathBuf::from(&pos[2]);
            if own.is_empty() {
                own = dec
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
            }
            if let Err(e) = db::build_db(&dec, &out_db, &pass, &own, &mut |m| log(m), &mut nop) {
                eprintln!("LỖI: {e}");
                exit(1);
            }
        }
        "html" => {
            if pos.len() < 3 {
                usage();
                exit(2);
            }
            if let Err(e) = db::export_html(
                &PathBuf::from(&pos[1]),
                &PathBuf::from(&pos[2]),
                true,
                &mut |m| log(m),
                &mut nop,
            ) {
                eprintln!("LỖI: {e}");
                exit(1);
            }
        }
        "backup" => {
            if pos.len() < 3 {
                usage();
                exit(2);
            }
            if let Err(e) = db::backup(
                &PathBuf::from(&pos[1]),
                &PathBuf::from(&pos[2]),
                &mut |m| log(m),
                &mut nop,
            ) {
                eprintln!("LỖI: {e}");
                exit(1);
            }
        }
        "all" => {
            if pos.len() < 3 {
                usage();
                exit(2);
            }
            let acct = PathBuf::from(&pos[1]);
            let out_root = db::resolve_out(Some(pos[2].as_str()), &mut |m| log(m));
            let uid = acct
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let base = out_root.join(&uid);
            let dec = base.join("decrypted");
            println!("nguồn: {}", acct.display());
            println!("đích : {}", base.display());
            if let Err(e) = db::decrypt_account(&acct, &dec, pass.as_bytes(), &mut |m| log(m), &mut nop) {
                eprintln!("LỖI: {e}");
                exit(1);
            }
            if let Err(e) = db::build_db(
                &dec,
                &base.join("z_all.db"),
                &pass,
                &uid,
                &mut |m| log(m),
                &mut nop,
            ) {
                eprintln!("LỖI: {e}");
                exit(1);
            }
            if !no_html {
                let _ = db::export_html(
                    &base.join("z_all.db"),
                    &base.join("html"),
                    true,
                    &mut |m| log(m),
                    &mut nop,
                );
            }
            if !keep {
                if std::fs::remove_dir_all(&dec).is_ok() {
                    println!("  đã xoá thư mục decrypted");
                }
            }
        }
        other if PathBuf::from(other).is_dir() => {
            // kéo thả thư mục dữ liệu lên exe
            let code = run_auto(auto_opts(&pass, pass_given, Some(PathBuf::from(other)), None, keep, no_html, no_zip, all));
            wait_enter();
            exit(code);
        }
        other => {
            eprintln!("lệnh không hợp lệ: {other}");
            usage();
            exit(2);
        }
    }
}
