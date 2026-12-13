//! Kênh log/progress dùng chung: console và GUI cùng nhận.

use std::sync::{Mutex, OnceLock};

pub type Sink = Box<dyn Fn(&str) + Send + 'static>;
pub type ProgressSink = Box<dyn Fn(usize, usize) + Send + 'static>;

static SINK: OnceLock<Mutex<Option<Sink>>> = OnceLock::new();
static PROG: OnceLock<Mutex<Option<ProgressSink>>> = OnceLock::new();

fn sink_slot() -> &'static Mutex<Option<Sink>> {
    SINK.get_or_init(|| Mutex::new(None))
}

fn prog_slot() -> &'static Mutex<Option<ProgressSink>> {
    PROG.get_or_init(|| Mutex::new(None))
}

pub fn set_sink(f: Sink) {
    if let Ok(mut g) = sink_slot().lock() {
        *g = Some(f);
    }
}

pub fn set_progress(f: ProgressSink) {
    if let Ok(mut g) = prog_slot().lock() {
        *g = Some(f);
    }
}

pub fn clear() {
    if let Ok(mut g) = sink_slot().lock() {
        *g = None;
    }
    if let Ok(mut g) = prog_slot().lock() {
        *g = None;
    }
}

pub fn emit(msg: &str) {
    println!("{msg}");
    if let Ok(g) = sink_slot().lock() {
        if let Some(f) = g.as_ref() {
            f(msg);
        }
    }
}

/// Gửi một dòng đánh dấu cho GUI: "@@key value". Không in ra console.
pub fn marker(key: &str, value: &str) {
    if let Ok(g) = sink_slot().lock() {
        if let Some(f) = g.as_ref() {
            f(&format!("@@{key} {value}"));
        }
    }
}

pub fn progress(done: usize, total: usize) {
    if let Ok(g) = prog_slot().lock() {
        if let Some(f) = g.as_ref() {
            f(done, total);
        }
    }
}
