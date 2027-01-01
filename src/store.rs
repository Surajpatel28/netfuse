//! Settings and the download list, kept in one small file for this user.
use crate::download::Saved;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const KEEP: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Status {
    Waiting,
    Active,
    Paused,
    Failed(String),
    Cancelled,
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// Emptied once finished: signed links work like passwords.
    pub url: String,
    pub name: String,
    pub dir: PathBuf,
    pub status: Status,
    pub total: u64,
    pub done: u64,
    pub saved: Option<Saved>,
    pub path: Option<PathBuf>,
    /// Unix time of the last change of status.
    pub when: u64,
    /// Bytes of this file from the phone, Wi-Fi and anything else. `None` for
    /// files begun before this was recorded.
    #[serde(default)]
    pub got: Option<Got>,
}

pub type Got = [u64; 3];

impl Entry {
    pub fn set(&mut self, status: Status) {
        self.status = status;
        self.when = now();
    }

    /// Where the bytes already on disk came from, to go on counting from.
    pub fn begun(&self) -> Option<Got> {
        let have = self.saved.as_ref().map_or(0, Saved::done);
        if have == 0 {
            return Some([0; 3]);
        }
        let got = self.got?;
        let sum: u64 = got.iter().sum();
        if sum == 0 {
            return None;
        }
        // After a crash the last moments are fetched again, so count them once.
        let fit = |n: u64| (n as u128 * have as u128 / sum as u128) as u64;
        let (phone, wifi) = (fit(got[0]), fit(got[1]));
        Some(if got[2] > 0 { [phone, wifi, have - phone - wifi] } else { [phone, have - phone, 0] })
    }

    pub fn finished(&self) -> bool {
        matches!(self.status, Status::Done | Status::Cancelled)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub dark: bool,
    /// Show speeds in megabits (Mbps) instead of megabytes (MB/s).
    pub mbps: bool,
    pub dir: Option<PathBuf>,
    pub entries: Vec<Entry>,
    #[serde(skip)]
    file: PathBuf,
}

impl Store {
    pub fn load(file: PathBuf) -> Self {
        let text = std::fs::read(&file);
        let mut store: Store = match text.as_ref().map(|t| serde_json::from_slice(t)) {
            Ok(Ok(store)) => store,
            Ok(Err(_)) => {
                // Unreadable: set it aside instead of overwriting it.
                let _ = std::fs::rename(&file, file.with_extension("broken.json"));
                Store::default()
            }
            Err(_) => Store::default(),
        };
        store.file = file;
        for e in &mut store.entries {
            // Never start using data on launch without being asked.
            if matches!(e.status, Status::Active | Status::Waiting) {
                e.status = Status::Paused;
            }
        }
        store
    }

    /// Writes a new file and swaps it in, so a crash cannot leave half a file.
    pub fn save(&mut self) -> std::io::Result<()> {
        while self.entries.len() > KEEP {
            let Some(i) = self.entries.iter().position(Entry::finished) else { break };
            self.entries.remove(i);
        }
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = self.file.with_extension("new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, &self.file)
    }

    pub fn add(&mut self, url: String, dir: &Path) -> u64 {
        let id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.entries.push(Entry {
            id,
            name: rough_name(&url),
            url,
            dir: dir.into(),
            status: Status::Waiting,
            total: 0,
            done: 0,
            saved: None,
            path: None,
            when: now(),
            got: None,
        });
        id
    }

    pub fn get(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }
}

/// Brings settings and downloads along from when the app was called NetFuse.
/// The old file stays, and nothing newer is ever replaced.
pub fn adopt(old: &Path, new: &Path) {
    if new.exists() || !old.exists() {
        return;
    }
    if let Some(dir) = new.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Copied beside it first, so a crash can't leave half a file.
    let part = new.with_extension("new");
    if std::fs::copy(old, &part).is_ok() {
        let _ = std::fs::rename(part, new);
    }
}

/// Shown until the server gives the real name. Leaves out the private query.
fn rough_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if last.is_empty() { "Download".into() } else { last.chars().take(80).collect() }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A speed in bytes per second as a number and its unit.
pub fn speed(bytes: f64, mbps: bool) -> (String, &'static str) {
    let (n, unit) = if mbps { (bytes * 8e-6, "Mbps") } else { (bytes / 1e6, "MB/s") };
    // Megabytes are small numbers, so slow links need the extra digit.
    let digits = if !mbps && n >= 0.005 && n < 9.995 { 2 } else { 1 };
    (format!("{n:.digits$}"), unit)
}

/// An error in words that say what to do about it.
pub fn plain(why: &str) -> String {
    let has = |list: &[&str]| list.iter().any(|w| why.contains(w));
    if has(&["expired"]) {
        "The link has expired or was refused".into()
    } else if has(&["no internet connection"]) {
        "No connection was on".into()
    } else if has(&["could not write", "denied", "not enough space", "No space"]) {
        "The file could not be saved. Check the folder and free space".into()
    } else if has(&["server error", "answered with error"]) {
        "The server had a problem. Try again later".into()
    } else if has(&["every connection failed", "closed before"]) {
        "The connection was lost".into()
    } else if has(&["no connection worked", "host is known", "resolve", "No address", "refused", "timed out", "unreachable", "did not properly respond"]) {
        "The server could not be reached".into()
    } else {
        let mut c = why.chars();
        c.next().map_or("Something went wrong".into(), |f| f.to_uppercase().chain(c).collect())
    }
}

pub fn ago(when: u64) -> String {
    let plural = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match now().saturating_sub(when) {
        0..=59 => "just now".into(),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s @ 3600..=86_399 => plural(s / 3600, "hour"),
        s => plural(s / 86_400, "day"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speeds_in_both_units() {
        let show = |b, m| { let (n, u) = speed(b, m); format!("{n} {u}") };
        assert_eq!(show(5_437_500.0, true), "43.5 Mbps");
        assert_eq!(show(5_437_500.0, false), "5.44 MB/s");
        assert_eq!(show(12_500_000.0, false), "12.5 MB/s");
        assert_eq!(show(0.0, false), "0.0 MB/s");
    }

    #[test]
    fn shares_match_what_was_saved() {
        let mut s = Store::default();
        let id = s.add("https://x.com/a".into(), Path::new("d"));
        let e = s.get(id).unwrap();
        assert_eq!(e.begun(), Some([0; 3]));
        let saved = r#"{"part":"a.part","name":"a","total":1000,"etag":null,"left":[[500,1000]]}"#;
        e.saved = Some(serde_json::from_str(saved).unwrap());
        assert_eq!(e.begun(), None, "an older download stays unknown");
        e.got = Some([300, 200, 0]);
        assert_eq!(e.begun(), Some([300, 200, 0]));
        e.got = Some([450, 150, 0]);
        assert_eq!(e.begun(), Some([375, 125, 0]));
    }

    #[test]
    fn brings_old_settings_along_once() {
        let dir = std::env::temp_dir().join(format!("downdelta-adopt-{}", std::process::id()));
        let (old, new) = (dir.join("a").join("state.json"), dir.join("b").join("state.json"));
        adopt(&old, &new);
        assert!(!new.exists(), "nothing to bring");
        let mut s = Store::load(old.clone());
        s.dark = true;
        s.save().unwrap();
        adopt(&old, &new);
        let mut s = Store::load(new.clone());
        assert!(s.dark && old.exists());
        s.dark = false;
        s.save().unwrap();
        adopt(&old, &new);
        assert!(!Store::load(new).dark, "newer settings stay");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn survives_restart_without_auto_starting() {
        let dir = std::env::temp_dir().join(format!("downdelta-store-{}", std::process::id()));
        let file = dir.join("state.json");
        let mut s = Store::load(file.clone());
        s.dark = true;
        let id = s.add("https://x.com/a/film.mkv?secret=1".into(), Path::new("C:\\d"));
        assert_eq!(s.get(id).unwrap().name, "film.mkv");
        s.get(id).unwrap().set(Status::Active);
        s.save().unwrap();
        let mut s = Store::load(file.clone());
        assert!(s.dark && s.get(id).unwrap().status == Status::Paused);
        std::fs::write(&file, "{ nonsense").unwrap();
        assert!(Store::load(file).entries.is_empty());
        assert!(dir.join("state.broken.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
