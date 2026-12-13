//! Giao diện web nhỏ, nhúng trong binary (không cần file ngoài).

use crate::{cipher, db, scan};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::thread;

struct State {
    lines: Vec<String>,
    busy: bool,
    cur: usize,
    total: usize,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State { lines: Vec::new(), busy: false, cur: 0, total: 0 })
    })
}

fn push(line: &str) {
    let mut s = state().lock().unwrap();
    s.lines.push(line.to_string());
    if s.lines.len() > 2000 {
        s.lines.drain(0..500);
    }
}

fn set_progress(cur: usize, total: usize) {
    let mut s = state().lock().unwrap();
    s.cur = cur;
    s.total = total;
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let h = (b[i + 1] as char).to_digit(16);
                let l = (b[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (h, l) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                out.push(b[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query(url: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(q) = url.split_once('?').map(|(_, q)| q) {
        for part in q.split('&') {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            out.push((url_decode(k), url_decode(v)));
        }
    }
    out
}

fn get<'a>(q: &'a [(String, String)], key: &str) -> &'a str {
    q.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

fn run_job(action: String, prod: String, uid: String, out: String, pass: String) {
    {
        let mut s = state().lock().unwrap();
        s.busy = true;
        s.lines.clear();
        s.cur = 0;
        s.total = 0;
    }
    let acct = PathBuf::from(&prod).join(&uid);
    let out_root = crate::db::resolve_out(Some(out.as_str()), &mut |m| push(m));
    push(&format!("  thư mục xuất: {}", out_root.display()));
    let base = out_root.join(&uid);

    let res: Result<(), String> = (|| {
        match action.as_str() {
            "decrypt" | "all" => {
                let dec = base.join("decrypted");
                push(&format!("■ {}", uid));
                db::decrypt_account(
                    &acct,
                    &dec,
                    pass.as_bytes(),
                    &mut |m| push(m),
                    &mut |c, t| set_progress(c, t),
                )?;
                db::build_db(
                    &dec,
                    &base.join("z_all.db"),
                    &pass,
                    &uid,
                    &mut |m| push(m),
                    &mut |c, t| set_progress(c, t),
                )?;
                if action == "all" {
                    db::export_html(
                        &base.join("z_all.db"),
                        &base.join("html"),
                        true,
                        &mut |m| push(m),
                        &mut |c, t| set_progress(c, t),
                    )?;
                }
                Ok(())
            }
            "html" => {
                let dbb = base.join("z_all.db");
                if !dbb.exists() {
                    return Err(format!("chưa có DB: {}", dbb.display()));
                }
                db::export_html(
                    &dbb,
                    &base.join("html"),
                    true,
                    &mut |m| push(m),
                    &mut |c, t| set_progress(c, t),
                )
                .map(|_| ())
            }
            "backup" => {
                let stamp = db::fmt_dt(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0),
                )
                .replace([' ', ':'], "_");
                let zip = out_root.join("_backup").join(format!("{uid}_{stamp}.zip"));
                db::backup(&acct, &zip, &mut |m| push(m), &mut |c, t| set_progress(c, t))
                    .map(|_| ())
            }
            other => Err(format!("hành động lạ: {other}")),
        }
    })();

    match res {
        Ok(()) => push("● xong"),
        Err(e) => push(&format!("✗ ERROR: {e}")),
    }
    let mut s = state().lock().unwrap();
    s.busy = false;
}

pub fn run() {
    let server = match tiny_http::Server::http("127.0.0.1:0") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("không mở được cổng: {e}");
            return;
        }
    };
    let port = match server.server_addr().to_ip() {
        Some(a) => a.port(),
        None => 0,
    };
    let url = format!("http://127.0.0.1:{port}/");
    println!("Z-reader đang chạy tại {url}");
    println!("(đóng cửa sổ này để thoát)");
    let _ = std::process::Command::new("cmd")
        .args(["/c", "start", "", &url])
        .spawn();

    for req in server.incoming_requests() {
        let url_path = req.url().to_string();
        let path = url_path.split('?').next().unwrap_or("/").to_string();
        let q = query(&url_path);

        let (body, ctype) = match path.as_str() {
            "/" => (INDEX_HTML.replace("__OUT__", &crate::db::default_out()), "text/html; charset=utf-8"),
            "/api/scan" => {
                let found = scan::detect_all(|_m| {});
                let mut js = String::from("{\"sources\":[");
                for (i, s) in found.iter().enumerate() {
                    if i > 0 {
                        js.push(',');
                    }
                    js.push_str(&format!(
                        "{{\"prod\":\"{}\",\"accounts\":[",
                        json_escape(&s.prod.display().to_string())
                    ));
                    for (j, a) in s.accounts.iter().enumerate() {
                        if j > 0 {
                            js.push(',');
                        }
                        js.push_str(&format!(
                            "{{\"uid\":\"{}\",\"files\":{},\"bytes\":{},\"human\":\"{}\"}}",
                            json_escape(&a.uid),
                            a.files,
                            a.bytes,
                            scan::human(a.bytes as f64)
                        ));
                    }
                    js.push_str("]}");
                }
                js.push_str("]}");
                (js, "application/json; charset=utf-8")
            }
            "/api/log" => {
                let from: usize = get(&q, "from").parse().unwrap_or(0);
                let s = state().lock().unwrap();
                let mut js = format!(
                    "{{\"busy\":{},\"cur\":{},\"total\":{},\"from\":{},\"lines\":[",
                    s.busy, s.cur, s.total, from
                );
                for (i, l) in s.lines.iter().enumerate().skip(from) {
                    if i > from {
                        js.push(',');
                    }
                    js.push_str(&format!("\"{}\"", json_escape(l)));
                }
                js.push_str("]}");
                (js, "application/json; charset=utf-8")
            }
            "/api/run" => {
                let busy = state().lock().unwrap().busy;
                if busy {
                    ("{\"ok\":false,\"err\":\"đang chạy\"}".to_string(), "application/json")
                } else {
                    let action = get(&q, "action").to_string();
                    let prod = get(&q, "prod").to_string();
                    let uid = get(&q, "uid").to_string();
                    let out = get(&q, "out").to_string();
                    let pass = {
                        let p = get(&q, "pass").to_string();
                        if p.is_empty() {
                            cipher::default_pass().map(str::to_string).unwrap_or_default()
                        } else {
                            p
                        }
                    };
                    thread::spawn(move || run_job(action, prod, uid, out, pass));
                    ("{\"ok\":true}".to_string(), "application/json")
                }
            }
            _ => ("not found".to_string(), "text/plain"),
        };

        let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], ctype.as_bytes())
            .unwrap();
        let resp = tiny_http::Response::from_string(body)
            .with_header(header)
            .with_header(
                tiny_http::Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).unwrap(),
            );
        let _ = req.respond(resp);
    }
}

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="vi"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Z-reader</title>
<style>
:root{color-scheme:dark}
*{box-sizing:border-box}
body{margin:0;background:#0f1319;color:#d7e2f0;font:14px/1.5 "Segoe UI",system-ui,sans-serif}
.wrap{max-width:960px;margin:0 auto;padding:22px}
h1{font-size:18px;margin:0 0 2px;font-weight:600}
.sub{color:#6f8296;font-size:12px;margin-bottom:18px}
.card{background:#161c24;border:1px solid #222c38;border-radius:10px;padding:14px 16px;margin-bottom:12px}
.card h2{font-size:12px;letter-spacing:.06em;text-transform:uppercase;color:#7d90a5;margin:0 0 10px;font-weight:600}
label{display:block;font-size:12px;color:#8fa2b6;margin:8px 0 4px}
select,input{width:100%;background:#0d1218;border:1px solid #263141;color:#d7e2f0;
border-radius:7px;padding:8px 10px;font:inherit;outline:none}
select:focus,input:focus{border-color:#2f6fd0}
.row{display:flex;gap:10px}.row>*{flex:1}
.btns{display:flex;gap:8px;margin-top:12px;flex-wrap:wrap}
button{background:#1f6feb;border:0;color:#fff;border-radius:7px;padding:9px 16px;
font:inherit;font-weight:500;cursor:pointer}
button.alt{background:#243040;color:#cfdcea}
button:disabled{opacity:.45;cursor:default}
#bar{height:4px;background:#1b2430;border-radius:3px;overflow:hidden;margin:12px 0 0}
#fill{height:100%;width:0;background:#1f6feb;transition:width .15s}
#log{background:#0a0e13;border:1px solid #1d2633;border-radius:8px;padding:10px;
height:280px;overflow:auto;font:12px/1.45 Consolas,monospace;white-space:pre-wrap;color:#a9bccf}
#log .err{color:#ff7b72}#log .ok{color:#5ddb9a}
.hint{font-size:11px;color:#63768a;margin-top:6px}
</style></head><body><div class="wrap">
<h1>Z-reader</h1>
<div class="sub">Đọc lại tin nhắn ứng dụng chat từ dữ liệu cục bộ — giải mã · DB · HTML · backup</div>

<div class="card">
  <h2>1 · Nguồn dữ liệu</h2>
  <label>Thư mục dữ liệu tìm được</label>
  <select id="src" onchange="fillAccounts()"></select>
  <label>Tài khoản</label>
  <select id="acct"></select>
  <div class="hint" id="scanhint">đang quét…</div>
</div>

<div class="card">
  <h2>2 · Tuỳ chọn</h2>
  <div class="row">
    <div><label>Thư mục xuất</label><input id="out" name="z_out_dir" autocomplete="off" spellcheck="false" value="__OUT__"></div>
    <div><label>Khoá giải mã</label><input id="pass" name="z_key" type="password" autocomplete="new-password" placeholder="mặc định"></div>
  </div>
</div>

<div class="card">
  <h2>3 · Chạy</h2>
  <div class="btns">
    <button onclick="run('all')">① Giải mã → DB → HTML</button>
    <button class="alt" onclick="run('decrypt')">Chỉ giải mã + DB</button>
    <button class="alt" onclick="run('html')">Xuất lại HTML</button>
    <button class="alt" onclick="run('backup')">③ Backup ZIP</button>
  </div>
  <div id="bar"><div id="fill"></div></div>
</div>

<div class="card">
  <h2>Nhật ký</h2>
  <div id="log"></div>
</div>

<script>
let SOURCES=[], cursor=0, timer=null;
async function scanNow(){
  const r = await fetch('/api/scan'); const j = await r.json();
  SOURCES = j.sources||[];
  const sel = document.getElementById('src'); sel.innerHTML='';
  SOURCES.forEach((s,i)=>{
    const o=document.createElement('option'); o.value=i;
    o.textContent=`${s.prod}  (${s.accounts.length} tài khoản)`; sel.appendChild(o);
  });
  document.getElementById('scanhint').textContent =
    SOURCES.length? `tìm thấy ${SOURCES.length} thư mục` : 'không tìm thấy — chọn thủ công chưa hỗ trợ ở bản này';
  fillAccounts();
}
function fillAccounts(){
  const s = SOURCES[document.getElementById('src').value||0]; if(!s) return;
  const sel=document.getElementById('acct'); sel.innerHTML='';
  s.accounts.forEach(a=>{
    const o=document.createElement('option'); o.value=a.uid;
    o.textContent=`${a.uid} · ${a.files} file · ${a.human}`; sel.appendChild(o);
  });
}
async function run(action){
  const s = SOURCES[document.getElementById('src').value||0]; if(!s) return alert('chưa có nguồn');
  const uid = document.getElementById('acct').value;
  const out = document.getElementById('out').value;
  const pass = document.getElementById('pass').value;
  const p = new URLSearchParams({action, prod:s.prod, uid, out, pass});
  const r = await fetch('/api/run?'+p.toString()); const j = await r.json();
  if(!j.ok){ alert(j.err||'không chạy được'); return; }
  cursor=0; document.getElementById('log').textContent='';
  poll();
}
function poll(){
  clearTimeout(timer);
  fetch('/api/log?from='+cursor).then(r=>r.json()).then(j=>{
    const box=document.getElementById('log');
    (j.lines||[]).forEach(l=>{
      const d=document.createElement('div');
      if(l.startsWith('✗')||l.includes('LỖI')||l.includes('⚠')) d.className='err';
      else if(l.startsWith('✔')||l.startsWith('●')) d.className='ok';
      d.textContent=l; box.appendChild(d);
    });
    cursor += (j.lines||[]).length;
    box.scrollTop = box.scrollHeight;
    const total=j.total||0, cur=j.cur||0;
    document.getElementById('fill').style.width = total? (100*cur/total).toFixed(1)+'%' : '0%';
    document.querySelectorAll('button').forEach(b=>b.disabled=j.busy);
    timer=setTimeout(poll, 600);
  }).catch(()=>{ timer=setTimeout(poll, 1500); });
}
scanNow(); poll();
</script></div></body></html>"#;
