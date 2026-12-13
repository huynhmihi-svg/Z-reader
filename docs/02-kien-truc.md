# Kiến trúc

## Tổng quan

```
src/
├── main.rs       CLI: phân tích tham số, chọn lệnh
├── auto.rs       luồng tự động: trạng thái ứng dụng → chọn tài khoản → khoá → giải mã → DB → HTML → zip
├── scan.rs       dò thư mục dữ liệu ứng dụng, thống kê tài khoản
├── keyfind.rs    quét bộ nhớ tiến trình ứng dụng tìm khoá SQLCipher; mở ứng dụng khi cần
├── gui.rs        cửa sổ desktop (eframe/egui): trạng thái, nút chạy, tiến trình, log
├── log.rs        kênh log/progress dùng chung cho console và GUI
├── cipher.rs     lớp mã hoá: SQLCipher page + XOR UTF-16 cho nội dung
├── db.rs         giải mã hàng loạt, dựng SQLite, xuất HTML, nén ZIP, backup
└── web.rs        giao diện web cục bộ (`gui`)
```

Không dùng async runtime. Bước giải mã chạy song song bằng rayon theo lô 24 file; các bước còn lại tuần tự để giữ thứ tự và dễ dọn dẹp.

## Luồng `auto`

```
find_accounts()
   ├─ nếu có --src: resolve_source(--src)
   ├─ nếu có dữ liệu cạnh exe: resolve_source(exe_dir)
   └─ ngược lại: detect_all() quét APPDATA/LOCALAPPDATA/USERPROFILE + ổ C→N
        │
        ▼
kiểm tra keyfind::app_running()  (bỏ qua khi --all hoặc --src)
        │
        ▼
sắp xếp theo (mtime gần nhất, dung lượng) → chọn 1 tài khoản
        │
        ▼
pick_key(acct)
   ├─ --pass
   ├─ ZREADER_PASS
   ├─ cipher::DEFAULT_PASS  (khoá của phiên bản ứng dụng 26.10.x)
   └─ keyfind::find_key()   (quét RAM; tự mở ứng dụng nếu chưa chạy, chờ tối đa 60 giây)
        │
        ▼
decrypt_account(acct, decrypted/, key)     ← ghi plaintext tạm
        │
        ▼
build_db(decrypted/, z_all.db, key, uid)
        │
        ▼
export_html(z_all.db, html/)            ← 1 trang / hội thoại + index
        │
        ▼
pack_and_clean(work_dir, uid, zip)         ← nén, kiểm tra, xoá plaintext
```

## Hai lớp mã hoá

### 1. File `.db` — SQLCipher

| Thông số | Giá trị |
|---|---|
| KDF | PBKDF2-HMAC-SHA512 |
| Số vòng | 256.000 |
| Salt | 16 byte đầu file (không mã hoá) |
| Cipher | AES-256-CBC |
| Page size | 4096 |
| Reserved | 80 byte / page |
| IV | 16 byte tại offset 4016 |
| HMAC | 64 byte tại offset 4032 |
| Page 1 | bỏ 16 byte đầu, phần còn lại giải mã từ offset 16 của header SQLite |

`cipher.rs` xử lý từng page độc lập; không cần mở cả file vào RAM.

### 2. Nội dung tin nhắn — XOR

Nội dung được XOR bằng **UTF-16 code unit** (tương đương `charCodeAt()` của JS), không phải code point. Đây là điểm dễ sai: nếu XOR theo code point của Rust/Python, emoji và ký tự ngoài BMP sẽ làm lệch khoá và phần sau thành rác.

Cùng một khoá dùng cho cả hai lớp.

### Khoá ở đâu ra

ứng dụng sinh khoá 32 ký tự hex khi đăng nhập và giữ trong RAM. Khi mở DB, ứng dụng gọi `PRAGMA key="..."`, nên chuỗi khoá tồn tại trong bộ nhớ tiến trình `tiến trình ứng dụng`. `keyfind.rs`:

1. Liệt kê tiến trình bằng `CreateToolhelp32Snapshot`.
2. `OpenProcess` + `VirtualQueryEx` + `ReadProcessMemory` trên vùng committed.
3. Tìm mẫu `PRAGMA key="<hex>"` và trả chuỗi hex.

Không đọc file cấu hình, không dùng dịch vụ ngoài.

## Dựng DB tổng hợp

1. Đọc `Core/Index.db` → `conversation`, `friends_info`, `group` (sau khi giải mã) để lấy danh sách hội thoại và tên.
2. Đọc `Media.db` → bảng `image`, `file`, `link` → bảng `media`.
3. Với mỗi file `Core/Message/<convId>.db`: đọc bảng `message`, giải mã từng cột văn bản, chèn vào `messages`.
4. Khử trùng bằng unique index `(conv_id, cli_msg_id)` + `INSERT OR IGNORE`.
5. Nếu tên hội thoại rỗng hoặc toàn số: lấy tên người gửi (không phải "Tôi") xuất hiện nhiều nhất.
6. `humanize()` bóc JSON thành chữ đọc được, giữ bản gốc ở `raw_text`.
7. Tạo index `(conv_id, ts_ms)`, `(ts_ms)`, `(conv_id)` cho `media`.

Toàn bộ chạy trong một transaction lớn với `journal_mode=OFF`, `synchronous=OFF`, `temp_store=MEMORY` để nhanh; đổi lại, mất điện giữa chừng thì file DB dở dang bị xoá và chạy lại.

## Xuất HTML

Mỗi hội thoại một file, tên `<số thứ tự>_<convId>.html`, nội dung nhúng toàn bộ tin nhắn + CSS + JS lọc tại chỗ:

- tìm theo chữ,
- lọc khoảng ngày,
- lọc người gửi,
- lọc loại (văn bản / file / ảnh / khác),
- tải CSV của phần đang lọc.

`index.html` liệt kê toàn bộ hội thoại kèm số tin.

## Đóng gói

`pack_and_clean`:

1. Nén tất cả file trong thư mục làm việc vào `<zip>.part` (deflate).
2. Đọc lại zip để kiểm tra số entry.
3. Đổi tên thành `ZExport_<UID>_<yyyymmdd_hhmm>.zip`.
4. Xoá `work_<stamp>_<UID>` sau khi kiểm tra thành công. Nếu zip lỗi, giữ nguyên thư mục và báo lỗi.

`zip` nằm cạnh exe; nếu thư mục exe không ghi được, dùng thư mục hiện hành.

## Xử lý lỗi

- Mỗi tài khoản là một đơn vị độc lập: lỗi ở tài khoản này không dừng tài khoản khác.
- Giải mã thất bại từng file được đếm và báo, không ném lỗi toàn cục.
- Cờ `--keep` giữ plaintext để điều tra; mặc định luôn xoá.

## Hiệu năng (tham khảo)

| Bước | Dữ liệu ~2 GB |
|---|---:|
| quét nguồn | vài giây |
| giải mã toàn bộ | 5–7 phút |
| dựng DB | dưới 1 phút |
| xuất HTML | 2–3 phút |
| nén zip | 2–3 phút |

Phần lớn thời gian nằm ở giải mã (I/O + PBKDF2 mỗi file) và nén. SSD nhanh hơn HDD đáng kể.
