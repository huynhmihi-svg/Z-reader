# Phát triển

## Môi trường

| Thành phần | Phiên bản đã dùng |
|---|---|
| Rust | 1.99.1 (stable) |
| Toolchain | `stable-x86_64-pc-windows-msvc` |
| VS Build Tools | 2022, workload "Desktop development with C++" |
| Hệ điều hành build | Windows 10/11 x64 |

Rustup và cargo có thể đặt ngoài ổ hệ thống; khi đó phải export biến môi trường trước khi build:

```bat
set "RUSTUP_HOME=D:\rust\rustup"
set "CARGO_HOME=D:\rust\cargo"
set "TEMP=D:\tmp"
set "TMP=D:\tmp"
call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\Tools\VsDevCmd.bat" -arch=x64
cargo build --release
```

`build.bat` trong repo làm đúng các bước trên, đường dẫn tương đối với thư mục dự án.

## Cấu hình build

`.cargo/config.toml`:

```toml
[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]
```

`crt-static` liên kết CRT tĩnh: exe không cần VC++ Redistributable trên máy đích.

Bản phát hành nhúng manifest `requireAdministrator` (cần quyền đọc bộ nhớ tiến trình) và icon `assets/z.ico` qua `build.rs` + `winres`. Bản chạy thử không UAC:

```bat
set ZR_NO_ADMIN=1
cargo build --release
```

`Cargo.toml` bật:

```toml
[profile.release]
opt-level = "z"
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

Kết quả: ~1,9 MB, không phụ thuộc runtime, không ký số.

## Quy ước code

- Không dùng async runtime; toàn bộ là hàm đồng bộ, lỗi trả `Result<_, String>` với thông điệp tiếng Việt cho người dùng cuối.
- Không `unwrap()` trên dữ liệu từ file ứng dụng; dùng `Option`/`unwrap_or` và đếm lỗi.
- Log tiến trình qua closure `Logger = &mut dyn FnMut(&str)`, không in trực tiếp trong thư viện.
- Mọi truy vấn đọc nguồn ứng dụng mở ở `SQLITE_OPEN_READ_ONLY`, kèm `PRAGMA temp_store=MEMORY`.
- Thời gian hiển thị luôn quy đổi +07 tại `split_ms`; không cộng offset rải rác.
- Chuỗi hiển thị HTML phải qua `esc()`.

## Kiểm thử thủ công trước khi phát hành

1. Build sạch: `cargo build --release` không cảnh báo mới.
2. Chạy `scan` trên máy có ứng dụng: phải liệt kê đúng tài khoản.
3. Chạy `auto` trên thư mục trống chỉ có exe: phải in khối "TRẠNG THÁI ỨNG DỤNG", chọn đúng tài khoản đang hoạt động.
4. Kiểm tra zip: có `<UID>/z_all.db` + `<UID>/html/index.html`; mở index bằng trình duyệt.
5. Kiểm tra DB: `pragma quick_check` trả `ok`.
6. Kiểm tra dọn dẹp: thư mục `ZExport\work_*` không còn sau khi chạy.
7. Chạy lại với ứng dụng đã tắt: phải dừng kèm hướng dẫn.

## Phát hành

1. Tăng `version` trong `Cargo.toml`.
2. `cargo build --release`.
3. Đổi tên `target\release\z-reader.exe` → `ZReader.exe`.
4. Tạo GitHub Release kèm exe và `HUONG-DAN.md`.
5. Ghi SHA-256 của exe vào phần mô tả release.

Workflow `.github/workflows/build.yml` tự build trên `windows-latest` khi push tag `v*` và đính kèm artifact.

## Gỡ lỗi

| Lỗi | Nguyên nhân | Cách xử lý |
|---|---|---|
| `LNK1104: cannot open ...lnk*.tmp` | TEMP bị chặn | trỏ `TEMP`/`TMP` sang thư mục ghi được |
| `link.exe not found` | chưa gọi VsDevCmd | chạy qua `build.bat` |
| `error[E0463]: can't find crate` | sai toolchain | `rustup default stable-x86_64-pc-windows-msvc` |
| Exe báo "không đọc được tin nhắn nào" | khoá sai hoặc DB khác định dạng | lấy khoá bằng `ZReader.exe key`, truyền `--pass` |
| Giải mã xong nhưng chữ rác | XOR sai kiểu code unit hoặc khoá lệch | kiểm tra `cipher::decrypt_field`, chạy `key` trên máy gốc |
| HTML 0 hội thoại | Index.db không đọc được | tool tự dựng lại danh sách từ bảng `messages`; kiểm tra `_production` có đúng tài khoản |

## Cấu trúc repo

```
z-reader/
├── .cargo/config.toml
├── .github/workflows/build.yml
├── Cargo.toml
├── Cargo.lock
├── build.bat
├── src/
├── docs/
├── viewer/
├── README.md
├── LICENSE
└── .gitignore
```

Không commit: `target/`, `*.db`, `*.zip`, `*.log`, bản backup `*.bak-*`, dữ liệu ứng dụng.
