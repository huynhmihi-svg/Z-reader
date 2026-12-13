//! Desktop UI: status, one-click backup, progress and log.

use crate::auto;
use crate::log;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

const PAPER: egui::Color32 = egui::Color32::from_rgb(0xf5, 0xf0, 0xe6);
const PANEL: egui::Color32 = egui::Color32::from_rgb(0xfb, 0xf8, 0xf1);
const INK: egui::Color32 = egui::Color32::from_rgb(0x1e, 0x1a, 0x15);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x7a, 0x6e, 0x5e);
const LINE: egui::Color32 = egui::Color32::from_rgb(0xe3, 0xd9, 0xc6);
const RUST: egui::Color32 = egui::Color32::from_rgb(0xa2, 0x4e, 0x2b);
const GREEN: egui::Color32 = egui::Color32::from_rgb(0x3e, 0x61, 0x40);

enum Msg {
    Log(String),
    Progress(usize, usize),
    Done(Result<(), String>),
}

struct App {
    rx: Option<Receiver<Msg>>,
    running: bool,
    log: Vec<String>,
    progress: f32,
    count: String,
    result: Option<(bool, String)>,
    out_dir: PathBuf,
    app_state: String,
    uid: String,
    last_write: String,
    files: String,
    size: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
            fonts
                .font_data
                .insert("ui".to_owned(), egui::FontData::from_owned(bytes).into());
            if let Some(l) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                l.insert(0, "ui".to_owned());
            }
        }
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\consola.ttf") {
            fonts
                .font_data
                .insert("mono".to_owned(), egui::FontData::from_owned(bytes).into());
            if let Some(l) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                l.insert(0, "mono".to_owned());
            }
        }
        cc.egui_ctx.set_fonts(fonts);

        let mut v = egui::Visuals::light();
        v.panel_fill = PAPER;
        v.window_fill = PAPER;
        v.extreme_bg_color = PANEL;
        v.override_text_color = Some(INK);
        v.selection.bg_fill = RUST;
        v.widgets.inactive.bg_fill = PANEL;
        v.widgets.hovered.bg_fill = egui::Color32::from_rgb(0xef, 0xe6, 0xd2);
        v.widgets.active.bg_fill = egui::Color32::from_rgb(0xe8, 0xdd, 0xc6);
        v.widgets.noninteractive.bg_fill = PANEL;
        cc.egui_ctx.set_visuals(v);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        cc.egui_ctx.set_style(style);

        let dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));

        Self {
            rx: None,
            running: false,
            log: Vec::new(),
            progress: 0.0,
            count: String::new(),
            result: None,
            out_dir: dir,
            app_state: "unknown".into(),
            uid: "-".into(),
            last_write: "-".into(),
            files: "-".into(),
            size: "-".into(),
        }
    }

    fn start(&mut self) {
        if self.running {
            return;
        }
        let (tx, rx) = channel::<Msg>();
        self.rx = Some(rx);
        self.running = true;
        self.log.clear();
        self.result = None;
        self.progress = 0.0;
        self.count.clear();

        let tx_done = tx.clone();
        std::thread::spawn(move || {
            let log_tx = tx.clone();
            log::set_sink(Box::new(move |m: &str| {
                let _ = log_tx.send(Msg::Log(m.to_string()));
            }));
            let prog_tx = tx.clone();
            log::set_progress(Box::new(move |d: usize, t: usize| {
                let _ = prog_tx.send(Msg::Progress(d, t));
            }));

            let opts = auto::Opts {
                pass: None,
                src: None,
                out: None,
                keep_decrypted: false,
                no_html: false,
                no_zip: false,
                all: false,
            };
            let res = auto::run(opts);
            log::clear();
            let _ = tx_done.send(Msg::Done(res));
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let mut got = false;
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                got = true;
                match m {
                    Msg::Log(s) => {
                        if let Some(rest) = s.strip_prefix("@@") {
                            if let Some((k, v)) = rest.split_once(' ') {
                                let v = v.trim().to_string();
                                match k {
                                    "app" => self.app_state = v,
                                    "uid" => self.uid = v,
                                    "last" => self.last_write = v,
                                    "files" => self.files = v,
                                    "size" => self.size = v,
                                    _ => {}
                                }
                                continue;
                            }
                        }
                        self.log.push(s);
                        if self.log.len() > 500 {
                            self.log.remove(0);
                        }
                    }
                    Msg::Progress(d, t) => {
                        self.progress = if t == 0 { 0.0 } else { d as f32 / t as f32 };
                        self.count = format!("{d} / {t} files");
                    }
                    Msg::Done(res) => {
                        self.running = false;
                        self.progress = 1.0;
                        self.result = Some(match res {
                            Ok(()) => (true, "Backup complete. The zip is next to the exe.".to_string()),
                            Err(e) => (false, e),
                        });
                    }
                }
            }
        }
        if got || self.running {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    fn status_dot(&self) -> egui::Color32 {
        match self.app_state.as_str() {
            "running" => GREEN,
            "stopped" => RUST,
            _ => MUTED,
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);

        egui::TopBottomPanel::top("head")
            .frame(
                egui::Frame::none()
                    .fill(PAPER)
                    .inner_margin(egui::Margin::symmetric(28.0, 18.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(rect, egui::Rounding::same(11.0), INK);
                    p.rect_stroke(
                        rect.shrink(4.0),
                        egui::Rounding::same(9.0),
                        egui::Stroke::new(1.4, RUST),
                    );
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Z",
                        egui::FontId::proportional(25.0),
                        PAPER,
                    );
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        ui.add_space(1.0);
                        ui.label(
                            egui::RichText::new("Z-READER")
                                .size(20.0)
                                .strong()
                                .color(INK),
                        );
                        ui.label(
                            egui::RichText::new("Local chat backup")
                                .size(12.0)
                                .color(MUTED),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .size(11.5)
                                .color(MUTED),
                        );
                        ui.add_space(10.0);
                        let (r, _) = ui.allocate_exact_size(egui::vec2(52.0, 20.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, egui::Rounding::same(4.0), LINE);
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            "ADMIN",
                            egui::FontId::proportional(9.5),
                            MUTED,
                        );
                    });
                });
            });

        egui::TopBottomPanel::bottom("foot")
            .frame(
                egui::Frame::none()
                    .fill(PAPER)
                    .inner_margin(egui::Margin::symmetric(28.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Everything stays on this machine. The tool never uploads data.")
                        .size(10.5)
                        .color(MUTED),
                );
            });

        egui::SidePanel::left("side")
            .exact_width(340.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(PAPER)
                    .inner_margin(egui::Margin::symmetric(28.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                section(ui, "STATUS");
                ui.add_space(4.0);
                status_row(ui, "App", &self.app_state, Some(self.status_dot()));
                status_row(ui, "Account", &self.uid, None);
                status_row(ui, "Last write", &self.last_write, None);
                status_row(ui, "Data", &format!("{} files · {}", self.files, self.size), None);

                ui.add_space(18.0);
                section(ui, "OUTPUT");
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(self.out_dir.display().to_string())
                        .size(11.0)
                        .monospace()
                        .color(MUTED),
                );
                ui.add_space(8.0);
                let b = egui::Button::new(egui::RichText::new("Open folder").size(12.5))
                    .fill(PANEL)
                    .rounding(egui::Rounding::same(5.0))
                    .min_size(egui::vec2(130.0, 30.0));
                if ui.add(b).clicked() {
                    let _ = std::process::Command::new("explorer").arg(&self.out_dir).spawn();
                }
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(PAPER)
                    .inner_margin(egui::Margin::symmetric(6.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new("Back up this account")
                        .size(26.0)
                        .strong()
                        .color(INK),
                );
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(
                        "Decrypts the signed-in account, builds a SQLite database and an HTML archive, then packs everything into one zip.",
                    )
                    .size(12.5)
                    .color(MUTED),
                );

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let label = if self.running { "Running…" } else { "Start backup" };
                    let btn = egui::Button::new(
                        egui::RichText::new(label).size(14.5).color(PANEL),
                    )
                    .fill(if self.running { MUTED } else { RUST })
                    .rounding(egui::Rounding::same(6.0))
                    .min_size(egui::vec2(180.0, 42.0));
                    if ui.add_enabled(!self.running, btn).clicked() {
                        self.start();
                    }
                    if !self.count.is_empty() {
                        ui.add_space(10.0);
                        ui.label(egui::RichText::new(&self.count).size(11.5).color(MUTED));
                    }
                });

                ui.add_space(14.0);
                ui.add(
                    egui::ProgressBar::new(self.progress)
                        .desired_height(6.0)
                        .fill(RUST)
                        .rounding(egui::Rounding::same(3.0)),
                );

                if let Some((ok, text)) = &self.result {
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new(text)
                            .size(12.5)
                            .color(if *ok { GREEN } else { RUST })
                            .strong(),
                    );
                }

                ui.add_space(18.0);
                egui::Frame::none()
                    .fill(PANEL)
                    .rounding(egui::Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 12.0))
                    .show(ui, |ui| {
                        ui.set_min_height(240.0);
                        egui::ScrollArea::vertical()
                            .stick_to_bottom(true)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if self.log.is_empty() {
                                    ui.label(
                                        egui::RichText::new("Log will appear here.")
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                }
                                for line in &self.log {
                                    let color = if line.starts_with('✔') {
                                        GREEN
                                    } else if line.starts_with('✗') {
                                        RUST
                                    } else {
                                        INK
                                    };
                                    ui.label(
                                        egui::RichText::new(line)
                                            .size(11.0)
                                            .monospace()
                                            .color(color),
                                    );
                                }
                            });
                    });
            });
    }
}

fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(9.5)
            .color(MUTED)
            .strong(),
    );
}

fn status_row(ui: &mut egui::Ui, key: &str, value: &str, dot: Option<egui::Color32>) {
    ui.horizontal(|ui| {
        if let Some(c) = dot {
            let (r, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, c);
            ui.add_space(4.0);
        }
        ui.label(egui::RichText::new(key).size(11.0).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value)
                    .size(11.5)
                    .monospace()
                    .color(INK),
            );
        });
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(2.0);
}

pub fn run() -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 700.0])
            .with_min_inner_size([860.0, 600.0])
            .with_title("Z-reader")
            .with_icon(load_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Z-reader",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
    .map_err(|e| e.to_string())
}

fn load_icon() -> egui::IconData {
    let bytes = include_bytes!("../assets/z.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            egui::IconData {
                rgba: rgba.into_raw(),
                width: w,
                height: h,
            }
        }
        Err(_) => egui::IconData::default(),
    }
}
