//! The window: open a disc, tick cars, export.
use crate::export::{Library, Options};
use crate::paint::Paints;
use anyhow::{anyhow, Result};
use eframe::egui::{self, Color32, RichText};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

enum Msg {
    Opened(Arc<Library>),
    Line(String, bool),
    Progress(usize, usize),
    Done,
}

struct App {
    sources: Vec<PathBuf>,
    out: PathBuf,
    lib: Option<Arc<Library>>,
    search: String,
    picked: BTreeSet<String>,
    opt: Options,
    custom: [u8; 3],
    log: Vec<(String, bool)>,
    work: Option<Receiver<Msg>>,
    stop: Arc<AtomicBool>,
    progress: Option<(usize, usize)>,
}

pub fn run() -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([980.0, 680.0]).with_min_inner_size([680.0, 460.0]).with_app_id("forza-car-export"),
        ..Default::default()
    };
    eframe::run_native("Forza Car Export", options, Box::new(|cc| Ok(Box::new(App::new(cc))))).map_err(|e| anyhow!("{e}"))
}

impl App {
    fn new(cc: &eframe::CreationContext) -> App {
        let get = |k: &str| cc.storage.and_then(|s| s.get_string(k));
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
        let sources: Vec<PathBuf> = get("sources").unwrap_or_default().lines().map(PathBuf::from).filter(|p| p.exists()).collect();
        let mut app = App {
            out: get("out").map(PathBuf::from).unwrap_or_else(|| home.join("Forza Car Export")),
            sources,
            lib: None,
            search: String::new(),
            picked: BTreeSet::new(),
            opt: Options::default(),
            custom: [30, 66, 181],
            log: vec![],
            work: None,
            stop: Arc::default(),
            progress: None,
        };
        if !app.sources.is_empty() {
            app.load(&cc.egui_ctx);
        }
        app
    }

    fn load(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let (sources, ctx) = (self.sources.clone(), ctx.clone());
        self.work = Some(rx);
        self.lib = None;
        std::thread::spawn(move || {
            match Library::open(&sources) {
                Ok(l) => {
                    for n in &l.notes {
                        let _ = tx.send(Msg::Line(n.clone(), true));
                    }
                    let _ = tx.send(Msg::Opened(Arc::new(l)));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Line(format!("{e:#}"), true));
                }
            }
            let _ = tx.send(Msg::Done);
            ctx.request_repaint();
        });
    }

    fn add(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let before = self.sources.len();
        for p in paths {
            if !self.sources.contains(&p) {
                self.sources.push(p);
            }
        }
        if self.sources.len() > before {
            self.load(ctx);
        }
    }

    fn export(&mut self, ctx: &egui::Context) {
        let Some(lib) = self.lib.clone() else { return };
        let (tx, rx) = channel();
        let (names, out, opt, ctx) = (self.picked.clone(), self.out.clone(), self.opt.clone(), ctx.clone());
        self.stop = Arc::default();
        let stop = self.stop.clone();
        self.work = Some(rx);
        self.progress = Some((0, names.len()));
        std::thread::spawn(move || {
            let total = names.len();
            for (i, n) in names.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    let _ = tx.send(Msg::Line(format!("stopped after {i} of {total}"), true));
                    break;
                }
                let Some(car) = lib.find(n) else { continue };
                // a damaged file must not take the window down with it
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| lib.export(car, &out, &opt)));
                let _ = match res {
                    Ok(Ok(r)) => {
                        for w in &r.warnings {
                            let _ = tx.send(Msg::Line(format!("{n}: {w}"), true));
                        }
                        let kits = if r.kits.is_empty() { String::new() } else { format!(" · kits: {}", r.kits.join(" ")) };
                        let colours = if r.paints.is_empty() { String::new() } else { format!(" · colours: {}", r.paints.join(", ")) };
                        tx.send(Msg::Line(format!("{n}.glb · {} triangles · {:.2} m long · wheelbase {:.3} m{kits}{colours}", r.triangles, r.size[2], r.wheelbase), false))
                    }
                    Ok(Err(e)) => tx.send(Msg::Line(format!("{n}: {e:#}"), true)),
                    Err(_) => tx.send(Msg::Line(format!("{n}: the file could not be read"), true)),
                };
                let _ = tx.send(Msg::Progress(i + 1, total));
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::Done);
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        let mut done = false;
        if let Some(rx) = &self.work {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Opened(l) => {
                        self.picked.retain(|p| l.find(p).is_some());
                        self.lib = Some(l);
                    }
                    Msg::Line(t, bad) => self.log.push((t, bad)),
                    Msg::Progress(a, b) => self.progress = Some((a, b)),
                    Msg::Done => done = true,
                }
            }
        }
        if done {
            self.work = None;
            self.progress = None;
        }
    }
}

impl eframe::App for App {
    fn save(&mut self, s: &mut dyn eframe::Storage) {
        s.set_string("sources", self.sources.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
        s.set_string("out", self.out.display().to_string());
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive();
        let busy = self.work.is_some();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !busy && !dropped.is_empty() {
            self.add(ctx, dropped);
        }

        egui::TopBottomPanel::top("sources").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if ui.button("Open disc image or file…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Forza disc image, DLC package or car zip").pick_files() {
                            self.add(ctx, p);
                        }
                    }
                    if ui.button("Open game folder…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_folder() {
                            self.add(ctx, vec![p]);
                        }
                    }
                    if !self.sources.is_empty() && ui.button("Close all").clicked() {
                        self.sources.clear();
                        self.picked.clear();
                        self.lib = None;
                    }
                });
                if busy && self.progress.is_none() {
                    ui.spinner();
                    ui.label("Reading…");
                }
            });
            for p in &self.sources {
                ui.label(RichText::new(p.display().to_string()).small().weak());
            }
            ui.add_space(4.0);
        });

        egui::TopBottomPanel::bottom("log").resizable(true).default_height(130.0).show(ctx, |ui| {
            ui.add_space(4.0);
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
                for (t, bad) in &self.log {
                    let t = RichText::new(t).small();
                    ui.label(if *bad { t.color(Color32::from_rgb(220, 130, 40)) } else { t });
                }
            });
        });

        egui::SidePanel::right("options").resizable(false).exact_width(270.0).show(ctx, |ui| {
            ui.add_space(8.0);
            ui.strong("Options");
            egui::ComboBox::from_label("Detail").selected_text(lod_name(self.opt.lod)).show_ui(ui, |ui| {
                for l in 0..=5 {
                    ui.selectable_value(&mut self.opt.lod, l, lod_name(l));
                }
            });
            let name = |v: &str| if v.len() == 1 { format!("Kit {}", v.to_uppercase()) } else if v == "race" { "Race".into() } else { "Stock".to_string() };
            egui::ComboBox::from_label("Body kit").selected_text(name(&self.opt.variant)).show_ui(ui, |ui| {
                for v in ["stock", "race", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"] {
                    ui.selectable_value(&mut self.opt.variant, v.to_string(), name(v));
                }
            });
            let hex = |c: [u8; 3]| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
            let mut paint = self.opt.paint;
            let text = match paint {
                Paints::All => "All factory colours",
                Paints::White => "White (for mods)",
                Paints::Factory(_) => "First factory colour",
                Paints::Custom(_) => "My own colour",
            };
            ui.horizontal(|ui| {
                egui::ComboBox::from_label("Paint").selected_text(text).show_ui(ui, |ui| {
                    ui.selectable_value(&mut paint, Paints::All, "All factory colours").on_hover_text("White plus one file per colour");
                    ui.selectable_value(&mut paint, Paints::White, "White (for mods)");
                    ui.selectable_value(&mut paint, Paints::Factory(1), "First factory colour");
                    ui.selectable_value(&mut paint, Paints::Custom(hex(self.custom)), "My own colour");
                });
                if let Paints::Custom(_) = paint {
                    ui.color_edit_button_srgb(&mut self.custom);
                    paint = Paints::Custom(hex(self.custom));
                }
            });
            self.opt.paint = paint;
            ui.checkbox(&mut self.opt.wheels, "Wheels and tyres in place");
            ui.add_enabled(self.opt.wheels, egui::Checkbox::new(&mut self.opt.brakes, "Brake discs and calipers"));
            ui.checkbox(&mut self.opt.interior, "Interior");
            ui.checkbox(&mut self.opt.raised, "Pop-up headlamps raised");
            let mut roles = !self.opt.raw_names;
            ui.checkbox(&mut roles, "Material names for GT3R / GT4R");
            self.opt.raw_names = !roles;
            ui.add_space(10.0);
            ui.strong("Save to");
            ui.label(RichText::new(self.out.display().to_string()).small());
            if ui.button("Change folder…").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.out = p;
                }
            }
            ui.add_space(14.0);
            if let Some((a, b)) = self.progress {
                ui.add(egui::ProgressBar::new(a as f32 / b.max(1) as f32).text(format!("{a} / {b}")));
                if ui.button("Stop").clicked() {
                    self.stop.store(true, Ordering::Relaxed);
                }
            } else {
                let n = self.picked.len();
                let text = match n { 0 => "Tick cars to export".to_string(), 1 => "Export 1 car".to_string(), _ => format!("Export {n} cars") };
                if ui.add_enabled(n > 0 && !busy, egui::Button::new(RichText::new(text).strong()).min_size([240.0, 34.0].into())).clicked() {
                    self.export(ctx);
                }
            }
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(lib) = self.lib.clone() else {
                ui.centered_and_justified(|ui| {
                    ui.label(if busy { "Reading the disc…" } else { "Open a Forza disc image (.iso) or an extracted game folder, or drop one here." });
                });
                return;
            };
            let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
            let shown: Vec<_> = lib.cars.iter().filter(|c| {
                let t = format!("{} {} {} {}", c.id, c.make(), c.game, lib.data(c).map_or(0, |d| d.year)).to_lowercase();
                words.iter().all(|w| t.contains(w))
            }).collect();
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search: maker, model, year or game (FM4)").desired_width(220.0));
                if ui.button("Tick shown").clicked() {
                    self.picked.extend(shown.iter().map(|c| c.id.clone()));
                }
                if ui.button("Untick all").clicked() {
                    self.picked.clear();
                }
                ui.weak(format!("{} of {} cars", shown.len(), lib.cars.len()));
            });
            ui.separator();
            let row = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row, shown.len(), |ui, range| {
                for c in &shown[range] {
                    let mut on = self.picked.contains(&c.id);
                    let year = lib.data(c).map_or(String::new(), |d| d.year.to_string());
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut on, &c.id).changed() {
                            if on {
                                self.picked.insert(c.id.clone());
                            } else {
                                self.picked.remove(&c.id);
                            }
                        }
                        ui.weak(format!("{} {year} · {}", c.make(), c.game));
                    });
                }
            });
        });
    }
}

fn lod_name(l: u32) -> String {
    match l {
        0 => "Highest (closest)".into(),
        1 => "High (LOD 1)".into(),
        l => format!("LOD {l}"),
    }
}
