#![windows_subsystem = "windows"]
mod flow;
mod theme;
use eframe::egui::{self, pos2, vec2, Align, Color32, Layout, Rect, RichText, UiBuilder};
use downdelta::{download, links, links::Link, proxy, speedtest, sysproxy};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{mpsc, Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use downdelta::store::{self, Status, Store};
use theme::{ink, soft, Glyph};

/// How long news stays before the folder shows again.
const NEWS: Duration = Duration::from_secs(12);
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
    /// Each link's count of file bytes at the start, and what earlier runs got.
    kept: Vec<(Arc<Link>, u64)>,
    begun: Option<store::Got>,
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
    sampled: Instant,
    scanned: Instant,
    stored: Instant,
    url: String,
    store: Store,
    downloads: PathBuf,
    job: Option<Job>,
    message: Option<(bool, String)>, // (is an error, text)
    /// The message on screen and when it appeared.
    news: (Option<String>, Instant),
    boost: Option<proxy::Proxy>,
    picking: Option<mpsc::Receiver<Option<PathBuf>>>,
    testing: Option<JoinHandle<std::io::Result<speedtest::Outcome>>>,
    /// Speed in bytes/s, data used and when.
    tested: Option<(f64, u64, Instant)>,
    window: Option<isize>,
    flow: flow::Flow,
    /// The side pane shows settings instead of downloads.
    settings: bool,
}

impl App {
    fn new(file: PathBuf) -> Self {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let mut app = Self {
            links: Arc::new(RwLock::new(vec![])),
            speeds: vec![],
            sampled: Instant::now(),
            scanned: Instant::now(),
            stored: Instant::now(),
            url: String::new(),
            store: Store::load(file),
            downloads: home.join("Downloads"),
            job: None,
            message: None,
            news: (None, Instant::now()),
            boost: None,
            picking: None,
            testing: None,
            tested: None,
            window: None,
            flow: flow::Flow::default(),
            settings: false,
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
                e.got = j.begun.map(|mut got| {
                    for (l, kept) in &j.kept {
                        got[kind(l) as usize] += l.kept.load(Relaxed) - kept;
                    }
                    got
                });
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
                    Some((sum * 1.25e5, r.used, Instant::now()))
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
                    e.got = e.begun();
                    e.set(Status::Paused);
                    next = false; // pausing should free the connection
                    // Nothing more is coming, so don't let the speed fade slowly.
                    self.speeds = self.links.read().unwrap().iter().map(|l| (l.bytes.load(Relaxed), 0.0)).collect();
                }
                (_, Some(Stop::Cancel)) => drop_partial(e),
                (Ok(Err(error)), None) => {
                    e.done = e.saved.as_ref().map_or(0, |s| s.done());
                    e.got = e.begun();
                    self.message = Some((true, format!("{} stopped. {}", e.name, store::plain(&error.to_string()))));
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
        let (id, url, dir, saved, begun) = (e.id, e.url.clone(), e.dir.clone(), e.saved.clone(), e.begun());
        let links = self.links.read().unwrap().clone();
        let progress = Arc::new(download::Progress::default());
        self.message = None;
        self.job = Some(Job {
            id,
            kept: links.iter().map(|l| (l.clone(), l.kept.load(Relaxed))).collect(),
            begun,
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
                    self.message = Some((true, "Copy the new link first, then choose this again.".into()));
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

    fn total_speed(&self) -> f64 {
        let links = self.links.read().unwrap();
        links.iter().zip(&self.speeds).filter(|(l, _)| l.is_enabled()).map(|(_, s)| s.1).fold(0.0, |a, b| a + b)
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

    fn start_test(&mut self) {
        let links: Vec<_> = self.links.read().unwrap().iter().filter(|l| l.is_enabled()).cloned().collect();
        self.tested = None;
        self.message = None;
        self.testing = Some(std::thread::spawn(move || speedtest::run(&links)));
    }

    /// The download in the vessel: the running one, or else the one
    /// paused last.
    fn current(&self) -> Option<u64> {
        let paused = || self.store.entries.iter().filter(|e| e.status == Status::Paused).max_by_key(|e| (e.when, e.id)).map(|e| e.id);
        self.job.as_ref().map(|j| j.id).or_else(paused)
    }

    /// One box and one button: it pastes while the box is empty, then downloads.
    fn link_box(&mut self, ui: &mut egui::Ui, area: Rect) {
        let empty = self.url.trim().is_empty();
        let (edit, pressed) = cell(ui, area, "link", |ui| {
            theme::link_box(ui, &mut self.url, "Paste a direct link to a file", if empty { "Paste" } else { "Download" })
        });
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut paste = pressed && empty;
        edit.context_menu(|ui| paste |= ui.button("Paste").clicked());
        if paste {
            match clipboard() {
                Some(text) => {
                    self.url = clean(&text);
                    self.message = None;
                }
                None => self.message = Some((true, "Nothing to paste. Copy a link first.".into())),
            }
        } else if (pressed || enter) && !empty {
            self.submit();
        }
    }

    /// The line under the link box: news for a few seconds, then where files go.
    fn news_line(&mut self, ui: &mut egui::Ui, area: Rect) {
        let news = self.message.as_ref().map(|m| m.1.clone());
        if news != self.news.0 {
            self.news = (news, Instant::now());
        } else if self.news.1.elapsed() > NEWS {
            self.message = None;
        }
        let line = if let Some((_, text)) = &self.message {
            theme::note(text).color(ink())
        } else if self.boost.is_some() {
            theme::note("Browsing is using both connections")
        } else {
            theme::note(format!("Saves to {}", self.folder().display()))
        };
        cell(ui, area, "news", |ui| {
            let hover = line.text().to_string();
            ui.add(egui::Label::new(line).truncate()).on_hover_text(hover);
        });
    }

    /// The streams, the speed, the vessel and the link box.
    fn stage(&mut self, ui: &mut egui::Ui, area: Rect, links: &[Arc<Link>]) {
        let pad = if area.width() < 560.0 { 20.0 } else { 36.0 };
        let inside = area.shrink2(vec2(pad, 0.0));
        let row = |bottom: f32, height: f32| Rect::from_min_max(pos2(inside.left(), bottom - height), pos2(inside.right(), bottom));
        let news = row(area.bottom() - 12.0, 24.0);
        let input = row(news.top() - 6.0, theme::BOX);
        let info = row(input.top() - 14.0, 48.0);
        let deep = (area.height() * 0.2).clamp(64.0, 132.0);
        let vessel = row(info.top() - 16.0, deep);
        let top = area.top() + 20.0;

        // Left to right: the phone, the speed, then everything else.
        let mut slots: Vec<Slot> = links.iter().enumerate().map(|(i, l)| Slot::Link(i, kind(l))).collect();
        slots.sort_by_key(|s| match s {
            Slot::Link(_, Kind::Phone) => 0,
            Slot::Link(_, Kind::Other) => 1,
            _ => 2,
        });
        if !links.iter().any(|l| kind(l) == Kind::Phone) {
            slots.insert(0, Slot::Add("Add a phone", "Plug it in by USB and share its internet.\n\niPhone: turn on Personal Hotspot. It needs iTunes or Apple Devices on this PC.\nAndroid: turn on USB tethering in the hotspot settings."));
        }
        if links.iter().all(|l| kind(l) == Kind::Phone) {
            slots.push(Slot::Add("Add Wi-Fi", "Join your home Wi-Fi with the Wi-Fi icon in the Windows taskbar."));
        }
        let wide = inside.width() / (slots.len() + 1) as f32;
        let place = |n: usize| {
            let n = if n == 0 { 0 } else { n + 1 };
            Rect::from_min_size(pos2(inside.left() + wide * n as f32, top), vec2(wide, 104.0))
        };

        let sum = self.total_speed();
        let sources: Vec<flow::Source> = slots.iter().enumerate().filter_map(|(n, s)| {
            let Slot::Link(i, kind) = *s else { return None };
            let on = links[i].is_enabled();
            let share = if on && sum > 0.0 { (self.speeds[i].1 / sum) as f32 } else { 0.0 };
            Some(flow::Source { x: place(n).center().x, color: kind.liquid(), on, share })
        }).collect();
        let (phone, other, wifi) = (Kind::Phone.liquid(), Kind::Other.liquid(), Kind::Wifi.liquid());
        let plain = [soft(); 2];
        let current = self.current().and_then(|id| self.store.entries.iter().find(|e| e.id == id));
        let (level, pool) = match current {
            Some(e) if e.total > 0 => {
                let level = (e.done as f64 / e.total as f64).min(1.0) as f32;
                match e.got {
                    Some(g) if g.iter().sum::<u64>() > 0 => (level, [(phone, g[0] as f32), (other, g[2] as f32), (wifi, g[1] as f32)]),
                    _ => (level, [(plain, 1.0), (plain, 0.0), (plain, 0.0)]), // not known, so neither colour
                }
            }
            // Nothing to measure: a little rests at the bottom, one part per connection.
            _ => {
                let have = |k: Kind| links.iter().filter(|l| l.is_enabled() && kind(l) == k).count() as f32;
                let parts = [(phone, have(Kind::Phone)), (other, have(Kind::Other)), (wifi, have(Kind::Wifi))];
                (if parts.iter().any(|p| p.1 > 0.0) { REST } else { 0.0 }, parts)
            }
        };
        let scene = flow::Scene { area, top: top + 66.0, vessel, sources: &sources, level: level.max(if sum > 0.0 { REST } else { 0.0 }), pool };
        if self.flow.show(ui, &scene) {
            // egui takes off one frame: 60 a second, or 30 behind other windows.
            let wait = if ui.input(|i| i.focused) { 32 } else { 48 };
            ui.ctx().request_repaint_after(Duration::from_millis(wait));
        }

        for (n, slot) in slots.iter().enumerate() {
            self.source(ui, place(n), links, slot);
        }
        let (total, unit) = store::speed(sum, self.store.mbps);
        let together = links.iter().filter(|l| l.is_enabled()).count() > 1;
        let middle = Rect::from_min_size(pos2(inside.left() + wide, top), vec2(wide, 104.0));
        stack(ui, middle, "total", |ui| {
            let size = theme::SPEED.min(wide * 0.38);
            ui.add(egui::Label::new(RichText::new(total).font(theme::semibold(size)).color(ink())).extend());
            ui.add(egui::Label::new(theme::text(if together { format!("{unit} together") } else { unit.into() }).color(soft())).extend());
        });
        self.now(ui, info, links);
        self.link_box(ui, input);
        self.news_line(ui, news);
    }

    /// One connection above its stream: name, speed and switch, or how to add it.
    fn source(&mut self, ui: &mut egui::Ui, area: Rect, links: &[Arc<Link>], slot: &Slot) {
        let (i, kind) = match *slot {
            Slot::Link(i, kind) => (i, kind),
            Slot::Add(hint, more) => {
                stack(ui, area, hint, |ui| {
                    ui.label(theme::label(hint)).on_hover_text(more);
                    ui.add_space(6.0);
                    let how = theme::button(ui, "Show how", false);
                    egui::Popup::menu(&how).width(320.0).show(|ui| {
                        egui::Frame::NONE.inner_margin(8.0).show(ui, |ui| {
                            ui.with_layout(Layout::top_down(Align::Min), |ui| ui.add(egui::Label::new(theme::text(more)).wrap()));
                        });
                    });
                });
                return;
            }
        };
        let link = &links[i];
        let name = match kind {
            Kind::Phone => "Phone",
            Kind::Wifi => "Wi-Fi",
            Kind::Other => &link.name,
        };
        let mut on = link.is_enabled();
        let speed = if on { self.speed(self.speeds[i].1) } else { "Off".into() };
        stack(ui, area, &format!("link {i}"), |ui| {
            ui.add(egui::Label::new(theme::label(name)).truncate()).on_hover_text(&link.description);
            ui.add_space(4.0);
            ui.add(egui::Label::new(theme::text(speed).color(soft())).extend());
            ui.add_space(4.0);
            if theme::switch(ui, &mut on, kind.color(), name).changed() {
                link.enabled.store(on, Relaxed);
            }
        });
    }

    /// Under the vessel: what it is filling with.
    fn now(&mut self, ui: &mut egui::Ui, area: Rect, links: &[Arc<Link>]) {
        let current = self.current().and_then(|id| self.store.entries.iter().find(|e| e.id == id)).cloned();
        let stopping = self.job.as_ref().and_then(|j| j.stop);
        let none_on = !links.iter().any(|l| l.is_enabled());
        let state = match (&self.job, stopping) {
            (_, Some(Stop::Pause)) => "Pausing".into(),
            (_, Some(Stop::Cancel)) => "Cancelling".into(),
            _ if none_on => "Switch on a connection to start".into(),
            (Some(j), _) => time_left(j, links),
            _ if current.is_some() => "Paused".into(),
            _ => "Paste a link and it fills up here".into(),
        };
        let (title, line) = match &current {
            Some(e) if e.total > 0 => (e.name.clone(), format!("{} of {}. {state}", percent(e), size(e.total as f64))),
            Some(e) => (e.name.clone(), state),
            None => ("Ready".into(), state),
        };
        let mut action = None;
        let buttons = if current.is_some() && stopping.is_none() { theme::TOUCH * 2.0 + 8.0 } else { 0.0 };
        let (words, right) = area.split_left_right_at_x(area.right() - buttons);
        let (a, b) = words.split_top_bottom_at_fraction(0.5);
        cell(ui, a, "title", |ui| ui.add(egui::Label::new(theme::label(&title)).truncate()).on_hover_text(&title));
        cell(ui, b, "line", |ui| ui.add(egui::Label::new(theme::text(&line).color(soft())).truncate()).on_hover_text(&line));
        if buttons > 0.0 {
            cell(ui, right, "now", |ui| {
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                let (glyph, name, act) = if self.job.is_some() { (Glyph::Pause, "Pause", Action::Pause) } else { (Glyph::Play, "Resume", Action::Resume) };
                if theme::icon(ui, glyph, name).clicked() {
                    action = Some(act);
                }
                if theme::icon(ui, Glyph::Close, "Cancel download").clicked() {
                    action = Some(Action::Cancel);
                }
            });
        }
        if let (Some(act), Some(e)) = (action, current) {
            self.act(e.id, act);
        }
    }

    fn clear_finished(&mut self) {
        self.store.entries.retain(|e| !e.finished());
        self.persist();
    }

    /// Downloads or Settings.
    fn pane(&mut self, ui: &mut egui::Ui, area: Rect) {
        ui.painter().rect_filled(area, 0.0, theme::surface());
        let inside = area.shrink2(vec2(20.0, 12.0));
        let (head, body) = inside.split_top_bottom_at_y(inside.top() + theme::TOUCH);
        let mut clear = false;
        cell(ui, head, "tabs", |ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for (name, settings) in [("Downloads", false), ("Settings", true)] {
                if theme::tab(ui, name, self.settings == settings).clicked() {
                    self.settings = settings;
                }
            }
            if !self.settings && self.store.entries.iter().any(|e| e.finished()) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    clear = theme::text_button(ui, "Clear").on_hover_text("Takes finished downloads off this list. Your files stay where they are").clicked();
                });
            }
        });
        if clear {
            self.clear_finished();
        }
        let body = Rect::from_min_max(body.min + vec2(0.0, 8.0), pos2(area.right() - 8.0, area.bottom()));
        let ui = &mut ui.new_child(UiBuilder::new().id_salt(("pane", self.settings)).max_rect(body).layout(Layout::top_down(Align::Min)));
        egui::ScrollArea::vertical().id_salt("scroll").auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(body.width() - 12.0);
            if self.settings { self.options(ui) } else { self.list(ui) }
        });
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        if self.store.entries.is_empty() {
            ui.add_space(8.0);
            ui.label(theme::text("Nothing here yet").color(soft()));
        }
        let mut action = None;
        for e in self.store.entries.iter().rev() {
            let stopping = self.job.as_ref().is_some_and(|j| j.id == e.id && j.stop.is_some());
            if let Some(a) = ui.push_id(e.id, |ui| row(ui, e, stopping)).inner {
                action = Some((e.id, a));
            }
        }
        if let Some((id, action)) = action {
            self.act(id, action);
        }
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        option(ui, "Dark", "", |ui| {
            let mut dark = self.store.dark;
            if theme::switch(ui, &mut dark, theme::both(), "Dark").changed() {
                self.store.dark = dark;
                theme::set_dark(ui.ctx(), dark);
                if let Some(w) = self.window {
                    theme::tint_title_bar(w);
                }
                self.persist();
            }
        });
        option(ui, "Show speed in", "", |ui| {
            if theme::choice(ui, ["MB/s", "Mbps"], &mut self.store.mbps) {
                self.persist();
            }
        });
        let folder = self.folder().display().to_string();
        option(ui, "Save files to", &folder, |ui| {
            if ui.add_enabled_ui(self.picking.is_none(), |ui| theme::button(ui, "Change", false)).inner.clicked() {
                self.pick_folder();
            }
        });
        option(ui, "Use both for browsing", "Shares websites and apps between your connections until you switch it off or close DownDelta. Uses the Windows proxy setting.", |ui| {
            let mut on = self.boost.is_some();
            if theme::switch(ui, &mut on, theme::both(), BROWSING).changed() {
                self.set_boost(on);
            }
        });
        let result = match self.tested {
            Some((speed, used, _)) => format!("{} together, using {} of data", self.speed(speed), size(used as f64)),
            None => "Takes 6 seconds and uses up to 80 MB per connection, including mobile data.".into(),
        };
        option(ui, "Speed test", &result, |ui| {
            // A test during a download would only measure what is left over.
            let ready = self.testing.is_none() && self.job.is_none() && self.links.read().unwrap().iter().any(|l| l.is_enabled());
            let name = if self.testing.is_some() { "Testing" } else { "Test speed" };
            if ui.add_enabled_ui(ready, |ui| theme::button(ui, name, false)).inner.clicked() {
                self.start_test();
            }
        });
    }

    fn frame(&mut self, ui: &mut egui::Ui) {
        self.tick();
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, theme::ground());
        let links = self.links.read().unwrap().clone();
        let (stage, pane) = if all.width() >= 860.0 {
            all.split_left_right_at_x(all.right() - 340.0)
        } else {
            all.split_top_bottom_at_y(all.top() + (all.height() * 0.66).max(410.0))
        };
        self.stage(ui, stage, &links);
        self.pane(ui, pane);
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
}

/// How full the vessel looks with nothing in progress.
const REST: f32 = 0.10;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Phone,
    Wifi,
    Other,
}

impl Kind {
    fn color(self) -> Color32 {
        match self {
            Kind::Phone => theme::phone(),
            Kind::Wifi => theme::wifi(),
            Kind::Other => theme::other(),
        }
    }

    fn liquid(self) -> flow::Tint {
        match self {
            Kind::Phone => [theme::phone_top(), theme::phone_low()],
            Kind::Wifi => [theme::wifi_top(), theme::wifi_low()],
            Kind::Other => [theme::other_top(), theme::other_low()],
        }
    }
}

enum Slot {
    Link(usize, Kind),
    Add(&'static str, &'static str),
}

/// A piece of the window that lays its contents out in a centred line.
fn cell<R>(ui: &mut egui::Ui, rect: Rect, salt: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    add(&mut ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::left_to_right(Align::Center))))
}

/// The same, one thing below another.
fn stack<R>(ui: &mut egui::Ui, rect: Rect, salt: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    add(&mut ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::top_down(Align::Center))))
}

/// A setting: its name, its control on the right and a note below.
fn option(ui: &mut egui::Ui, name: &str, more: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), theme::TOUCH), Layout::right_to_left(Align::Center), |ui| {
        control(ui);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(theme::label(name)).truncate()));
    });
    if !more.is_empty() {
        ui.add(egui::Label::new(theme::note(more)).wrap());
    }
    ui.add_space(14.0);
}

fn percent(e: &store::Entry) -> String {
    format!("{:.0}%", (e.done as f64 / e.total.max(1) as f64 * 100.0).min(100.0).floor())
}

fn row(ui: &mut egui::Ui, e: &store::Entry, stopping: bool) -> Option<Action> {
    let part_way = e.total > 0 && !e.finished();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if part_way { theme::ROW + 8.0 } else { theme::ROW }), egui::Sense::hover());
    if !ui.is_rect_visible(rect) && ui.memory(|m| m.focused()).is_none() {
        return None;
    }
    let (words, buttons) = rect.split_left_right_at_x(rect.right() - theme::TOUCH * 2.0);
    let words = Rect::from_min_max(words.min + vec2(0.0, 6.0), pos2(words.right() - 8.0, words.bottom()));
    let line = |from: f32, height: f32| Rect::from_min_size(words.min + vec2(0.0, from), vec2(words.width(), height));
    let (short, long) = detail(e);
    cell(ui, line(0.0, 22.0), "name", |ui| {
        let name = theme::label(&e.name).color(if e.status == Status::Cancelled { soft() } else { ink() });
        ui.add(egui::Label::new(name).truncate()).on_hover_text(&e.name);
    });
    cell(ui, line(22.0, 20.0), "state", |ui| ui.add(egui::Label::new(theme::note(short)).truncate()).on_hover_text(long));
    if part_way {
        let part = |n: u64| (n as f64 / e.total as f64) as f32;
        let parts = match e.got {
            Some(g) => [(theme::phone(), part(g[0])), (theme::other(), part(g[2])), (theme::wifi(), part(g[1]))],
            None => [(soft(), part(e.done)), (soft(), 0.0), (soft(), 0.0)],
        };
        theme::bar(ui, line(48.0, theme::FILE_BAR.0), ui.scope_id().with("bar"), theme::FILE_BAR.1, theme::track(), &parts);
    }
    if stopping {
        return None;
    }

    let mut action = None;
    let failed = matches!(e.status, Status::Failed(_));
    let main = match &e.status {
        Status::Active => Some((Glyph::Pause, "Pause", Action::Pause)),
        Status::Paused => Some((Glyph::Play, "Resume", Action::Resume)),
        Status::Failed(_) => Some((Glyph::Play, "Try again", Action::Resume)),
        Status::Cancelled => Some((Glyph::Play, "Start again", Action::Restart)),
        Status::Done => Some((Glyph::Folder, "Open folder", Action::Show)),
        Status::Waiting => None,
    };
    let (left, right) = buttons.split_left_right_at_fraction(0.5);
    if let Some((glyph, name, act)) = main {
        cell(ui, left, "main", |ui| {
            if theme::icon(ui, glyph, name).clicked() {
                action = Some(act);
            }
        });
    }
    cell(ui, right, "more", |ui| {
        let dots = theme::icon(ui, Glyph::Dots, &format!("More for {}", e.name));
        egui::Popup::menu(&dots).show(|ui| {
            if (failed || e.status == Status::Paused)
                && ui.button("Continue with copied link").on_hover_text("For when the old link has expired. Copy a fresh one for the same file first.").clicked()
            {
                action = Some(Action::NewLink);
            }
            let (label, last) = if e.finished() { ("Remove from list", Action::Remove) } else { ("Cancel download", Action::Cancel) };
            if ui.button(label).clicked() {
                action = Some(last);
            }
        });
    });
    action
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
    e.got = None;
    e.set(Status::Cancelled);
}

fn clipboard() -> Option<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
}

/// Links copied out of a page's source have `&amp;` where `&` belongs.
fn clean(url: &str) -> String {
    url.trim().trim_matches('"').replace("&amp;", "&")
}

fn time_left(j: &Job, links: &[Arc<Link>]) -> String {
    let (done, total) = (j.progress.done.load(Relaxed) as f64, j.progress.total.load(Relaxed) as f64);
    if total == 0.0 {
        return if done > 0.0 { format!("{} so far", size(done)) } else { "Contacting the server".into() };
    }
    let speed = (done - j.had.unwrap_or(0) as f64) / j.started.elapsed().as_secs_f64().max(0.1);
    let mut text = if speed > 1_000.0 { format!("About {} left", duration((total - done) / speed)) } else { "Starting".into() };
    if !j.progress.combined.load(Relaxed) && links.iter().filter(|l| l.is_enabled()).count() > 1 {
        text += " (this server allows one connection)";
    }
    text
}

/// The line under a name in the list, and its tooltip.
fn detail(e: &store::Entry) -> (String, String) {
    let same = |s: String| (s.clone(), s);
    let at = |word: &str| if e.total > 0 { format!("{word} at {}", percent(e)) } else { word.into() };
    match &e.status {
        Status::Waiting => same("Waiting for its turn".into()),
        Status::Active if e.total > 0 => same(format!("{} of {}", percent(e), size(e.total as f64))),
        Status::Active => same("Starting".into()),
        Status::Paused => same(at("Paused")),
        Status::Cancelled => same("Cancelled".into()),
        Status::Failed(why) if why.contains("expired") => {
            (at("Link expired"), "Copy a fresh link for the same file, then choose \"Continue with copied link\" in the menu.".into())
        }
        Status::Failed(why) => (store::plain(why), why.clone()),
        Status::Done => {
            let mut long = format!("Downloaded {}", store::ago(e.when));
            if let Some([phone, wifi, other]) = e.got {
                for (name, n) in [("phone", phone), ("Wi-Fi", wifi), ("other connections", other)] {
                    if n > 0 {
                        long += &format!("\n{} from {name}", size(n as f64));
                    }
                }
            }
            (size(e.total as f64), long)
        }
    }
}

/// What a connection is, from how Windows describes it.
fn kind(link: &Link) -> Kind {
    let d = link.description.to_ascii_lowercase();
    let has = |list: &[&str]| list.iter().any(|k| d.contains(k));
    // The last four are how Android appears.
    if has(&["apple mobile device", "remote ndis", "rndis", "usbncm", "usb ncm"]) {
        Kind::Phone
    } else if link.name.to_ascii_lowercase().contains("wi-fi") || has(&["wi-fi", "wireless", "802.11", "wlan"]) {
        Kind::Wifi
    } else {
        Kind::Other
    }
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
        let title: Vec<u16> = "DownDelta\0".encode_utf16().collect();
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
            .with_inner_size([1120.0, 700.0])
            .with_min_inner_size([460.0, 560.0])
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default()),
        ..Default::default()
    };
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    // DOWNDELTA_STATE keeps test runs away from the real download list.
    let file = std::env::var_os("DOWNDELTA_STATE").map(PathBuf::from).unwrap_or_else(|| {
        let file = local.join("DownDelta").join("state.json");
        store::adopt(&local.join("NetFuse").join("state.json"), &file);
        file
    });
    let Some(_lock) = only_copy(&file) else { return Ok(()) };
    eframe::run_native("DownDelta", options, Box::new(|cc| {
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
        // `downdelta.exe LINK` opens and starts downloading straight away.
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
            let dir = std::env::temp_dir().join(format!("downdelta-ui-{}-{name}", std::process::id()));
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
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 680.0));
            let input = RawInput { screen_rect: Some(screen), events, time: Some(self.time), ..Default::default() };
            let app = &mut self.app;
            self.ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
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
    fn recognises_connections() {
        for (name, description, want) in [
            ("Ethernet 3", "Apple Mobile Device Ethernet", Kind::Phone),
            ("Ethernet 3", "Remote NDIS based Internet Sharing Device", Kind::Phone),
            ("Ethernet 3", "SAMSUNG Mobile USB Remote NDIS Network Device #2", Kind::Phone),
            ("Ethernet 3", "UsbNcm Host Device", Kind::Phone),
            ("Ethernet", "Realtek USB FE Family Controller", Kind::Other),
            ("WLAN", "Realtek RTL8822CE 802.11ac PCIe Adapter", Kind::Wifi),
            ("Wi-Fi 2", "Some adapter", Kind::Wifi),
        ] {
            assert!(kind(&Link::new(name, description, [127, 0, 0, 2].into(), 0)) == want, "{description}");
        }
    }

    #[test]
    fn switches_and_paste() {
        let mut rig = Rig::new("switches");
        let links = rig.app.links.read().unwrap().clone();
        rig.click("Phone");
        assert!(!links[0].is_enabled() && links[1].is_enabled());
        rig.click("Phone");
        assert!(links[0].is_enabled());
        rig.click("Settings");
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
        rig.frame(vec![]);
        assert_eq!(rig.app.speed(rig.app.total_speed()), "0.0 MB/s");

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
        let got = e.got.unwrap();
        assert!(got.iter().sum::<u64>() == e.total && got[0] > 0 && got[1] > 0, "{got:?} of {}", e.total);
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
