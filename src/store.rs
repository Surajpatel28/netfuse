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
}

impl Entry {
    pub fn set(&mut self, status: Status) {
        self.status = status;
        self.when = now();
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
        });
        id
    }

    pub fn get(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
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
    fn survives_restart_without_auto_starting() {
        let dir = std::env::temp_dir().join(format!("netfuse-store-{}", std::process::id()));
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
