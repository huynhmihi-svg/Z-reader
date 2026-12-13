#!/usr/bin/env python3
"""Viewer SQLite chỉ-đọc cho z_all.db.

    python3 viewer/server.py --db path/to/z_all.db --port 8900

Không ghi vào DB, không gọi mạng ra ngoài, bind 127.0.0.1.
"""
import argparse
import json
import os
import sqlite3
import urllib.parse
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler

ROOT = os.path.dirname(os.path.abspath(__file__))
DB = os.path.join(ROOT, "z_all.db")
NAME_FIX = {}


def q(sql, args=()):
    con = sqlite3.connect("file:%s?mode=ro" % DB, uri=True, timeout=10)
    try:
        cur = con.execute(sql, args)
        cols = [d[0] for d in cur.description]
        rows = [dict(zip(cols, r)) for r in cur.fetchall()]
    finally:
        con.close()
    return rows


def load_name_fix():
    """Hội thoại có tên là UID số: lấy tên người đối thoại từ chính tin nhắn."""
    con = sqlite3.connect("file:%s?mode=ro" % DB, uri=True, timeout=10)
    try:
        rows = con.execute("""select conv_id, name from conversations
                              where name glob '[0-9]*' and name not glob '*[^0-9]*'""").fetchall()
        for cid, _ in rows:
            r = con.execute("""select sender_name from messages
                               where conv_id = ? and is_me = 0 and sender_name <> ''
                                 and sender_name glob '*[^0-9]*' and sender_name <> ?
                               group by sender_name order by count(*) desc limit 1""",
                            (cid, cid)).fetchone()
            if r and r[0]:
                NAME_FIX[cid] = r[0]
    finally:
        con.close()


class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=ROOT, **kw)

    def log_message(self, fmt, *args):
        pass

    def _json(self, obj, code=200):
        body = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        qs = urllib.parse.parse_qs(u.query)
        g = lambda k, d="": qs.get(k, [d])[0]
        try:
            if u.path == "/api/stats":
                row = q("""select (select count(*) from messages) msgs,
                                  (select count(*) from conversations) convs,
                                  (select count(*) from media) media,
                                  (select max(ts_ms) from messages) newest""")[0]
                return self._json(row)

            if u.path == "/api/convs":
                term = "%" + g("q").strip() + "%"
                rows = q("""select conv_id, name, is_group, num_msg from conversations
                            where name like ? order by num_msg desc limit 400""", (term,))
                for r in rows:
                    r["name"] = NAME_FIX.get(r["conv_id"], r["name"])
                return self._json(rows)

            if u.path == "/api/messages":
                conv = g("conv")
                term = "%" + g("q").strip() + "%"
                before = int(g("before", "0") or 0)
                lim = min(int(g("limit", "120") or 120), 400)
                sql = """select msg_id, sender_name, is_me, ts_ms, msg_type, text
                         from messages where conv_id = ?"""
                args = [conv]
                if g("q").strip():
                    sql += " and text like ?"
                    args.append(term)
                if before:
                    sql += " and ts_ms < ?"
                    args.append(before)
                sql += " order by ts_ms desc limit ?"
                args.append(lim)
                return self._json(list(reversed(q(sql, args))))

            if u.path == "/api/search":
                if not g("q").strip():
                    return self._json([])
                term = "%" + g("q").strip() + "%"
                rows = q("""select m.conv_id, c.name conv_name, m.sender_name, m.ts_ms, m.text
                            from messages m left join conversations c on c.conv_id = m.conv_id
                            where m.text like ? order by m.ts_ms desc limit 300""", (term,))
                for r in rows:
                    r["conv_name"] = NAME_FIX.get(r["conv_id"], r["conv_name"])
                return self._json(rows)

            if u.path in ("/", ""):
                self.path = "/index.html"
            return super().do_GET()
        except Exception as e:
            return self._json({"error": str(e)}, 500)


def main():
    global DB
    ap = argparse.ArgumentParser(description="Viewer read-only cho z_all.db")
    ap.add_argument("--db", default=DB, help="đường dẫn z_all.db")
    ap.add_argument("--port", type=int, default=8900)
    args = ap.parse_args()
    DB = os.path.abspath(args.db)
    if not os.path.isfile(DB):
        raise SystemExit("không thấy DB: %s" % DB)
    load_name_fix()
    print("http://127.0.0.1:%d  ·  %d tên hội thoại đã bổ sung" % (args.port, len(NAME_FIX)))
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()
