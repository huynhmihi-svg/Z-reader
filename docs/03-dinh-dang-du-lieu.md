# Định dạng dữ liệu

## 1. Bố cục dữ liệu ứng dụng chat (nguồn)

```
<thư mục dữ liệu>\message\Database\_production\
├── Qos.db                    dùng chung, không chứa tin nhắn
├── SecureLocalstorage.db     dùng chung
├── Storage.db                dùng chung
├── Trust.db                  dùng chung
├── Encrypt\DBState.db        trạng thái mã hoá
├── Migrate\
└── <UID>\                    một thư mục / tài khoản
    ├── Core\
    │   ├── Index.db          conversation, friends_info, "group"
    │   ├── Message\
    │   │   ├── <convId>.db   bảng message của từng hội thoại
    │   │   └── ...
    │   └── Media.db          image, file, link
    ├── MsgInfo.db
    ├── Reaction.db
    ├── E2ee.db
    ├── Meta.db
    └── Res.db
```

Mọi file `.db` đều là SQLCipher. Mỗi tài khoản có khoá riêng.

## 2. Schema `z_all.db` (kết quả)

```sql
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
-- messages, media, created, tool

CREATE TABLE conversations(
    conv_id TEXT PRIMARY KEY,
    name TEXT,
    is_group INTEGER,
    num_msg INTEGER,
    exported INTEGER DEFAULT 0
);

CREATE TABLE messages(
    row_id INTEGER PRIMARY KEY AUTOINCREMENT,
    msg_id TEXT,          -- id tin nhắn phía ứng dụng
    cli_msg_id TEXT,      -- id do client sinh; dùng để khử trùng
    conv_id TEXT,         -- UID (chat 1-1) hoặc g<id> (nhóm)
    conv_name TEXT,       -- tên hội thoại tại thời điểm xuất
    sender_id TEXT,       -- UID người gửi; "0" là chính mình
    sender_name TEXT,     -- "Tôi" nếu is_me = 1
    is_me INTEGER,        -- 1 = tin của tài khoản đang đăng nhập
    ts_ms INTEGER,        -- epoch ms (UTC)
    sent_at TEXT,         -- "yyyy-mm-dd hh:mm:ss" giờ Việt Nam
    msg_type INTEGER,     -- xem bảng dưới
    text TEXT,            -- nội dung đã bóc JSON, để hiển thị
    raw_text TEXT         -- payload gốc (JSON) hoặc văn bản gốc
);

CREATE UNIQUE INDEX ux_msg_cli ON messages(conv_id, cli_msg_id)
    WHERE cli_msg_id <> '';
CREATE INDEX idx_msg_conv ON messages(conv_id, ts_ms);
CREATE INDEX idx_msg_ts   ON messages(ts_ms);

CREATE TABLE media(
    conv_id TEXT,
    cli_msg_id TEXT,
    kind TEXT,            -- image | file | link
    title TEXT,
    url TEXT,
    local_path TEXT,      -- đường dẫn tuyệt đối trên máy xuất
    file_exists INTEGER   -- 1 nếu file còn tồn tại
);
```

### Quy ước

| Quy ước | Chi tiết |
|---|---|
| `ts_ms` | epoch mili giây **UTC**, giữ nguyên từ ứng dụng |
| `sent_at` | chuỗi giờ **Việt Nam (+07)** do tool sinh thêm |
| `conv_id` | chat 1-1 = UID người kia; nhóm = `g` + id |
| `sender_id` | `0` hoặc UID chủ tài khoản = tin của mình |
| `is_me` | 1 khi `sender_id` là chủ tài khoản |
| `raw_text` | luôn có; `text` là bản đã xử lý |

## 3. Kiểu tin nhắn (`msg_type`)

| Giá trị | Ý nghĩa | Cách hiển thị trong `text` |
|---:|---|---|
| 1 | văn bản | nguyên văn |
| 2, 3, 31, 32 | ảnh | `Ảnh · <url>` |
| 4 | sticker / emoji | `Sticker / emoji` |
| 6 | bong bóng đặc biệt (cuộc gọi, link card) | `Cuộc gọi` / `Cuộc gọi nhỡ` / tiêu đề + url |
| 10 | sticker | `Sticker / emoji` |
| 11 | tin thoại | `Voice` |
| 17 | thông báo vị trí / hệ thống | nguyên văn |
| 18 | video / media | `Video / media · <n>s` |
| 19, 21, 22 | file | `<tên file> · <url>` |
| 20 | tin đã thu hồi | `Tin nhắn đã được thu hồi` |
| 24 | link | tiêu đề + url |
| 25 | danh thiếp / thông tin tài khoản | `Thông tin tài khoản · <mô tả>` |
| 26 | thẻ nội dung khác | tiêu đề / url nếu có |
| 46 | bình chọn | tiêu đề |
| 52 | thẻ QR / chuyển khoản (`zinstant`) | `Thẻ QR / chuyển khoản` |

### Payload JSON thường gặp

```json
// type 4 — sticker
{"id":23037,"catId":10398,"type":7}

// type 6 — cuộc gọi
{"title":"sendBubbleMessage","description":"Cuộc gọi","action":"recommened.calltime","params":"..."}

// type 6 — link card
{"title":"https://example.com","description":"...","href":"https://example.com"}

// type 25 — danh thiếp
{"action":"show.profile","description":"Thứ Bảy, 1 tháng 8 lúc 10:00","href":"https://res-ứng dụng..."}

// type 52 — zinstant
{"action":"zinstant.bankcard","params":"{\"item\":{\"zinstantdata_id\":\"templateId=11845\"}}"}
```

`humanize()` đọc các khoá `title`, `description`, `href`, `hdUrl`, `normalUrl`, `action`, `params`; `params` được parse lồng thêm một cấp. Mảng card (quảng cáo `l.a.header.only`) lấy tối đa 3 tiêu đề đầu.

## 4. Khử trùng

ứng dụng lưu nhiều bản của cùng một tin (gửi lại, sửa, đồng bộ thiết bị) với `msg_id` khác nhau nhưng **cùng `cli_msg_id`**. Vì vậy khoá khử trùng là `(conv_id, cli_msg_id)`; dòng nào `cli_msg_id` rỗng thì giữ nguyên.

Thực tế loại được vài phần trăm dòng, tuỳ tài khoản và mức đồng bộ nhiều thiết bị.

## 5. Tên hội thoại

Thứ tự ưu tiên:

1. `friends_info.displayName`, nếu rỗng thì `tên hiển thị phụ`.
2. `group.displayName`.
3. Nếu vẫn là chuỗi số hoặc rỗng: tên người gửi không phải "Tôi", không phải chuỗi số, xuất hiện nhiều nhất trong hội thoại.
4. Cuối cùng: giữ `conv_id`.

Các hội thoại còn tên số là nhóm mà mọi thành viên đều hiển thị bằng ID (bot, spam, 0–133 tin).

## 6. Truy vấn mẫu

```sql
-- 20 tin mới nhất
select datetime(ts_ms/1000,'unixepoch','+7 hours') t, conv_name, sender_name, substr(text,1,120)
from messages order by ts_ms desc limit 20;

-- tin trong một hội thoại
select datetime(ts_ms/1000,'unixepoch','+7 hours') t, sender_name, text
from messages where conv_id = '<conv_id>' order by ts_ms;

-- file đã gửi kèm link
select datetime(ts_ms/1000,'unixepoch','+7 hours') t, conv_name, text
from messages where msg_type in (19,21,22) order by ts_ms desc limit 50;

-- thống kê theo tháng
select strftime('%Y-%m', ts_ms/1000, 'unixepoch', '+7 hours') thang, count(*) n
from messages group by 1 order by 1 desc;

-- hội thoại nhiều tin nhất
select c.name, count(*) n from messages m
join conversations c on c.conv_id = m.conv_id
group by m.conv_id order by n desc limit 10;
```

## 7. HTML

Mỗi trang là một file độc lập (không phụ thuộc mạng): danh sách tin, ô tìm kiếm, lọc ngày, lọc người gửi, lọc loại, nút tải CSV. `index.html` liệt kê toàn bộ hội thoại kèm số tin.

## 8. Viewer SQLite (tuỳ chọn)

`viewer/` chứa server Python chỉ-đọc và giao diện hai cột (danh sách hội thoại + dòng tin), có tìm toàn bộ 452k tin trong ~1,5 giây:

```
python3 viewer/server.py --db path/to/z_all.db
# http://127.0.0.1:8900
```
