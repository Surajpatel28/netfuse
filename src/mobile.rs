//! The download queue behind the Android app. The screens send short commands
//! and draw whatever `snapshot` returns; everything else happens here.
use crate::download::{download, Progress};
use crate::links::Link;
use crate::speedtest;
use crate::store::{plain, Entry, Got, Status, Store};
use serde_json::{json, Value};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const PER_LINK: usize = 8;
/// Android needs a moment to bring a network up after the app opens.
const SETTLE: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Pause,
    Cancel,
}

struct Job {
    id: u64,
    progress: Arc<Progress>,
    stop: Option<Stop>,
    /// Each link's byte count at the start, to tell their shares apart.
    before: Vec<u64>,
    /// The same for file bytes, and what earlier runs had already saved.
    kept: Vec<u64>,
    begun: Option<Got>,
}

struct State {
    store: Store,
    job: Option<Job>,
    stored: Instant,
    message: Option<(bool, String)>, // (is an error, text)
    testing: bool,
    tested: Option<Value>,
}

pub struct Manager {
    pub links: Vec<Arc<Link>>,
    dir: PathBuf,
    state: Mutex<State>,
}

impl Manager {
    pub fn new(links: Vec<Arc<Link>>, file: PathBuf, dir: PathBuf) -> Arc<Self> {
        let state = State { store: Store::load(file), job: None, stored: Instant::now(), message: None, testing: false, tested: None };
        Arc::new(Self { links, dir, state: Mutex::new(state) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Says which network a link should use now; 0 when it has none.
    pub fn set_network(&self, link: usize, network: u64) {
        let Some(link) = self.links.get(link) else { return };
        if network != 0 {
            link.network.store(network, Relaxed);
        }
        link.offline.store(network == 0, Relaxed);
    }

    /// Runs one command, such as `{"op":"pause","id":3}`.
    pub fn command(self: &Arc<Self>, text: &str) {
        let c: Value = serde_json::from_str(text).unwrap_or_default();
        let id = c["id"].as_u64().unwrap_or(0);
        let url = || c["url"].as_str().unwrap_or("").trim().to_string();
        let mut s = self.lock();
        s.message = None;
        match c["op"].as_str().unwrap_or("") {
            "add" => {
                let url = url();
                if !is_link(&url) {
                    s.message = Some((true, "That isn't a link. It should start with http:// or https://".into()));
                    return;
                }
                s.store.add(url, &self.dir);
            }
            "relink" => {
                let url = url();
                if !is_link(&url) {
                    s.message = Some((true, "That isn't a link. It should start with http:// or https://".into()));
                    return;
                }
                if let Some(e) = s.store.get(id).filter(|e| !matches!(e.status, Status::Active)) {
                    e.url = url;
                    e.set(Status::Waiting);
                }
            }
            "dark" => s.store.dark = c["on"].as_bool().unwrap_or(false),
            "unit" => s.store.mbps = c["mbps"].as_bool().unwrap_or(false),
            "clear" => s.store.entries.retain(|e| !e.finished()),
            "test" => return self.test(&mut s),
            op => {
                if let Some(j) = s.job.as_mut().filter(|j| j.id == id) {
                    j.stop = Some(match op {
                        "pause" => Stop::Pause,
                        "cancel" => Stop::Cancel,
                        _ => return,
                    });
                    j.progress.cancel.store(true, Relaxed);
                    return;
                }
                let Some(e) = s.store.get(id) else { return };
                match op {
                    "pause" => e.set(Status::Paused),
                    "resume" => e.set(Status::Waiting),
                    "cancel" => drop_partial(e),
                    "restart" => {
                        drop_partial(e);
                        e.set(Status::Waiting);
                    }
                    // Only the list entry goes, and any unfinished piece. A
                    // downloaded file is never deleted.
                    "remove" => {
                        drop_partial(e);
                        s.store.entries.retain(|e| e.id != id);
                    }
                    _ => return,
                }
            }
        }
        persist(&mut s);
        self.pump(&mut s);
    }

    /// Starts the oldest waiting download if nothing is running.
    fn pump(self: &Arc<Self>, s: &mut State) {
        if s.job.is_some() {
            return;
        }
        let Some(e) = s.store.entries.iter_mut().find(|e| e.status == Status::Waiting) else { return };
        e.set(Status::Active);
        let (id, url, dir, saved, begun) = (e.id, e.url.clone(), e.dir.clone(), e.saved.clone(), e.begun());
        let progress = Arc::new(Progress::default());
        s.job = Some(Job {
            id,
            progress: progress.clone(),
            stop: None,
            before: self.links.iter().map(|l| l.bytes.load(Relaxed)).collect(),
            kept: self.links.iter().map(|l| l.kept.load(Relaxed)).collect(),
            begun,
        });
        persist(s);
        let me = self.clone();
        std::thread::spawn(move || {
            let limit = Instant::now() + SETTLE;
            while !me.links.iter().any(|l| l.is_online()) && Instant::now() < limit && !progress.cancel.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let run = std::panic::AssertUnwindSafe(|| download(&url, &dir, &me.links, PER_LINK, progress, saved));
            let result = std::panic::catch_unwind(run).unwrap_or_else(|_| Err(io::Error::other("unexpected error")));
            me.finish(result);
        });
    }

    /// Files away a download that has ended, then starts the next one waiting.
    fn finish(self: &Arc<Self>, result: io::Result<PathBuf>) {
        let mut guard = self.lock();
        let s = &mut *guard;
        sync(s, &self.links);
        let Some(job) = s.job.take() else { return };
        let mut next = true;
        if let Some(e) = s.store.get(job.id) {
            match (result, job.stop) {
                (Ok(path), _) => {
                    // Another file may have had this name already.
                    if let Some(name) = path.file_name() {
                        e.name = name.to_string_lossy().into_owned();
                    }
                    e.done = e.total.max(e.done);
                    e.total = e.done;
                    e.path = Some(path);
                    e.saved = None;
                    e.url.clear();
                    e.set(Status::Done);
                    s.message = Some((false, format!("Downloaded {}", e.name)));
                }
                (_, Some(Stop::Pause)) => {
                    e.done = e.saved.as_ref().map_or(0, |s| s.done());
                    e.got = e.begun();
                    e.set(Status::Paused);
                    next = false; // pausing should free the connection
                }
                (_, Some(Stop::Cancel)) => drop_partial(e),
                (Err(error), None) => {
                    e.done = e.saved.as_ref().map_or(0, |s| s.done());
                    e.got = e.begun();
                    e.set(Status::Failed(error.to_string()));
                    s.message = Some((true, format!("{} stopped. {}", e.name, plain(&error.to_string()))));
                }
            }
        }
        persist(s);
        if next {
            self.pump(s);
        }
    }

    fn test(self: &Arc<Self>, s: &mut State) {
        if s.testing || s.job.is_some() {
            return;
        }
        s.testing = true;
        s.tested = None;
        let me = self.clone();
        std::thread::spawn(move || {
            let online: Vec<_> = me.links.iter().filter(|l| l.is_online()).cloned().collect();
            let result = if online.is_empty() { Err(io::Error::other("no internet connection is on")) } else { speedtest::run(&online) };
            let mut s = me.lock();
            s.testing = false;
            match result {
                Ok(r) => s.tested = Some(json!({"mbps": r.links.iter().map(|l| l.1).sum::<f64>(), "used": r.used})),
                Err(e) => s.message = Some((true, format!("Speed test failed: {e}"))),
            }
        });
    }

    /// Everything the screens show, as JSON. Links to files are left out.
    pub fn snapshot(&self) -> String {
        let mut guard = self.lock();
        let s = &mut *guard;
        sync(s, &self.links);
        if s.job.is_some() && s.stored.elapsed() > Duration::from_secs(3) {
            persist(s);
        }
        let entries: Vec<_> = s.store.entries.iter().rev().map(|e| {
            let (state, why) = match &e.status {
                Status::Waiting => ("waiting", ""),
                Status::Active => ("active", ""),
                Status::Paused => ("paused", ""),
                Status::Failed(why) => ("failed", why.as_str()),
                Status::Cancelled => ("cancelled", ""),
                Status::Done => ("done", ""),
            };
            json!({"id": e.id, "name": e.name, "state": state, "why": if why.is_empty() { String::new() } else { plain(why) }, "got": e.got, "total": e.total, "done": e.done,
                "path": e.path, "when": e.when})
        }).collect();
        let links: Vec<_> = self.links.iter().enumerate().map(|(i, l)| {
            let bytes = l.bytes.load(Relaxed);
            let share = s.job.as_ref().map_or(0, |j| bytes - j.before[i]);
            json!({"bytes": bytes, "share": share, "online": l.is_online()})
        }).collect();
        json!({
            "dark": s.store.dark,
            "mbps": s.store.mbps,
            "links": links,
            "job": s.job.as_ref().map(|j| json!({"id": j.id, "stopping": j.stop.is_some()})),
            "message": s.message.as_ref().map(|(bad, text)| json!({"bad": bad, "text": text})),
            "testing": s.testing,
            "tested": s.tested,
            "entries": entries,
        })
        .to_string()
    }
}

fn is_link(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Copies the running download's progress into the list.
fn sync(s: &mut State, links: &[Arc<Link>]) {
    let Some(j) = &s.job else { return };
    let Some(e) = s.store.get(j.id) else { return };
    let name = j.progress.name.lock().unwrap();
    if !name.is_empty() {
        e.name = name.clone();
    }
    let total = j.progress.total.load(Relaxed);
    let done = j.progress.done.load(Relaxed);
    if total > 0 || done > 0 {
        (e.total, e.done) = (total, done);
        // The first link is Wi-Fi and the second is mobile data.
        let new = |i: usize| links.get(i).map_or(0, |l| l.kept.load(Relaxed) - j.kept[i]);
        e.got = j.begun.map(|b| [b[0] + new(1), b[1] + new(0), 0]);
    }
    if let Some(saved) = j.progress.saved.lock().unwrap().as_ref() {
        e.saved = Some(saved.clone());
    }
}

fn persist(s: &mut State) {
    s.stored = Instant::now();
    if let Err(e) = s.store.save() {
        s.message = Some((true, format!("Could not save the download list: {e}")));
    }
}

fn drop_partial(e: &mut Entry) {
    if let Some(saved) = e.saved.take() {
        saved.discard();
    }
    if e.status != Status::Done {
        e.done = 0;
        e.got = None;
        e.set(Status::Cancelled);
    }
}
