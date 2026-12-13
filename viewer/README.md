# Viewer

Server Python chỉ-đọc, giao diện hai cột: danh sách hội thoại bên trái, dòng tin bên phải, tìm toàn bộ 452k tin trong ~1,5 giây.

```
python3 server.py --db ../ứng dụng-export-.../z_all.db
# http://127.0.0.1:8900
```

Không phụ thuộc thư viện ngoài (chỉ stdlib). Bind 127.0.0.1, mở DB bằng `mode=ro`, không ghi gì.

Endpoint: `/api/stats`, `/api/convs?q=`, `/api/messages?conv=&q=&before=&limit=`, `/api/search?q=`.
