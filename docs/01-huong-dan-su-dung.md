# Hướng dẫn sử dụng

## 1. Yêu cầu

- Windows 10/11 x64.
- Ứng dụng đã cài và **đang đăng nhập** tài khoản cần sao lưu.
- Dung lượng trống ≥ 2,5 lần kích thước dữ liệu ứng dụng.

Không cần cài thêm runtime. File `ZReader.exe` là bản static, tự chứa.

## 2. Chạy nhanh

1. Đặt `ZReader.exe` ở thư mục bất kỳ có quyền ghi.
2. Mở ứng dụng, đăng nhập, mở vài cuộc trò chuyện (để khoá nạp vào RAM).
3. Nhấp đúp `ZReader.exe`; Windows hiện UAC → chọn **Yes** (tool cần quyền admin để đọc bộ nhớ tiến trình).
4. Trong cửa sổ, bấm **Bắt đầu sao lưu**. Thanh tiến trình chạy theo số file đã giải mã, nhật ký bên dưới in từng bước.
5. Khi hiện "Hoàn tất", file `ZExport_<UID>_<thời điểm>.zip` nằm cạnh exe.

Thời gian tham khảo: dữ liệu 2 GB → khoảng 2–3 phút trên SSD (giải mã chạy song song nhiều luồng).

## 3. Công cụ kiểm tra gì trước khi giải mã

| Kiểm tra | Ý nghĩa | Khi không đạt |
|---|---|---|
| Tiến trình `tiến trình ứng dụng` | xác nhận đang đăng nhập trên máy | dừng, yêu cầu mở ứng dụng |
| Thư mục `_production` | tìm dữ liệu ứng dụng | báo không tìm thấy, gợi ý kéo thả nguồn |
| Tài khoản hoạt động | dữ liệu ghi gần nhất | chọn tài khoản đó, in UID + thời điểm |
| Khoá giải mã | thử 40 file mẫu | nếu sai, cảnh báo "KHOÁ KHÔNG KHỚP" |

## 4. Kết quả

```
ZExport_<UID>_<stamp>.zip
└── <UID>/
    ├── z_all.db       SQLite: messages, conversations, media, meta
    └── html/
        ├── index.html    mục lục toàn bộ hội thoại
        └── 0000_*.html   1 trang / hội thoại (tìm kiếm, lọc ngày, lọc người gửi)
```

Chi tiết cột và bảng: [Định dạng dữ liệu](03-dinh-dang-du-lieu.md).

## 5. Tham số thường dùng

### Chỉ định khoá

Khi dữ liệu được chép từ máy khác, hoặc ứng dụng đổi phiên bản:

```
ZReader.exe --pass <32 ký tự hex>
```

Biến môi trường tương đương: `ZREADER_PASS`.

### Xử lý bản sao dữ liệu

```
ZReader.exe --src "D:\\backup\\_production"
```

hoặc kéo thả thư mục chứa `_production` (hay chính thư mục tài khoản có `Core`) lên exe.

### Xuất mọi tài khoản

```
ZReader.exe --all
```

Bỏ qua kiểm tra ứng dụng, xử lý lần lượt từng tài khoản tìm được. Mỗi tài khoản cần khoá riêng; tài khoản không khớp khoá sẽ bị bỏ qua kèm thông báo.

### Giữ plaintext để kiểm tra

```
ZReader.exe --keep --no-html --no-zip
```

Kết quả nằm trong thư mục tạm; nhớ tự xoá sau khi dùng.

## 6. Lệnh chi tiết

```
ZReader.exe scan
ZReader.exe key
ZReader.exe gui
ZReader.exe all    "<thư mục tài khoản>" "<thư mục ra>"
ZReader.exe decrypt "<thư mục tài khoản>" "<thư mục plaintext>"
ZReader.exe build  "<thư mục plaintext>" <file.db> --own <UID>
ZReader.exe html   <file.db> "<thư mục html>"
ZReader.exe backup "<thư mục>" <file.zip>
```

## 7. Sự cố

| Hiện tượng | Nguyên nhân | Cách xử lý |
|---|---|---|
| "Ứng dụng chưa chạy" | không có tiến trình ứng dụng | mở ứng dụng, đăng nhập, chạy lại |
| "KHOÁ KHÔNG KHỚP" | khoá của máy/tài khoản khác | lấy đúng khoá bằng `key` trên máy gốc hoặc `--pass` |
| Thiếu tin vài giờ cuối | ứng dụng đang mở, dữ liệu còn trong `-wal` | đóng ứng dụng rồi chạy lại |
| "không đọc được bảng message" | file DB của hệ thống/bot, không phải hội thoại | bỏ qua, không ảnh hưởng dữ liệu khác |
| Defender chặn | exe chưa ký số | More info → Run anyway |
| Hết dung lượng | cần ~2,5 lần dữ liệu | trỏ `--out` sang ổ trống |

## 8. Lưu ý an toàn dữ liệu

- File zip chứa toàn bộ nội dung chat dạng plaintext: cất ở nơi an toàn, không chia sẻ công khai.
- Sau khi có kết quả, xoá các thư mục `ZExport\work_*\decrypted` nếu còn (chế độ mặc định đã tự xoá).
- Công cụ không gửi dữ liệu ra ngoài; không mở cổng mạng, trừ `gui` (chỉ 127.0.0.1).
