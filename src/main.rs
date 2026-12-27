#![windows_subsystem = "windows"]
mod theme;
use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Rect, RichText, UiBuilder};
use netfuse::{download, links, links::Link, proxy, speedtest, sysproxy};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{mpsc, Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use netfuse::store::{self, Status, Store};
use theme::{alert, ink, soft, Glyph};

/// Below this width the link box gets a line to itself.
const ONE_ROW: f32 = 560.0;
/// Below this window width the list moves under the main view.
const SIDE_BY_SIDE: f32 = 960.0;
const BROWSING: &str = "Use both connections for browsing";

/// Why a running download was told to stop.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Pause,
    Cancel,
}

struct Job {
    id: u64,
    progress: Arc<download::Progress>,
    thread: JoinHandle<std::io::Result<PathBuf>>,
    started: Instant,
    /// Bytes already present when this run began.
    had: Option<u64>,
    stop: Option<Stop>,
    /// Each link's byte count at the start, to tell their shares apart.
    before: Vec<(Arc<Link>, u64)>,
}

enum Action {
    Pause,
    Cancel,
    Resume,
    Restart,
    NewLink,
    Show,
    Remove,
}

struct App {
    links: proxy::Links,
    /// Last byte count and current speed in bytes/s, matched to `links`.
    speeds: Vec<(u64, f64)>,
    /// Fastest single link so far in bytes/s; a tube is full at this speed.
    fastest: f64,
    motion: bool,
    sampled: Instant,
    scanned: Instant,
    stored: Instant,
    url: String,
    store: Store,
    downloads: PathBuf,
    job: Option<Job>,
    message: Option<(bool, String)>, // (is an error, text)
    boost: Option<proxy::Proxy>,
    picking: Option<mpsc::Receiver<Option<PathBuf>>>,
    testing: Option<JoinHandle<std::io::Result<speedtest::Outcome>>>,
    /// Speed in bytes/s and data used.
    tested: Option<(f64, u64)>,
    window: Option<isize>,
}

impl App {
    fn new(file: PathBuf) -> Self {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let mut app = Self {
            links: Arc::new(RwLock::new(vec![])),
            speeds: vec![],
            fastest: 1_000_000.0,
            motion: theme::motion_allowed(),
            sampled: Instant::now(),
            scanned: Instant::now(),
            stored: Instant::now(),
            url: String::new(),
            store: Store::load(file),
            downloads: home.join("Downloads"),
            job: None,
            message: None,
            boost: None,
            picking: None,
            testing: None,
            tested: None,
            window: None,
        };
        app.scan();
        app
    }

    fn folder(&self) -> &Path {
        self.store.dir.as_deref().unwrap_or(&self.downloads)
    }

    /// Picks up plugged and unplugged connections, keeping known ones.
    fn scan(&mut self) {
        self.scanned = Instant::now();
        let Ok(found) = links::detect() else { return };
        let mut links = self.links.write().unwrap();
        let same = |a: &Link, b: &Link| a.if_index == b.if_index && a.ip == b.ip;
        if found.len() == links.len() && found.iter().zip(links.iter()).all(|(a, b)| same(a, b)) {
            return;
        }
        let merged: Vec<_> = found
            .into_iter()
            .map(|f| links.iter().find(|l| same(l, &f)).cloned().unwrap_or(f))
            .collect();
        self.speeds = merged.iter().map(|l| (l.bytes.load(Relaxed), 0.0)).collect();
        *links = merged;
    }

    fn persist(&mut self) {
        self.stored = Instant::now();
        if let Err(e) = self.store.save() {
            self.message = Some((true, format!("Could not save the download list: {e}")));
        }
    }

    fn tick(&mut self) {
        if self.scanned.elapsed() > Duration::from_secs(2) {
            self.scan();
        }
        let dt = self.sampled.elapsed().as_secs_f64();
        if dt >= 0.5 {
            self.sampled = Instant::now();
            for (link, (last, speed)) in self.links.read().unwrap().iter().zip(&mut self.speeds) {
                let now = link.bytes.load(Relaxed);
                *speed = *speed * 0.4 + (now - *last) as f64 / dt * 0.6;
                if *speed < 6_000.0 {
                    *speed = 0.0; // otherwise the fade never ends and keeps redrawing
                }
                *last = now;
                self.fastest = self.fastest.max(*speed);
            }
        }
        if let Some(j) = &self.job {
            if let Some(e) = self.store.get(j.id) {
                let name = j.progress.name.lock().unwrap();
                if !name.is_empty() {
                    e.name = name.clone();
                }
                e.total = j.progress.total.load(Relaxed).max(e.total);
                e.done = j.progress.done.load(Relaxed).max(if j.had.is_none() { e.done } else { 0 });
                if let Some(s) = j.progress.saved.lock().unwrap().as_ref() {
                    e.saved = Some(s.clone());
                }
            }
            if self.stored.elapsed() > Duration::from_secs(3) {
                self.persist();
            }
        }
        if let Some(j) = self.job.as_mut().filter(|j| j.had.is_none()) {
            if j.progress.total.load(Relaxed) > 0 {
                j.had = Some(j.progress.done.load(Relaxed));
            }
        }
        if self.job.as_ref().is_some_and(|j| j.thread.is_finished()) {
            self.finish();
        }
        if let Some(rx) = &self.picking {
            match rx.try_recv() {
                Ok(Some(dir)) => {
                    self.store.dir = Some(dir);
                    self.picking = None;
                    self.persist();
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.picking = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.testing.as_ref().is_some_and(|t| t.is_finished()) {
            self.tested = match self.testing.take().unwrap().join() {
                Ok(Ok(r)) => {
                    let sum: f64 = r.links.iter().map(|l| l.1).sum();
                    Some((sum * 1.25e5, r.used))
                }
                Ok(Err(e)) => {
                    self.message = Some((true, format!("Speed test failed: {e}")));
                    None
                }
                Err(_) => None,
            };
        }
    }

    /// Files away a download that has ended, then starts the next one waiting.
    fn finish(&mut self) {
        let Some(job) = self.job.take() else { return };
        let result = job.thread.join();
        let saved = job.progress.saved.lock().unwrap().take();
        let mut next = true;
        if let Some(e) = self.store.get(job.id) {
            if saved.is_some() {
                e.saved = saved;
            }
            match (result, job.stop) {
                (Ok(Ok(path)), _) => {
                    let took = duration(job.started.elapsed().as_secs_f64());
                    self.message = Some((false, format!("Downloaded {} in {took}", e.name)));
                    e.done = e.total.max(e.done);
                    e.total = e.done;
                    e.path = Some(path);
                    e.saved = None;
                    e.url.clear();
                    e.set(Status::Done);
                }
                (_, Some(Stop::Pause)) => {
                    e.done = e.saved.as_ref().map_or(0, |s| s.done());
                    e.set(Status::Paused);
                    next = false; // pausing should free the connection
                }
                (_, Some(Stop::Cancel)) => drop_partial(e),
                (Ok(Err(error)), None) => {
                    e.done = e.saved.as_ref().map_or(0, |s| s.done());
                    self.message = Some((true, format!("{} stopped: {error}", e.name)));
                    e.set(Status::Failed(error.to_string()));
                }
                (Err(_), None) => e.set(Status::Failed("unexpected error".into())),
            }
        }
        self.persist();
        if next {
            self.pump();
        }
    }

    /// Starts the oldest waiting download if nothing is running.
    fn pump(&mut self) {
        if self.job.is_some() {
            return;
        }
        let Some(e) = self.store.entries.iter_mut().find(|e| e.status == Status::Waiting) else { return };
        e.set(Status::Active);
        let (id, url, dir, saved) = (e.id, e.url.clone(), e.dir.clone(), e.saved.clone());
        let links = self.links.read().unwrap().clone();
        let progress = Arc::new(download::Progress::default());
        self.message = None;
        self.job = Some(Job {
            id,
            before: links.iter().map(|l| (l.clone(), l.bytes.load(Relaxed))).collect(),
            progress: progress.clone(),
            thread: std::thread::spawn(move || download::download(&url, &dir, &links, 8, progress, saved)),
            started: Instant::now(),
            had: None,
            stop: None,
        });
        self.persist();
    }

    /// Adds the link in the box to the list.
    fn submit(&mut self) {
        let url = clean(&self.url);
        if url.is_empty() {
            return;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.message = Some((true, "That isn't a link. It should start with http:// or https://".into()));
            return;
        }
        let dir = self.folder().to_path_buf();
        self.store.add(url, &dir);
        self.url.clear();
        self.message = None;
        self.persist();
        self.pump();
    }

    fn act(&mut self, id: u64, action: Action) {
        if let Some(j) = self.job.as_mut().filter(|j| j.id == id) {
            let stop = match action {
                Action::Pause => Stop::Pause,
                Action::Cancel => Stop::Cancel,
                _ => return,
            };
            j.stop = Some(stop);
            j.progress.cancel.store(true, Relaxed);
            return;
        }
        let Some(e) = self.store.get(id) else { return };
        match action {
            Action::Pause => e.set(Status::Paused),
            Action::Resume => e.set(Status::Waiting),
            Action::Cancel => drop_partial(e),
            Action::Restart => {
                drop_partial(e);
                e.set(Status::Waiting);
            }
            Action::NewLink => {
                let copied = clean(&clipboard().unwrap_or_default());
                if !copied.starts_with("http") {
                    self.message = Some((true, "Copy the new link first, then press New link.".into()));
                    return;
                }
                e.url = copied;
                e.set(Status::Waiting);
            }
            Action::Show => {
                if let Some(path) = &e.path {
                    use std::os::windows::process::CommandExt;
                    // Explorer wants the quotes around the path only.
                    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
                }
                return;
            }
            // Only the list entry goes; a downloaded file is never deleted.
            Action::Remove => self.store.entries.retain(|e| e.id != id),
        }
        self.persist();
        self.pump();
    }

    fn total_speed(&self) -> f32 {
        let links = self.links.read().unwrap();
        links.iter().zip(&self.speeds).filter(|(l, _)| l.is_enabled()).map(|(_, s)| s.1).sum::<f64>() as f32
    }

    fn set_boost(&mut self, on: bool) {
        let result = if on {
            // Prefer a fixed port, but any free one will do.
            proxy::Proxy::start(8088, self.links.clone())
                .or_else(|_| proxy::Proxy::start(0, self.links.clone()))
                .and_then(|p| sysproxy::enable(p.port).map(|_| self.boost = Some(p)))
        } else {
            sysproxy::restore().map(|_| self.boost = None)
        };
        self.message = result.err().map(|e| (true, format!("Could not change browsing: {e}")));
    }

    fn pick_folder(&mut self) {
        let (tx, rx) = mpsc::channel();
        let start = self.folder().to_path_buf();
        // Its own thread keeps this window alive while the dialog is open.
        std::thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().set_title("Save downloads to").set_directory(start).pick_folder());
        });
        self.picking = Some(rx);
    }

    fn speed(&self, bytes: f64) -> String {
        let (n, unit) = store::speed(bytes, self.store.mbps);
        format!("{n} {unit}")
    }

    fn pick_unit(&mut self, ui: &mut egui::Ui) {
        if theme::choice(ui, ["MB/s", "Mbps"], &mut self.store.mbps) {
            self.persist();
        }
    }

    fn start_test(&mut self) {
        let links: Vec<_> = self.links.read().unwrap().iter().filter(|l| l.is_enabled()).cloned().collect();
        self.tested = None;
        self.message = None;
        self.testing = Some(std::thread::spawn(move || speedtest::run(&links)));
    }

    /// `height` is what the window offers; the streams stretch to use it.
    fn draw(&mut self, ui: &mut egui::Ui, height: f32) {
        let links = self.links.read().unwrap().clone();
        let colors = colors(&links);
        let time = ui.input(|i| i.time) as f32;
        let width = ui.available_width();
        let tank_height = if width < ONE_ROW { 210.0 } else { 158.0 };
        let hero_height = (height - tank_height - 58.0).clamp(270.0, 620.0);
        let (hero, _) = ui.allocate_exact_size(vec2(width, hero_height), egui::Sense::hover());
        let (tank, _) = ui.allocate_exact_size(vec2(width, tank_height), egui::Sense::hover());
        self.draw_streams(ui, hero, &links, &colors, time);
        self.draw_tank(ui, tank, &links, &colors, time);
        ui.add_space(20.0);
        self.draw_settings(ui);
    }

    fn draw_streams(&mut self, ui: &mut egui::Ui, hero: Rect, links: &[Arc<Link>], colors: &[Color32], time: f32) {
        // Always at least two places, so a missing connection shows as a gap to fill.
        let places = links.len().max(2);
        let x_of = |i: usize| hero.left() + hero.width() * (0.17 + 0.66 * i as f32 / (places - 1) as f32);
        let lane = |i: usize| hero.center().x + (i as f32 - (places - 1) as f32 / 2.0) * theme::TUBE;
        // Type grows with the room it has, limited by the tighter direction.
        let scale = (hero.width() / 800.0).min(hero.height() / 318.0).clamp(0.62, 1.45);
        let title = (21.0 * scale).max(16.0);
        let normal = (16.0 * scale).clamp(13.5, 19.0);
        let mouth = hero.top() + title * 1.25 + normal * 1.3 + 38.0;

        for i in 0..places {
            let color = colors.get(i).copied().unwrap_or(soft());
            let on = links.get(i).is_some_and(|l| l.is_enabled());
            if on {
                theme::glow(ui.painter(), pos2(x_of(i), mouth + 50.0), 230.0 * scale, color.gamma_multiply(0.20));
            }
            let speed = if on { self.speeds[i].1 } else { 0.0 };
            let want = (speed / self.fastest).sqrt() as f32;
            let fill = ui.ctx().animate_value_with_time(egui::Id::unique(("fill", i)), want, 0.5);
            let phase = if self.motion { time * 7.0 } else { 0.0 };
            let path = theme::tube_path(pos2(x_of(i), mouth), pos2(lane(i), hero.bottom() - 22.0), 24.0);
            theme::tube(ui.painter(), &path, color, fill, phase, !on);
        }

        for i in 0..places {
            let area = Rect::from_min_size(pos2(x_of(i) - hero.width() * 0.16, hero.top()), vec2(hero.width() * 0.32, 130.0));
            let ui = &mut ui.new_child(UiBuilder::new().id_salt(("place", i)).max_rect(area).layout(Layout::top_down(Align::Center)));
            let Some(link) = links.get(i) else {
                ui.label(RichText::new("Add a connection").size(title));
                // Offer whichever kind is missing; with nothing at all, one of each.
                let (hint, more) = if links.iter().any(|l| phone(l).is_some()) || (links.is_empty() && i > 0) {
                    ("Join your home Wi-Fi", "Use the Wi-Fi icon in the Windows taskbar.")
                } else {
                    ("Plug in a phone by USB and share its internet", "iPhone: turn on Personal Hotspot. It needs iTunes or Apple Devices on this PC.\nAndroid: turn on USB tethering in the hotspot settings.")
                };
                ui.label(RichText::new(hint).size(normal).color(soft())).on_hover_text(more);
                continue;
            };
            let name = phone(link).unwrap_or(&link.name);
            let mut on = link.is_enabled();
            ui.add(egui::Label::new(RichText::new(name).size(title)).truncate()).on_hover_text(&link.description);
            let status = if on { self.speed(self.speeds[i].1) } else { "Off".into() };
            ui.label(RichText::new(status).size(normal).color(soft()));
            ui.add_space(6.0);
            if theme::valve(ui, &mut on, colors[i], name).changed() {
                link.enabled.store(on, Relaxed);
            }
        }

        // The total sits between the arms, or beside the outlet when they fill the row.
        let total = ui.ctx().animate_value_with_time(egui::Id::unique("total"), self.total_speed(), 0.35);
        let (total, unit) = store::speed(total as f64, self.store.mbps);
        let center = if places == 2 { hero.center_top() + vec2(0.0, 40.0 * scale) } else { pos2(hero.center().x + 190.0, hero.bottom() - 150.0) };
        ui.painter().text(center, egui::Align2::CENTER_CENTER, total, egui::FontId::proportional(64.0 * scale), ink());
        let active = links.iter().filter(|l| l.is_enabled()).count();
        let unit = if active > 1 { format!("{unit} together") } else { unit.into() };
        ui.painter().text(center + vec2(0.0, 44.0 * scale), egui::Align2::CENTER_CENTER, unit, egui::FontId::proportional(normal), soft());

        let area = Rect::from_center_size(center + vec2(0.0, 44.0 * scale + 58.0), vec2(150.0, 80.0));
        let ui = &mut ui.new_child(UiBuilder::new().id_salt("test").max_rect(area).layout(Layout::top_down(Align::Center)));
        // A test during a download would only measure what is left over.
        let ready = self.testing.is_none() && self.job.is_none() && active > 0;
        let label = if self.testing.is_some() { "Testing" } else { "Test speed" };
        let hint = "Takes 6 seconds and uses some mobile data, up to 80 MB per connection";
        if ui.add_enabled_ui(ready, |ui| theme::small(ui, label)).inner.on_hover_text(hint).clicked() {
            self.start_test();
        }
        let tested = self.tested.map(|(speed, used)| [format!("Tested at {}", self.speed(speed)), format!("Used {}", size(used as f64))]);
        for line in tested.iter().flatten() {
            ui.label(RichText::new(line).size(13.5).color(soft()));
        }
    }

    fn draw_tank(&mut self, ui: &mut egui::Ui, rect: Rect, links: &[Arc<Link>], colors: &[Color32], time: f32) {
        let (mut level, mut parts) = (0.0, vec![]);
        if let Some(j) = &self.job {
            let total = j.progress.total.load(Relaxed) as f32;
            level = if total > 0.0 { j.progress.done.load(Relaxed) as f32 / total } else { 0.0 };
            let got: Vec<(Color32, f32)> = j.before.iter().map(|(l, before)| {
                let color = links.iter().position(|x| Arc::ptr_eq(x, l)).map_or(soft(), |i| colors[i]);
                (color, (l.bytes.load(Relaxed) - before) as f32)
            }).filter(|(_, n)| *n > 0.0).collect();
            let sum: f32 = got.iter().map(|g| g.1).sum();
            parts = got.into_iter().map(|(c, n)| (c, n / sum)).collect();
            if parts.is_empty() {
                parts.push((theme::done_color(), 1.0));
            }
        }
        let moving = self.job.is_some() && self.motion;
        theme::tank(ui.painter(), rect, level, &parts, moving.then_some(time * 2.5));

        let inside = rect.shrink2(vec2(24.0, 24.0));
        let ui = &mut ui.new_child(UiBuilder::new().id_salt("tank").max_rect(inside).layout(Layout::top_down(Align::Min)));
        let mut go = false;
        let narrow = rect.width() < ONE_ROW;
        let row = if narrow { Layout::top_down(Align::Min) } else { Layout::left_to_right(Align::Center) };
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 44.0), row, |ui| {
            let edit = egui::TextEdit::singleline(&mut self.url)
                .hint_text(RichText::new("Paste a direct link to a file").color(soft()))
                .font(egui::FontId::proportional(16.0))
                .background_color(theme::field())
                .margin(egui::Margin::symmetric(14, 12));
            let r = ui.add(edit.desired_width(ui.available_width() - if narrow { 0.0 } else { 216.0 }));
            go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if narrow {
                ui.add_space(4.0);
            }
            let mut paste = false;
            let ready = !self.url.trim().is_empty();
            let mut buttons = |ui: &mut egui::Ui| {
                paste = theme::button(ui, "Paste", 76.0, false).clicked();
                go |= ui.add_enabled_ui(ready, |ui| theme::button(ui, "Download", 120.0, true)).inner.clicked();
            };
            if narrow {
                ui.horizontal(buttons);
            } else {
                buttons(ui);
            }
            r.context_menu(|ui| {
                if ui.button("Paste").clicked() {
                    paste = true;
                    ui.close();
                }
            });
            if paste {
                match clipboard() {
                    Some(text) => {
                        self.url = clean(&text);
                        self.message = None;
                    }
                    None => self.message = Some((true, "Nothing to paste. Copy a link first.".into())),
                }
            }
        });
        if go {
            self.submit();
        }
        ui.add_space(14.0);
        self.draw_status(ui, links);
    }

    fn draw_status(&mut self, ui: &mut egui::Ui, links: &[Arc<Link>]) {
        let mut action = None;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 44.0), Layout::right_to_left(Align::Center), |ui| {
            let text = if let Some(j) = &self.job {
                if j.stop.is_none() {
                    if theme::small(ui, "Cancel").clicked() {
                        action = Some((j.id, Action::Cancel));
                    }
                    if theme::small(ui, "Pause").clicked() {
                        action = Some((j.id, Action::Pause));
                    }
                }
                RichText::new(status_line(j, links)).size(18.0)
            } else if let Some((bad, text)) = &self.message {
                let last = self.store.entries.iter().filter(|e| e.status == Status::Done).max_by_key(|e| (e.when, e.id)).map(|e| e.id);
                if let (false, Some(id)) = (bad, last) {
                    if theme::small(ui, "Show file").clicked() {
                        action = Some((id, Action::Show));
                    }
                }
                RichText::new(text).size(16.0).color(if *bad { alert() } else { ink() })
            } else {
                if ui.add_enabled_ui(self.picking.is_none(), |ui| theme::small(ui, "Change folder")).inner.clicked() {
                    self.pick_folder();
                }
                RichText::new(format!("Saves to {}", self.folder().display())).color(soft())
            };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let hover = text.text().to_string();
                ui.add(egui::Label::new(text).truncate()).on_hover_text(hover);
            });
        });
        if let Some((id, action)) = action {
            self.act(id, action);
        }
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < ONE_ROW;
        ui.horizontal(|ui| {
            let mut on = self.boost.is_some();
            let hint = "Shares websites and apps between them. Uses the Windows proxy setting until you switch it off or close NetFuse.";
            if theme::valve(ui, &mut on, theme::done_color(), BROWSING).on_hover_text(hint).changed() {
                self.set_boost(on);
            }
            let label = if ui.available_width() < 400.0 { "Use both for browsing" } else { BROWSING };
            ui.label(RichText::new(label).size(15.5)).on_hover_text(hint);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut dark = self.store.dark;
                if theme::valve(ui, &mut dark, theme::done_color(), "Dark").changed() {
                    self.store.dark = dark;
                    theme::set_dark(ui.ctx(), dark);
                    if let Some(w) = self.window {
                        theme::tint_title_bar(w);
                    }
                    self.persist();
                }
                ui.label(RichText::new("Dark").size(15.5));
                if !narrow {
                    ui.add_space(12.0);
                    self.pick_unit(ui);
                }
            });
        });
        if narrow {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Show speed in").size(15.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.pick_unit(ui));
            });
        }
    }

    fn clear_finished(&mut self) {
        self.store.entries.retain(|e| !e.finished());
        self.persist();
    }

    /// One line of controls per file: the likely action, and a menu for the rest.
    fn draw_list(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let mut clear = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Downloads").size(19.0));
            if self.store.entries.iter().any(|e| e.finished()) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let dots = theme::icon(ui, Glyph::Dots, "List options");
                    egui::Popup::menu(&dots).show(|ui| {
                        clear = ui.button("Clear finished").on_hover_text("Your files stay where they are").clicked();
                    });
                });
            }
        });
        ui.add_space(10.0);
        if self.store.entries.is_empty() {
            ui.label(RichText::new("Nothing yet").color(soft()));
        }
        let stopping = self.job.as_ref().filter(|j| j.stop.is_some()).map(|j| j.id);
        for e in self.store.entries.iter().rev() {
            let main: Option<(Glyph, &str, fn() -> Action)> = match &e.status {
                _ if stopping == Some(e.id) => None,
                Status::Active => Some((Glyph::Pause, "Pause", || Action::Pause)),
                Status::Waiting => None,
                Status::Paused => Some((Glyph::Play, "Resume", || Action::Resume)),
                Status::Failed(_) => Some((Glyph::Play, "Try again", || Action::Resume)),
                Status::Cancelled => Some((Glyph::Play, "Start again", || Action::Restart)),
                Status::Done => Some((Glyph::Folder, "Show file", || Action::Show)),
            };
            ui.push_id(e.id, |ui| ui.allocate_ui_with_layout(vec2(ui.available_width(), 48.0), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if stopping != Some(e.id) {
                    let dots = theme::icon(ui, Glyph::Dots, "More");
                    egui::Popup::menu(&dots).show(|ui| {
                        if matches!(e.status, Status::Paused | Status::Failed(_))
                            && ui.button("Continue with copied link").on_hover_text("For when the old link has expired. Copy a fresh one for the same file first.").clicked()
                        {
                            action = Some((e.id, Action::NewLink));
                        }
                        let (label, last) = if e.finished() { ("Remove from list", Action::Remove) } else { ("Cancel download", Action::Cancel) };
                        if ui.button(label).clicked() {
                            action = Some((e.id, last));
                        }
                    });
                }
                if let Some((glyph, label, make)) = main {
                    if theme::icon(ui, glyph, label).clicked() {
                        action = Some((e.id, make()));
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let level = if e.total > 0 { e.done as f32 / e.total as f32 } else { 0.0 };
                    let bad = matches!(e.status, Status::Failed(_));
                    theme::vial(ui, level, if bad { alert() } else { theme::done_color() });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add_space(5.0);
                        let quiet = if e.status == Status::Cancelled { soft() } else { ink() };
                        ui.add(egui::Label::new(RichText::new(&e.name).size(14.5).color(quiet)).truncate()).on_hover_text(&e.name);
                        let (short, long) = detail(e);
                        ui.add(egui::Label::new(RichText::new(short).size(12.5).color(if bad { alert() } else { soft() })).truncate()).on_hover_text(long);
                    });
                });
            }));
        }
        if clear {
            self.clear_finished();
        }
        if let Some((id, action)) = action {
            self.act(id, action);
        }
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        self.tick();
        let all = ui.max_rect();
        theme::background(ui.painter(), all);
        if all.width() >= SIDE_BY_SIDE {
            let pane = (all.width() * 0.27).clamp(280.0, 420.0);
            let (left, right) = all.split_left_right_at_x(all.right() - pane);
            let ui_left = &mut ui.new_child(UiBuilder::new().id_salt("left").max_rect(left));
            ui_left.set_clip_rect(left);
            egui::ScrollArea::vertical().id_salt("main").auto_shrink(false).show(ui_left, |ui| {
                egui::Frame::new().inner_margin(28.0).show(ui, |ui| self.draw(ui, left.height() - 62.0));
            });
            theme::pane(ui.painter(), right);
            let ui_right = &mut ui.new_child(UiBuilder::new().id_salt("right").max_rect(right));
            ui_right.set_clip_rect(right);
            egui::ScrollArea::vertical().id_salt("list").auto_shrink(false).show(ui_right, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 14, top: 24, bottom: 20 }).show(ui, |ui| self.draw_list(ui));
            });
        } else {
            egui::ScrollArea::vertical().id_salt("main").auto_shrink(false).show(ui, |ui| {
                let margin = if all.width() < 640.0 { 18.0 } else { 28.0 };
                egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                    // Leaves the top of the list in view, so it is clear there is more.
                    self.draw(ui, all.height() - margin - 150.0);
                    ui.add_space(26.0);
                    self.draw_list(ui);
                });
            });
        }
        // Full frame rate only while liquid is moving; otherwise four a second.
        if self.motion && (self.job.is_some() || self.speeds.iter().any(|s| s.1 > 0.0)) {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.boost.is_some() {
            let _ = sysproxy::restore();
        }
        if let Some(j) = &mut self.job {
            // Closing pauses. If a connection is slow to stop, the progress saved
            // in the last few seconds is used instead.
            j.stop.get_or_insert(Stop::Pause);
            j.progress.cancel.store(true, Relaxed);
            let limit = Instant::now() + Duration::from_secs(2);
            while !j.thread.is_finished() && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(20));
            }
            if j.thread.is_finished() {
                // A waiting download must not start now.
                self.store.entries.iter_mut().filter(|e| e.status == Status::Waiting).for_each(|e| e.status = Status::Paused);
                self.finish();
            }
        }
        let _ = self.store.save();
    }
}

fn drop_partial(e: &mut store::Entry) {
    if let Some(s) = e.saved.take() {
        s.discard();
    }
    e.done = 0;
    e.set(Status::Cancelled);
}

fn clipboard() -> Option<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
}

/// Links copied out of a page's source have `&amp;` where `&` belongs.
fn clean(url: &str) -> String {
    url.trim().trim_matches('"').replace("&amp;", "&")
}

fn status_line(j: &Job, links: &[Arc<Link>]) -> String {
    match j.stop {
        Some(Stop::Pause) => return "Pausing".into(),
        Some(Stop::Cancel) => return "Cancelling".into(),
        None => {}
    }
    let (done, total) = (j.progress.done.load(Relaxed) as f64, j.progress.total.load(Relaxed) as f64);
    if total == 0.0 {
        return if done > 0.0 { format!("{} so far", size(done)) } else { "Contacting the server".into() };
    }
    let speed = (done - j.had.unwrap_or(0) as f64) / j.started.elapsed().as_secs_f64().max(0.1);
    let mut text = format!("{:.0}% of {}", done / total * 100.0, size(total));
    if speed > 1_000.0 {
        text += &format!(", about {} left", duration((total - done) / speed));
    }
    if !j.progress.combined.load(Relaxed) && links.iter().filter(|l| l.is_enabled()).count() > 1 {
        text += " (this server allows one connection)";
    }
    text
}

/// A short line for the list, and the full story for its tooltip.
fn detail(e: &store::Entry) -> (String, String) {
    let percent = format!("{:.0}%", e.done as f64 / e.total.max(1) as f64 * 100.0);
    let of = if e.total > 0 { format!("{percent} of {}", size(e.total as f64)) } else { "Not started".into() };
    let same = |s: String| (s.clone(), s);
    match &e.status {
        Status::Waiting => same("Waiting".into()),
        Status::Active => same(of),
        Status::Paused => (if e.total > 0 { format!("Paused at {percent}") } else { "Paused".into() }, of),
        Status::Failed(why) if why.contains("expired") => (format!("Link expired at {percent}"), why.clone()),
        Status::Failed(why) => (format!("Stopped at {percent}"), why.clone()),
        Status::Cancelled => same("Cancelled".into()),
        Status::Done => (size(e.total as f64), format!("Downloaded {}", store::ago(e.when))),
    }
}

/// What to call a phone sharing its internet by USB; `None` for anything else.
fn phone(link: &Link) -> Option<&'static str> {
    let d = link.description.to_ascii_lowercase();
    if d.contains("apple mobile device") {
        Some("iPhone")
    } else if ["remote ndis", "rndis", "usbncm", "usb ncm"].iter().any(|k| d.contains(k)) {
        Some("Phone") // how Android appears; the maker's name isn't given
    } else {
        None
    }
}

/// The first phone is raspberry; everything else takes the remaining colours.
fn colors(links: &[Arc<Link>]) -> Vec<Color32> {
    let first = links.iter().position(|l| phone(l).is_some());
    let mut others = 0;
    links.iter().enumerate().map(|(i, _)| {
        if Some(i) == first {
            return theme::link_color(true, 0);
        }
        others += 1;
        theme::link_color(false, others - 1)
    }).collect()
}

fn size(bytes: f64) -> String {
    if bytes >= 1e9 { format!("{:.2} GB", bytes / 1e9) } else { format!("{:.1} MB", bytes / 1e6) }
}

fn duration(secs: f64) -> String {
    let s = secs.round().max(1.0) as u64;
    match s {
        0..=59 => format!("{s} sec"),
        60..=3599 => format!("{} min {} sec", s / 60, s % 60),
        _ => format!("{} hr {} min", s / 3600, s % 3600 / 60),
    }
}

/// Holds a lock while the app runs, since two copies would overwrite each
/// other's list. A second copy brings the first to the front instead.
fn only_copy(file: &Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let lock = std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(file.with_extension("lock"));
    if lock.is_err() {
        let title: Vec<u16> = "NetFuse\0".encode_utf16().collect();
        unsafe {
            let window = FindWindowW(std::ptr::null(), title.as_ptr());
            if !window.is_null() {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
    }
    lock.ok()
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1120.0, 610.0])
            .with_min_inner_size([420.0, 460.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()),
        ..Default::default()
    };
    // NETFUSE_STATE keeps test runs away from the real download list.
    let file = std::env::var_os("NETFUSE_STATE").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("NetFuse").join("state.json")
    });
    let Some(_lock) = only_copy(&file) else { return Ok(()) };
    eframe::run_native("NetFuse", options, Box::new(|cc| {
        let mut app = App::new(file);
        // Repairs the Windows setting if an earlier run was killed.
        if let Err(e) = sysproxy::repair() {
            app.message = Some((true, format!("Could not restore proxy setting: {e}")));
        }
        theme::install(&cc.egui_ctx, app.store.dark);
        app.window = theme::window_handle(cc);
        if let Some(w) = app.window {
            theme::tint_title_bar(w);
        }
        // `netfuse.exe LINK` opens and starts downloading straight away.
        if let Some(link) = std::env::args().nth(1) {
            app.url = link;
            app.submit();
        }
        Ok(Box::new(app))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
    use std::io::{Read, Write};

    struct Rig {
        ctx: egui::Context,
        app: App,
        dir: PathBuf,
        time: f64,
    }

    impl Rig {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("netfuse-ui-{}-{name}", std::process::id()));
            let ctx = egui::Context::default();
            theme::install(&ctx, false);
            let mut rig = Self { ctx, app: Self::app(&dir), dir, time: 0.0 };
            rig.frame(vec![]);
            rig
        }

        fn app(dir: &Path) -> App {
            let mut app = App::new(dir.join("state.json"));
            app.store.dir = Some(dir.to_path_buf());
            app.speeds = vec![(0, 0.0); 2];
            app.links = Arc::new(RwLock::new(vec![
                Link::new("Ethernet", "Apple Mobile Device Ethernet", [127, 0, 0, 2].into(), 0),
                Link::new("Wi-Fi", "Test adapter", [127, 0, 0, 3].into(), 0),
            ]));
            app.scanned = Instant::now() + Duration::from_secs(600); // keep these links
            app
        }

        /// Closes the app fully before opening it again, as a user would.
        fn reopen(&mut self) {
            let spare = self.dir.join("spare");
            drop(std::mem::replace(&mut self.app, Self::app(&spare)));
            self.app = Self::app(&self.dir);
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 610.0));
            let input = RawInput { screen_rect: Some(screen), events, time: Some(self.time), ..Default::default() };
            let app = &mut self.app;
            let _ = self.ctx.run_ui(input, |ui| app.frame(ui));
        }

        /// Clicks the control last drawn with this label.
        fn click(&mut self, label: &str) {
            self.frame(vec![]);
            let rect: Rect = self.ctx.data(|d| d.get_temp(egui::Id::unique(("hit", label)))).unwrap_or_else(|| panic!("no {label}"));
            let pos = rect.center();
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![button(true)]);
            self.frame(vec![button(false)]);
            self.frame(vec![]);
        }

        fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
            let limit = Instant::now() + Duration::from_secs(20);
            while !done(&self.app) {
                assert!(Instant::now() < limit, "timed out: {what}");
                self.frame(vec![]);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// Serves 8 MB with ranges at roughly 4 MB/s; `refuse` makes it answer 403.
    fn server(refuse: bool) -> (String, Arc<Vec<u8>>) {
        let body: Arc<Vec<u8>> = Arc::new((0..8_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/film.bin?sig=1", listener.local_addr().unwrap());
        let served = body.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let body = served.clone();
                std::thread::spawn(move || -> Option<()> {
                    loop {
                        let mut req = vec![];
                        let mut b = [0u8; 1];
                        while !req.ends_with(b"\r\n\r\n") {
                            if s.read(&mut b).ok()? == 0 {
                                return None;
                            }
                            req.push(b[0]);
                        }
                        if refuse {
                            s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").ok()?;
                            continue;
                        }
                        let req = String::from_utf8(req).ok()?;
                        let (a, z) = req.lines().find_map(|l| l.strip_prefix("Range: bytes="))?.split_once('-')?;
                        let (a, z): (usize, usize) = (a.parse().ok()?, z.parse().ok()?);
                        write!(s, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{z}/{}\r\nContent-Length: {}\r\n\r\n", body.len(), z - a + 1).ok()?;
                        for piece in body[a..=z].chunks(16 * 1024) {
                            std::thread::sleep(Duration::from_millis(60));
                            s.write_all(piece).ok()?;
                        }
                    }
                });
            }
        });
        (url, body)
    }

    #[test]
    fn recognises_phones() {
        let named = |d: &str| Link::new("Ethernet 3", d, [127, 0, 0, 2].into(), 0);
        for (description, name) in [
            ("Apple Mobile Device Ethernet", Some("iPhone")),
            ("Remote NDIS based Internet Sharing Device", Some("Phone")),
            ("SAMSUNG Mobile USB Remote NDIS Network Device #2", Some("Phone")),
            ("UsbNcm Host Device", Some("Phone")),
            ("Realtek USB FE Family Controller", None),
            ("Realtek RTL8822CE 802.11ac PCIe Adapter", None),
        ] {
            assert_eq!(phone(&named(description)), name, "{description}");
        }
        let c = colors(&[named("Wi-Fi"), named("UsbNcm Host Device"), named("Apple Mobile Device Ethernet")]);
        assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2]);
    }

    #[test]
    fn switches_and_paste() {
        let mut rig = Rig::new("switches");
        let links = rig.app.links.read().unwrap().clone();
        rig.click("iPhone");
        assert!(!links[0].is_enabled() && links[1].is_enabled());
        rig.click("iPhone");
        assert!(links[0].is_enabled());
        rig.click("Dark");
        assert!(rig.app.store.dark && Store::load(rig.dir.join("state.json")).dark);
        rig.click("Dark");
        assert_eq!(rig.app.speed(3_000_000.0), "3.00 MB/s");
        rig.click("Mbps");
        assert!(rig.app.speed(3_000_000.0) == "24.0 Mbps" && Store::load(rig.dir.join("state.json")).mbps);
        rig.click("MB/s");
        assert!(!rig.app.store.mbps);
        // Only reads the clipboard, so whatever the user copied stays there.
        let copied = clipboard();
        rig.click("Paste");
        match copied {
            Some(text) => assert!(rig.app.url == clean(&text)),
            None => assert!(rig.app.message.is_some()),
        }
        assert_eq!(clean(" \"https://x/a?b=1&amp;c=2\" "), "https://x/a?b=1&c=2");
        assert!(rig.app.boost.is_none());
        std::fs::remove_dir_all(&rig.dir).unwrap();
    }

    #[test]
    fn pause_close_reopen_resume() {
        let mut rig = Rig::new("resume");
        let (url, body) = server(false);
        rig.app.url = url.clone();
        rig.click("Download");
        rig.app.url = url;
        rig.click("Download"); // a second one waits its turn
        assert_eq!(rig.app.store.entries[1].status, Status::Waiting);
        rig.until("some progress", |a| a.store.entries[0].done > 1_500_000);
        rig.click("Pause");
        rig.until("paused", |a| a.job.is_none());
        assert_eq!(rig.app.store.entries[0].status, Status::Paused);
        assert_eq!(rig.app.store.entries[1].status, Status::Waiting);

        let dir = rig.dir.clone();
        rig.reopen();
        let had = rig.app.store.entries[0].done;
        assert!(had > 1_000_000 && rig.app.job.is_none());
        assert_eq!(rig.app.store.entries[1].status, Status::Paused);
        rig.click("Resume"); // the last one drawn is the oldest
        rig.until("resumed past the old point", |a| a.store.entries[0].done > had);
        rig.reopen(); // while running
        assert_eq!(rig.app.store.entries[0].status, Status::Paused);
        assert!(rig.app.store.entries[0].done >= had);
        rig.app.act(1, Action::Resume);
        rig.until("finished", |a| a.job.is_none());
        let e = rig.app.store.entries[0].clone();
        assert_eq!(e.status, Status::Done);
        assert!(e.url.is_empty(), "the private link must not be kept");
        assert!(std::fs::read(e.path.unwrap()).unwrap() == *body);
        rig.app.act(2, Action::Cancel);
        rig.app.clear_finished();
        assert!(rig.app.store.entries.is_empty() && dir.join("film.bin").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn expired_link_keeps_progress_and_cancel_cleans_up() {
        let mut rig = Rig::new("expired");
        let (url, _) = server(false);
        rig.app.url = url;
        rig.click("Download");
        rig.until("some progress", |a| a.store.entries[0].done > 1_000_000);
        rig.app.act(1, Action::Pause);
        rig.until("paused", |a| a.job.is_none());
        rig.app.store.entries[0].url = server(true).0;
        rig.app.act(1, Action::Resume);
        rig.until("refused", |a| a.job.is_none());
        let e = rig.app.store.entries[0].clone();
        assert!(matches!(&e.status, Status::Failed(why) if why.contains("expired")), "{:?}", e.status);
        let part = e.saved.expect("progress is kept").part;
        assert!(part.exists() && e.done > 1_000_000);
        rig.app.act(1, Action::Cancel);
        assert!(rig.app.store.entries[0].status == Status::Cancelled && !part.exists());
        std::fs::remove_dir_all(&rig.dir).unwrap();
    }
}
