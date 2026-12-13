//! Dò thư mục dữ liệu của ứng dụng trên máy.

use crate::brand;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::{DirEntry, WalkDir};

#[derive(Clone, Debug)]
pub struct Account {
    pub uid: String,
    pub path: PathBuf,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub root: PathBuf,
    pub prod: PathBuf,
    pub accounts: Vec<Account>,
}

pub fn human(mut n: f64) -> String {
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024.0 {
            return format!("{n:.0} {unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.1} PB")
}

fn skip_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache" | "code cache" | "gpucache" | "blob_storage" | "logs" | "node_modules"
    )
}

fn count_dbs(path: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    for e in WalkDir::new(path).into_iter().filter_map(Result::ok) {
        if e.file_type().is_file() && e.path().extension().map_or(false, |x| x == "db") {
            files += 1;
            bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    (files, bytes)
}

/// Các vị trí ứng dụng thường đặt dữ liệu.
pub fn candidate_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let a = brand::app();
    let d1 = brand::data_dir();
    let d2 = format!("{a}Data2");
    let pcd = brand::pc_dir();
    for var in ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "ProgramData"] {
        if let Ok(base) = env::var(var) {
            for name in [d1.as_str(), a.as_str(), pcd.as_str(), d2.as_str()] {
                let p = Path::new(&base).join(name);
                if p.is_dir() && !roots.contains(&p) {
                    roots.push(p);
                }
            }
        }
    }
    let needle = a.to_lowercase();
    for letter in 'C'..='N' {
        let base = PathBuf::from(format!("{letter}:\\"));
        if !base.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&base) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !name.contains(&needle) {
                continue;
            }
            if matches!(name.as_str(), "zexport" | "z_backup" | "z backup") {
                continue;
            }
            let p = entry.path();
            if p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    roots
}

/// Tìm các thư mục `_production` bên trong `root`.
pub fn find_production_dirs(root: &Path) -> Vec<PathBuf> {
    let mut hits = Vec::new();
    let walker = WalkDir::new(root)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e: &DirEntry| {
            if e.depth() == 0 {
                return true;
            }
            !skip_dir(&e.file_name().to_string_lossy())
        });
    for e in walker.filter_map(Result::ok) {
        if e.file_type().is_dir()
            && e.file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("_production")
        {
            hits.push(e.path().to_path_buf());
        }
    }
    hits
}

pub fn accounts_in(prod: &Path) -> Vec<Account> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(prod) else { return out };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    for uid in names {
        let path = prod.join(&uid);
        if !path.join("Core").is_dir() {
            continue;
        }
        let (files, bytes) = count_dbs(&path);
        if files == 0 {
            continue;
        }
        out.push(Account { uid, path, files, bytes });
    }
    out
}

/// Quét toàn bộ máy.
pub fn detect_all(mut log: impl FnMut(&str)) -> Vec<Source> {
    let mut found: Vec<Source> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for root in candidate_roots() {
        log(&format!("quét: {}", root.display()));
        for prod in find_production_dirs(&root) {
            if seen.contains(&prod) {
                continue;
            }
            seen.push(prod.clone());
            let accounts = accounts_in(&prod);
            if !accounts.is_empty() {
                found.push(Source { root: root.clone(), prod, accounts });
            }
        }
    }
    found
}

/// Người dùng có thể chọn thư mục gốc, `_production`, hoặc 1 tài khoản.
pub fn resolve_source(path: &Path) -> Vec<Source> {
    if path.join("Core").is_dir() {
        let (files, bytes) = count_dbs(path);
        return vec![Source {
            root: path.parent().and_then(|p| p.parent()).unwrap_or(path).to_path_buf(),
            prod: path.parent().unwrap_or(path).to_path_buf(),
            accounts: vec![Account {
                uid: path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default(),
                path: path.to_path_buf(),
                files,
                bytes,
            }],
        }];
    }
    let mut prods = find_production_dirs(path);
    if path
        .file_name()
        .map_or(false, |n| n.to_string_lossy().eq_ignore_ascii_case("_production"))
    {
        prods = vec![path.to_path_buf()];
    }
    let mut out = Vec::new();
    for prod in prods {
        let accounts = accounts_in(&prod);
        if !accounts.is_empty() {
            out.push(Source { root: path.to_path_buf(), prod, accounts });
        }
    }
    out
}
