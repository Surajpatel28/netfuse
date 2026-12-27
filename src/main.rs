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
use theme::{ink, soft, Glyph};

/// How long news and test results stay before the folder shows again.
const NEWS: Duration = Duration::from_secs(12);
const TESTED: Duration = Duration::from_secs(60);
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

    fn show(&mut self, message: Option<(bool, String)>) {
        self.message = message;
    }

    /// The download the heading talks about: the running one, or else the one
    /// paused last.
    fn current(&self) -> Option<u64> {
        let paused = || self.store.entries.iter().filter(|e| e.status == Status::Paused).max_by_key(|e| (e.when, e.id)).map(|e| e.id);
        self.job.as_ref().map(|j| j.id).or_else(paused)
    }

    fn link_row(&mut self, ui: &mut egui::Ui) {
        let (mut go, mut paste) = (false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), theme::TOUCH), Layout::right_to_left(Align::Center), |ui| {
            // Drawn from the right, so the box gets the rest; Tab still goes left to right.
            let ready = !self.url.trim().is_empty();
            let buttons = 199.0;
            let width = ui.available_width() - buttons;
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let r = theme::input(ui, &mut self.url, "Paste a direct link to a file", width);
                go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                r.context_menu(|ui| paste |= ui.button("Paste").clicked());
                paste |= theme::button(ui, "Paste", false).clicked();
                go |= ui.add_enabled_ui(ready, |ui| theme::button(ui, "Download", true)).inner.clicked();
            });
        });
        if paste {
            match clipboard() {
                Some(text) => {
                    self.url = clean(&text);
                    self.message = None;
                }
                None => self.show(Some((true, "Nothing to paste. Copy a link first.".into()))),
            }
        }
        if go {
            self.submit();
        }
    }

    /// Says where files go. News takes its place for a few seconds.
    fn folder_row(&mut self, ui: &mut egui::Ui) {
        let news = self.message.as_ref().map(|m| m.1.clone());
        if news != self.news.0 {
            self.news = (news, Instant::now());
        } else if self.news.1.elapsed() > NEWS {
            self.message = None;
        }
        ui.allocate_ui_with_layout(vec2(ui.available_width(), theme::TOUCH), Layout::right_to_left(Align::Center), |ui| {
            if ui.add_enabled_ui(self.picking.is_none(), |ui| theme::text_button(ui, "Change folder")).inner.clicked() {
                self.pick_folder();
            }
            let line = if let Some((_, text)) = &self.message {
                theme::text(text)
            } else if let Some((speed, used, _)) = self.tested.filter(|t| t.2.elapsed() < TESTED) {
                theme::text(format!("Tested at {}, using {} of data", self.speed(speed), size(used as f64)))
            } else {
                theme::text(format!("Saves to {}", self.folder().display())).color(soft())
            };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let hover = line.text().to_string();
                ui.add(egui::Label::new(line).truncate()).on_hover_text(hover);
            });
        });
    }

    fn panel(&mut self, ui: &mut egui::Ui, links: &[Arc<Link>]) {
        const PAD: f32 = 20.0;
        const NUMBER: f32 = 260.0;
        let mut blocks: Vec<Block> = links.iter().enumerate().map(|(i, l)| Block::Link(i, kind(l))).collect();
        blocks.sort_by_key(|b| matches!(b, Block::Link(_, k) if *k != Kind::Phone));
        if !links.iter().any(|l| kind(l) == Kind::Phone) {
            blocks.insert(0, Block::Add("Plug in a phone by USB and share its internet", "iPhone: turn on Personal Hotspot. It needs iTunes or Apple Devices on this PC.\nAndroid: turn on USB tethering in the hotspot settings."));
        }
        if links.iter().all(|l| kind(l) == Kind::Phone) {
            blocks.push(Block::Add("Join your home Wi-Fi", "Use the Wi-Fi icon in the Windows taskbar."));
        }
        let inner = ui.available_width() - PAD * 2.0;
        let wide = |b: &Block| if matches!(b, Block::Add(..)) { 366.0 } else { 318.0 };
        let beside = inner >= NUMBER + blocks.iter().map(wide).sum::<f32>();
        let top = 60.0;
        let under = if beside { 0.0 } else { 8.0 + 48.0 * blocks.len() as f32 };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), PAD * 2.0 + top + under + 16.0 + theme::SPEED_BAR.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, theme::PANEL_RADIUS, theme::surface());
        let inside = rect.shrink(PAD);

        let (total, unit) = store::speed(self.total_speed(), self.store.mbps);
        let active = links.iter().filter(|l| l.is_enabled()).count();
        let number = Rect::from_min_size(inside.min, vec2(NUMBER, top));
        cell(ui, number, "total", |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let r = ui.add(egui::Label::new(RichText::new(total).font(theme::semibold(theme::SPEED)).color(ink())).extend());
            let unit = if active > 1 { format!("{unit} together") } else { unit.into() };
            // Set on the big number's baseline.
            let line = Rect::from_min_max(pos2(r.rect.right() + 10.0, r.rect.bottom() - 34.0), pos2(number.right(), r.rect.bottom() - 6.0));
            cell(ui, line, "unit", |ui| ui.add(egui::Label::new(theme::text(unit).color(soft())).extend()));
        });

        for (n, block) in blocks.iter().enumerate() {
            let area = if beside {
                let right = inside.right() - blocks[n + 1..].iter().map(wide).sum::<f32>();
                Rect::from_min_max(pos2(right - wide(block) + 28.0, inside.top() + 6.0), pos2(right, inside.top() + 54.0))
            } else {
                Rect::from_min_size(inside.min + vec2(0.0, top + 8.0 + 48.0 * n as f32), vec2(inside.width(), 48.0))
            };
            self.block(ui, area, links, block);
        }

        let sum = self.total_speed();
        let mut parts = [(theme::phone(), 0.0), (theme::wifi(), 0.0), (soft(), 0.0)];
        for (l, s) in links.iter().zip(&self.speeds).filter(|(l, _)| sum > 0.0 && l.is_enabled()) {
            parts[kind(l) as usize].1 += (s.1 / sum) as f32;
        }
        let bar = Rect::from_min_max(pos2(inside.left(), inside.bottom() - theme::SPEED_BAR.0), inside.max);
        theme::bar(ui, bar, egui::Id::unique("speeds"), theme::SPEED_BAR.1, theme::control(), &parts);
    }

    /// One connection: square, name, speed and switch, or how to add it.
    fn block(&mut self, ui: &mut egui::Ui, area: Rect, links: &[Arc<Link>], block: &Block) {
        let (i, kind) = match *block {
            Block::Link(i, kind) => (i, kind),
            Block::Add(hint, more) => {
                let (a, b) = area.split_top_bottom_at_fraction(0.5);
                cell(ui, a, hint, |ui| ui.label(theme::label("Add a connection")).on_hover_text(more));
                cell(ui, b, more, |ui| ui.add(egui::Label::new(theme::note(hint)).truncate()).on_hover_text(more));
                return;
            }
        };
        let link = &links[i];
        let name = match kind {
            Kind::Phone => "Phone by USB",
            Kind::Wifi => "Wi-Fi",
            Kind::Other => &link.name,
        };
        let ui = &mut ui.new_child(UiBuilder::new().id_salt(("link", i)).max_rect(area).layout(Layout::right_to_left(Align::Center)));
        let mut on = link.is_enabled();
        if theme::switch(ui, &mut on, kind.color(), name).changed() {
            link.enabled.store(on, Relaxed);
        }
        let speed = if on { self.speeds[i].1 } else { 0.0 };
        ui.add(egui::Label::new(theme::text(self.speed(speed))).extend());
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (square, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
            ui.painter().rect_filled(square, 2.0, kind.color());
            ui.add(egui::Label::new(theme::label(name)).truncate()).on_hover_text(&link.description);
        });
    }

    fn heading(&mut self, ui: &mut egui::Ui, links: &[Arc<Link>]) {
        let current = self.current();
        let stopping = self.job.as_ref().and_then(|j| j.stop);
        let state = match (&self.job, stopping) {
            (_, Some(Stop::Pause)) => "Pausing".into(),
            (_, Some(Stop::Cancel)) => "Cancelling".into(),
            _ if !links.iter().any(|l| l.is_enabled()) => "No connection on".into(),
            (Some(j), _) => time_left(j, links),
            _ if current.is_some() => "Paused".into(),
            _ => String::new(),
        };
        let (mut clear, mut cancel) = (false, false);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), theme::TOUCH), Layout::right_to_left(Align::Center), |ui| {
            let dots = theme::icon(ui, Glyph::Dots, "List options");
            egui::Popup::menu(&dots).show(|ui| {
                let any = self.store.entries.iter().any(|e| e.finished());
                clear = ui.add_enabled(any, egui::Button::new("Clear finished")).on_hover_text("Your files stay where they are").clicked();
            });
            if current.is_some() && stopping.is_none() {
                cancel = theme::button(ui, "Cancel download", false).clicked();
            }
            let room = ui.available_width() - 120.0;
            if room > 40.0 && !state.is_empty() {
                ui.allocate_ui_with_layout(vec2(room, theme::TOUCH), Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(theme::text(&state).color(soft())).truncate()).on_hover_text(&state);
                });
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("Downloads").font(theme::semibold(theme::HEADING)).color(ink()));
            });
        });
        if clear {
            self.clear_finished();
        }
        if let (true, Some(id)) = (cancel, current) {
            self.act(id, Action::Cancel);
        }
    }

    fn clear_finished(&mut self) {
        self.store.entries.retain(|e| !e.finished());
        self.persist();
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        if self.store.entries.is_empty() {
            ui.add_space(12.0);
            ui.label(theme::text("Paste a link above to start your first download").color(soft()));
            return;
        }
        let cols = Columns::fit(ui.available_width() - 12.0); // room for the scroll bar
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), egui::Sense::hover());
        for (range, title) in [(cols.name, "Name"), (cols.progress, "Progress"), (cols.phone, "From phone"), (cols.wifi, "From Wi-Fi"), (cols.size, "Size")] {
            if range.1 > range.0 {
                cell(ui, cols.rect(head, range), title, |ui| ui.label(theme::note(title)));
            }
        }
        ui.painter().hline(head.x_range(), head.bottom(), egui::Stroke::new(1.0, theme::divider()));
        let mut action = None;
        egui::ScrollArea::vertical().id_salt("list").auto_shrink(false).show(ui, |ui| {
            for e in self.store.entries.iter().rev() {
                let stopping = self.job.as_ref().is_some_and(|j| j.id == e.id && j.stop.is_some());
                if let Some(a) = ui.push_id(e.id, |ui| row(ui, e, &cols, stopping)).inner {
                    action = Some((e.id, a));
                }
            }
        });
        if let Some((id, action)) = action {
            self.act(id, action);
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui, bar: Rect, pad: f32, two: bool) {
        ui.painter().rect_filled(bar, 0.0, theme::surface());
        let inside = bar.shrink2(vec2(pad, 8.0));
        let (first, second) = if two { inside.split_top_bottom_at_fraction(0.5) } else { (inside, inside) };
        cell(ui, first, "browsing", |ui| {
            let mut on = self.boost.is_some();
            let hint = "Shares websites and apps between them. Uses the Windows proxy setting until you switch it off or close NetFuse.";
            if theme::switch(ui, &mut on, ink(), BROWSING).on_hover_text(hint).changed() {
                self.set_boost(on);
            }
            ui.label(theme::label(BROWSING)).on_hover_text(hint);
        });
        cell(ui, second, "options", |ui| {
            // Placed by hand from the right, but drawn left to right for the Tab key.
            if !two {
                ui.add_space((ui.available_width() - 386.0).max(0.0));
            }
            // A test during a download would only measure what is left over.
            let ready = self.testing.is_none() && self.job.is_none() && self.links.read().unwrap().iter().any(|l| l.is_enabled());
            let name = if self.testing.is_some() { "Testing" } else { "Test speed" };
            let hint = "Takes 6 seconds and uses some mobile data, up to 80 MB per connection";
            if ui.add_enabled_ui(ready, |ui| theme::button(ui, name, false)).inner.on_hover_text(hint).clicked() {
                self.start_test();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut dark = self.store.dark;
                if theme::switch(ui, &mut dark, ink(), "Dark").changed() {
                    self.store.dark = dark;
                    theme::set_dark(ui.ctx(), dark);
                    if let Some(w) = self.window {
                        theme::tint_title_bar(w);
                    }
                    self.persist();
                }
                ui.label(theme::label("Dark"));
                ui.add_space(4.0);
                if theme::choice(ui, ["MB/s", "Mbps"], &mut self.store.mbps) {
                    self.persist();
                }
            });
        });
    }

    /// Everything stays in place except the table, which scrolls.
    fn frame(&mut self, ui: &mut egui::Ui) {
        self.tick();
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, theme::ground());
        let pad = if all.width() < 640.0 { 20.0 } else { 32.0 };
        let two = all.width() < 780.0;
        let (top, bar) = all.split_top_bottom_at_y(all.bottom() - if two { 108.0 } else { 60.0 });
        let main = Rect::from_min_max(top.min + vec2(pad, 8.0), pos2(top.right() - pad, top.bottom()));
        let links = self.links.read().unwrap().clone();
        ui.scope_builder(UiBuilder::new().id_salt("main").max_rect(main).layout(Layout::top_down(Align::Min)), |ui| {
            self.link_row(ui);
            self.folder_row(ui);
            ui.add_space(8.0);
            self.panel(ui, &links);
            ui.add_space(16.0);
            self.heading(ui, &links);
            self.table(ui);
        });
        self.bottom_bar(ui, bar, pad, two);
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Phone,
    Wifi,
    Other,
}

impl Kind {
    /// Anything that is neither, such as a network cable, stays grey.
    fn color(self) -> Color32 {
        match self {
            Kind::Phone => theme::phone(),
            Kind::Wifi => theme::wifi(),
            Kind::Other => soft(),
        }
    }
}

enum Block {
    Link(usize, Kind),
    Add(&'static str, &'static str),
}

/// Where each column starts and ends. Empty ones don't fit the window.
struct Columns {
    name: (f32, f32),
    progress: (f32, f32),
    phone: (f32, f32),
    wifi: (f32, f32),
    size: (f32, f32),
    actions: (f32, f32),
}

impl Columns {
    fn fit(width: f32) -> Self {
        let (progress, share, size) = match width {
            w if w >= 860.0 => (210.0, 100.0, 92.0),
            w if w >= 720.0 => (150.0, 92.0, 88.0),
            w if w >= 540.0 => (150.0, 0.0, 88.0),
            _ => (104.0, 0.0, 0.0),
        };
        let mut right = width;
        let mut take = |w: f32| {
            right -= w;
            (right, right + (w - 16.0).max(0.0))
        };
        let actions = take(156.0);
        let (size, wifi, phone, progress) = (take(size), take(share), take(share), take(progress));
        Self { name: (0.0, right - 16.0), progress, phone, wifi, size, actions: (actions.0, width) }
    }

    fn rect(&self, row: Rect, (from, to): (f32, f32)) -> Rect {
        Rect::from_x_y_ranges(row.left() + from..=row.left() + to, row.y_range())
    }
}

/// A piece of the window that lays its contents out in a centred line.
fn cell<R>(ui: &mut egui::Ui, rect: Rect, salt: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    add(&mut ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::left_to_right(Align::Center))))
}

fn row(ui: &mut egui::Ui, e: &store::Entry, cols: &Columns, stopping: bool) -> Option<Action> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW), egui::Sense::hover());
    if !ui.is_rect_visible(rect) && ui.memory(|m| m.focused()).is_none() {
        return None;
    }
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, theme::divider()));
    let known = e.total > 0;
    let level = if known { (e.done as f64 / e.total as f64).min(1.0) } else { 0.0 };

    let name = cols.rect(rect, cols.name);
    let title = |ui: &mut egui::Ui| {
        let hover = if e.status == Status::Done { format!("{}\nDownloaded {}", e.name, store::ago(e.when)) } else { e.name.clone() };
        ui.add(egui::Label::new(theme::label(&e.name)).truncate()).on_hover_text(hover);
    };
    match detail(e) {
        Some((short, long)) => {
            cell(ui, Rect::from_min_max(name.min + vec2(0.0, 9.0), pos2(name.right(), name.top() + 31.0)), "name", title);
            cell(ui, Rect::from_min_max(name.min + vec2(0.0, 31.0), pos2(name.right(), name.top() + 51.0)), "state", |ui| {
                ui.add(egui::Label::new(theme::note(short)).truncate()).on_hover_text(long);
            });
        }
        None => cell(ui, name, "name", title),
    }

    let area = cols.rect(rect, cols.progress);
    let bar = Rect::from_min_max(pos2(area.left(), area.center().y - theme::FILE_BAR.0 / 2.0), pos2(area.right() - 48.0, area.center().y + theme::FILE_BAR.0 / 2.0));
    let part = |n: u64| if known { (n as f64 / e.total as f64) as f32 } else { 0.0 };
    let parts = match e.got {
        Some(got) => [(theme::phone(), part(got[0])), (theme::wifi(), part(got[1])), (soft(), part(got[2]))],
        None => [(theme::phone(), 0.0), (theme::wifi(), 0.0), (soft(), level as f32)], // not known, so neither colour
    };
    theme::bar(ui, bar, ui.scope_id().with("bar"), theme::FILE_BAR.1, theme::track(), &parts);
    let percent = Rect::from_min_max(pos2(area.right() - 40.0, area.top() - 1.0), area.max - vec2(0.0, 1.0));
    cell(ui, percent, "percent", |ui| ui.add(egui::Label::new(theme::note(format!("{:.0}%", (level * 100.0).floor()))).extend()));

    for (range, salt, bytes) in [(cols.phone, "phone", e.got.map(|g| g[0])), (cols.wifi, "wifi", e.got.map(|g| g[1])), (cols.size, "size", known.then_some(e.total))] {
        if range.1 > range.0 {
            cell(ui, cols.rect(rect, range), salt, |ui| {
                let r = ui.add(egui::Label::new(theme::text(bytes.map_or("–".into(), |b| size(b as f64)))).extend());
                if bytes.is_none() && salt != "size" && e.done > 0 {
                    r.on_hover_text("This file was started before NetFuse recorded this");
                }
            });
        }
    }
    if stopping {
        return None;
    }

    let mut action = None;
    let area = cols.rect(rect, cols.actions);
    let failed = matches!(e.status, Status::Failed(_));
    let main: Option<(Glyph, &str, Action)> = match &e.status {
        Status::Active => Some((Glyph::Pause, "Pause", Action::Pause)),
        Status::Paused => Some((Glyph::Play, "Resume", Action::Resume)),
        Status::Cancelled => Some((Glyph::Play, "Start again", Action::Restart)),
        Status::Done => Some((Glyph::Folder, "Open folder", Action::Show)),
        Status::Waiting | Status::Failed(_) => None,
    };
    if failed {
        let place = Rect::from_min_max(pos2(area.right() - theme::TOUCH - 104.0, area.top()), area.max);
        cell(ui, place, "again", |ui| {
            if theme::button(ui, "Try again", false).clicked() {
                action = Some(Action::Resume);
            }
        });
    } else if let Some((glyph, name, act)) = main {
        let place = Rect::from_min_max(pos2(area.right() - theme::TOUCH * 2.0 - 4.0, area.top()), area.max);
        cell(ui, place, "main", |ui| {
            if theme::icon(ui, glyph, name).clicked() {
                action = Some(act);
            }
        });
    }
    let place = Rect::from_min_max(pos2(area.right() - theme::TOUCH, area.top()), area.max);
    cell(ui, place, "more", |ui| {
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

/// A short line under the name when there is something to say, and its tooltip.
fn detail(e: &store::Entry) -> Option<(String, String)> {
    let same = |s: &str| Some((s.to_string(), s.to_string()));
    match &e.status {
        Status::Waiting => same("Waiting for its turn"),
        Status::Paused => same("Paused"),
        Status::Cancelled => same("Cancelled"),
        Status::Failed(why) if why.contains("expired") => {
            Some((store::plain(why), "Copy a fresh link for the same file, then choose \"Continue with copied link\" in the menu.".into()))
        }
        Status::Failed(why) => Some((store::plain(why), why.clone())),
        Status::Active | Status::Done => None,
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
            .with_inner_size([1120.0, 680.0])
            .with_min_inner_size([460.0, 560.0])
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
        rig.click("Phone by USB");
        assert!(!links[0].is_enabled() && links[1].is_enabled());
        rig.click("Phone by USB");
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
