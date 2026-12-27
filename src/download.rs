//! Downloads one file over several links at once.
//!
//! The file is cut into chunks. Each link runs several connections that take
//! chunks from a shared queue, so a faster link simply does more of the work.
//! When the queue runs dry, idle connections steal the tail of whichever chunk
//! has most left, so a slow link never holds up the finish.
use crate::http::{err, get_following, Chunked, Conn, Head};
use crate::links::Link;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

const BUF: usize = 256 * 1024;
const MIN_STEAL: u64 = 256 * 1024;
const STALL: Duration = Duration::from_secs(3);
const SAVE_EVERY: Duration = Duration::from_secs(2);
const MAX_FAILURES: u32 = 6;

#[derive(Default)]
pub struct Progress {
    /// 0 while unknown.
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
    /// False when the server only allows one connection.
    pub combined: AtomicBool,
    pub name: Mutex<String>,
    /// What is needed to continue later. Refreshed every two seconds, and only
    /// after the data it describes has reached the disk.
    pub saved: Mutex<Option<Saved>>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    pub part: PathBuf,
    pub name: String,
    pub total: u64,
    etag: Option<(String, String)>, // (host, etag)
    /// Byte ranges still missing from `part`.
    pub left: Vec<(u64, u64)>,
}

impl Saved {
    pub fn done(&self) -> u64 {
        self.total - self.left.iter().map(|(a, b)| b - a).sum::<u64>()
    }

    /// Deletes the unfinished file.
    pub fn discard(&self) {
        if self.part.extension().is_some_and(|e| e == "part") {
            let _ = std::fs::remove_file(&self.part);
        }
    }
}

struct Span {
    pos: u64,
    /// Everything before this is in the file; `pos` may run ahead of it.
    written: u64,
    end: u64,
    touched: Instant,
}

type Shared = Arc<Mutex<Span>>;

struct Job {
    url: Url,
    total: u64,
    etag: Option<(String, String)>, // (host, etag)
    queue: Mutex<VecDeque<(u64, u64)>>,
    running: Mutex<Vec<Shared>>,
    file: File,
    progress: Arc<Progress>,
    fatal: Mutex<Option<io::Error>>,
    last_error: Mutex<Option<String>>,
    /// Threads still downloading, and how many of those wait for a lost link.
    working: AtomicUsize,
    waiting: AtomicUsize,
    /// Some thread gave up, so waiting for a lost link may be pointless.
    gave_up: AtomicBool,
}

impl Job {
    fn finished(&self) -> bool {
        self.progress.done.load(Relaxed) >= self.total
    }

    fn stopped(&self) -> bool {
        self.finished() || self.progress.cancel.load(Relaxed) || self.fatal.lock().unwrap().is_some()
    }

    fn take(&self) -> Option<Shared> {
        // Lock order is always running -> queue -> span.
        let mut running = self.running.lock().unwrap();
        let (pos, end) = self.queue.lock().unwrap().pop_front().or_else(|| steal(&running))?;
        let span = Arc::new(Mutex::new(Span { pos, written: pos, end, touched: Instant::now() }));
        running.push(span.clone());
        Some(span)
    }

    /// Retires a span and returns any unfinished part to the queue.
    fn release(&self, span: &Shared) {
        let mut running = self.running.lock().unwrap();
        running.retain(|s| !Arc::ptr_eq(s, span));
        let s = span.lock().unwrap();
        if s.written < s.end {
            self.queue.lock().unwrap().push_front((s.written, s.end));
        }
    }

    /// Publishes what is still missing, once everything else is on disk.
    fn save(&self, template: &Saved) {
        let left = {
            let running = self.running.lock().unwrap();
            let mut left: Vec<_> = running.iter().map(|s| s.lock().unwrap()).map(|s| (s.written, s.end)).collect();
            left.extend(self.queue.lock().unwrap().iter().copied());
            left.retain(|(a, b)| a < b);
            left.sort_unstable();
            left
        };
        if self.file.sync_data().is_ok() {
            *self.progress.saved.lock().unwrap() = Some(Saved { left, ..template.clone() });
        }
    }
}

fn steal(running: &[Shared]) -> Option<(u64, u64)> {
    let mut best: Option<(u64, &Shared)> = None;
    for s in running {
        let g = s.lock().unwrap();
        let left = g.end - g.pos;
        let stalled = g.touched.elapsed() > STALL;
        if left > 0 && (left >= MIN_STEAL * 2 || stalled) && best.as_ref().is_none_or(|b| left > b.0) {
            best = Some((left, s));
        }
    }
    let mut g = best?.1.lock().unwrap();
    let left = g.end - g.pos;
    if left == 0 {
        return None;
    }
    let from = if g.touched.elapsed() > STALL { g.pos } else { g.pos + left / 2 };
    let end = std::mem::replace(&mut g.end, from);
    Some((from, end))
}

/// Downloads `url` into `dir` and returns the finished file's path. If it stops
/// early and `progress.saved` is set, pass that back in to continue.
pub fn download(url: &str, dir: &Path, links: &[Arc<Link>], per_link: usize, progress: Arc<Progress>, resume: Option<Saved>) -> io::Result<PathBuf> {
    let url = Url::parse(url.trim()).map_err(|e| err(format!("not a valid link: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(err("only http and https links are supported"));
    }
    let links: Vec<_> = links.iter().filter(|l| l.is_enabled()).cloned().collect();
    if !links.iter().any(|l| l.is_online()) {
        return Err(err("no internet connection is on"));
    }

    // Ask for one byte: a 206 reply proves the server allows split downloads.
    let mut probe = Err(err("no connection worked"));
    for link in links.iter().filter(|l| l.is_online()) {
        probe = get_following(link, &url, Some((0, 0))).map(|r| (r, link.clone()));
        if probe.is_ok() {
            break;
        }
    }
    let ((mut conn, mut head, final_url), link) = probe?;
    if head.status == 416 {
        // Some servers answer this for an empty file.
        (conn, head, _) = get_following(&link, &url, None)?;
    }
    if matches!(head.status, 401 | 403 | 410) {
        return Err(err(format!("the link has expired or was refused (error {})", head.status)));
    }
    if !matches!(head.status, 200 | 206) {
        return Err(err(format!("the server answered with error {}", head.status)));
    }

    let total = head.content_range().filter(|_| head.status == 206).map(|r| r.2);
    let etag = head.strong_etag().map(|e| (final_url.host_str().unwrap_or("").to_string(), e.to_string()));
    std::fs::create_dir_all(dir)?;
    let (part, name) = if let Some(old) = resume {
        let same_tag = !matches!((&old.etag, &etag), (Some(a), Some(b)) if a.0 == b.0 && a.1 != b.1);
        if total != Some(old.total) || !same_tag {
            return Err(err("this link leads to a different file, so the download can't continue"));
        }
        let file = OpenOptions::new().write(true).open(&old.part).map_err(|_| err("the unfinished file is missing"))?;
        if file.metadata()?.len() != old.total {
            return Err(err("the unfinished file is damaged"));
        }
        drop(conn);
        *progress.name.lock().unwrap() = old.name.clone();
        let saved = Saved { etag, ..old };
        let names = (saved.part.clone(), saved.name.clone());
        split(url, saved, file, &links, per_link.clamp(1, 32), &progress)?;
        names
    } else {
        let name = file_name(head.get("content-disposition"), &final_url);
        *progress.name.lock().unwrap() = name.clone();
        let (part, file) = create_part(dir, &name)?;
        let result = match total {
            Some(total) => {
                drop(conn);
                set_sparse(&file);
                file.set_len(total).and_then(|_| {
                    let saved = Saved { part: part.clone(), name: name.clone(), total, etag, left: vec![(0, total)] };
                    split(url, saved, file, &links, per_link.clamp(1, 32), &progress)
                })
            }
            None if head.status == 206 => Err(err("the server sent an unusable partial reply")),
            None => single(conn, &head, file, &link, &progress),
        };
        if let Err(e) = result {
            // Keep the partial file only if it can be continued.
            if progress.saved.lock().unwrap().is_none() {
                let _ = std::fs::remove_file(&part);
            }
            return Err(e);
        }
        (part, name)
    };
    // Mark as downloaded from the internet so Windows' safety checks still apply.
    #[cfg(windows)]
    {
        let mut zone = part.clone().into_os_string();
        zone.push(":Zone.Identifier");
        let _ = std::fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    finish(&part, dir, &name)
}

fn split(url: Url, saved: Saved, file: File, links: &[Arc<Link>], per_link: usize, progress: &Arc<Progress>) -> io::Result<()> {
    let total = saved.total;
    progress.total.store(total, Relaxed);
    progress.done.store(saved.done(), Relaxed);
    progress.combined.store(links.len() > 1, Relaxed);
    *progress.saved.lock().unwrap() = Some(saved.clone());
    let workers = (links.len() * per_link) as u64;
    let chunk = (total / (workers * 4).max(1)).clamp(1 << 20, 16 << 20);
    let mut queue = VecDeque::new();
    for &(mut from, to) in &saved.left {
        while from < to {
            let end = (from + chunk).min(to);
            queue.push_back((from, end));
            from = end;
        }
    }
    let job = Job {
        url,
        total,
        etag: saved.etag.clone(),
        queue: Mutex::new(queue),
        running: Mutex::new(vec![]),
        file,
        progress: progress.clone(),
        fatal: Mutex::new(None),
        last_error: Mutex::new(None),
        working: AtomicUsize::new(links.len() * per_link),
        waiting: AtomicUsize::new(0),
        gave_up: AtomicBool::new(false),
    };
    let alive: Vec<_> = links.iter().map(|_| AtomicUsize::new(per_link)).collect();
    std::thread::scope(|s| {
        for (link, alive) in links.iter().zip(&alive) {
            for _ in 0..per_link {
                s.spawn(|| {
                    worker(&job, link, alive);
                    job.working.fetch_sub(1, Relaxed);
                });
            }
        }
        s.spawn(|| {
            let mut next = Instant::now() + SAVE_EVERY;
            while job.working.load(Relaxed) > 0 && !job.stopped() {
                if Instant::now() >= next {
                    job.save(&saved);
                    next = Instant::now() + SAVE_EVERY;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    });
    job.save(&saved);
    if let Some(e) = job.fatal.lock().unwrap().take() {
        return Err(e);
    }
    if progress.cancel.load(Relaxed) {
        return Err(err("cancelled"));
    }
    if !job.finished() {
        let why = job.last_error.lock().unwrap().take().unwrap_or_default();
        return Err(err(format!("every connection failed: {why}")));
    }
    Ok(())
}

fn worker(job: &Job, link: &Link, alive: &AtomicUsize) {
    let mut conn: Option<(Conn, Url)> = None;
    let mut buf = vec![0u8; BUF];
    let mut failures = 0;
    while !job.stopped() {
        if !link.is_online() {
            (conn, failures) = (None, 0);
            job.waiting.fetch_add(1, Relaxed);
            while !link.is_online() && !job.stopped() {
                // Everyone else has given up on the server: this link won't help.
                if job.gave_up.load(Relaxed) && job.waiting.load(Relaxed) >= job.working.load(Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            job.waiting.fetch_sub(1, Relaxed);
            continue;
        }
        let Some(span) = job.take() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let start = span.lock().unwrap().pos;
        let result = fetch(job, link, &span, &mut conn, &mut buf);
        let advanced = span.lock().unwrap().pos > start;
        job.release(&span);
        if advanced {
            failures = 0;
        }
        if let Err(e) = result {
            conn = None;
            if !link.is_online() {
                continue;
            }
            *job.last_error.lock().unwrap() = Some(format!("{}: {e}", link.name));
            failures += 1;
            if failures >= MAX_FAILURES {
                job.gave_up.store(true, Relaxed);
                break;
            }
            // The server may be limiting connections. Drop this one if the link has others.
            let refused = e.kind() == io::ErrorKind::PermissionDenied;
            if refused && alive.try_update(Relaxed, Relaxed, |n| (n > 1).then(|| n - 1)).is_ok() {
                return;
            }
            let until = Instant::now() + Duration::from_millis(200 << failures.min(4));
            while Instant::now() < until && !job.stopped() {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn fetch(job: &Job, link: &Link, span: &Shared, conn: &mut Option<(Conn, Url)>, buf: &mut [u8]) -> io::Result<()> {
    let (start, asked) = {
        let s = span.lock().unwrap();
        (s.pos, s.end)
    };
    if start >= asked {
        return Ok(());
    }
    let range = Some((start, asked - 1));
    let (mut c, head, url) = match conn.take() {
        Some((mut c, url)) => match c.get(&url, range) {
            Ok(head) => (c, head, url),
            Err(_) => get_following(link, &job.url, range)?, // idle connection was closed
        },
        None => get_following(link, &job.url, range)?,
    };
    if matches!(head.status, 403 | 429 | 503) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("server error {}", head.status)));
    }
    if head.status != 206 || head.chunked() {
        return Err(err(format!("server error {}", head.status)));
    }
    if head.content_range() != Some((start, asked - 1, job.total)) {
        return Err(err("the server sent a different part than requested"));
    }
    if let (Some((host, want)), Some(got)) = (&job.etag, head.strong_etag()) {
        if url.host_str() == Some(host) && got != want {
            return Err(err("the file changed on the server"));
        }
    }

    let mut received = start;
    loop {
        if job.progress.cancel.load(Relaxed) {
            return Ok(());
        }
        if !link.is_online() {
            return Err(err("the connection was switched off"));
        }
        let want = ((asked - received) as usize).min(buf.len());
        let n = c.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        received += n as u64;
        link.bytes.fetch_add(n as u64, Relaxed);
        // Claim bytes under the lock: a thief may have shortened this span.
        let (at, keep, over) = {
            let mut s = span.lock().unwrap();
            let keep = (n as u64).min(s.end - s.pos);
            let at = s.pos;
            s.pos += keep;
            s.touched = Instant::now();
            (at, keep as usize, s.pos >= s.end)
        };
        if let Err(e) = write_at(&job.file, &buf[..keep], at) {
            job.fatal.lock().unwrap().get_or_insert(err(format!("could not write the file: {e}")));
            return Ok(());
        }
        span.lock().unwrap().written = at + keep as u64;
        job.progress.done.fetch_add(keep as u64, Relaxed);
        link.kept.fetch_add(keep as u64, Relaxed);
        if over {
            // Reusable only if the whole reply was read.
            if received == asked && !head.closes() {
                *conn = Some((c, url));
            }
            return Ok(());
        }
    }
}

fn single(conn: Conn, head: &Head, mut file: File, link: &Link, progress: &Progress) -> io::Result<()> {
    let length: Option<u64> = head.get("content-length").and_then(|v| v.parse().ok()).filter(|_| !head.chunked());
    progress.total.store(length.unwrap_or(0), Relaxed);
    let mut body: Box<dyn Read> = match length {
        _ if head.chunked() => Box::new(Chunked::new(conn)),
        Some(n) => Box::new(conn.take(n)),
        None => Box::new(conn),
    };
    let mut buf = vec![0u8; BUF];
    let mut done = 0u64;
    loop {
        if progress.cancel.load(Relaxed) {
            return Err(err("cancelled"));
        }
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        link.bytes.fetch_add(n as u64, Relaxed);
        progress.done.store(done, Relaxed);
        link.kept.fetch_add(n as u64, Relaxed);
    }
    match length {
        Some(n) if n != done => Err(err("the connection closed before the file was complete")),
        _ => Ok(()),
    }
}

fn write_at(file: &File, mut data: &[u8], mut at: u64) -> io::Result<()> {
    while !data.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(file, data, at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(file, data, at)?;
        match n {
            0 => return Err(io::ErrorKind::WriteZero.into()),
            n => {
                data = &data[n..];
                at += n as u64;
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_sparse(_: &File) {} // already the default

/// Without this NTFS zero-fills everything before an out-of-order write.
#[cfg(windows)]
fn set_sparse(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::{Ioctl::FSCTL_SET_SPARSE, IO::DeviceIoControl};
    let mut returned = 0;
    // Best effort: filesystems such as exFAT do not support it.
    unsafe {
        DeviceIoControl(
            file.as_raw_handle() as _,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        );
    }
}

fn numbered(name: &str, i: u32) -> String {
    match (i, name.rsplit_once('.')) {
        (0, _) => name.to_string(),
        (_, Some((stem, ext))) if !stem.is_empty() => format!("{stem} ({i}).{ext}"),
        _ => format!("{name} ({i})"),
    }
}

fn create_part(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    for i in 0..1000 {
        let path = dir.join(format!("{}.part", numbered(name, i)));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(err("too many files with this name"))
}

/// Renames the finished file without ever replacing an existing one.
fn finish(part: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    for i in 0..1000 {
        let path = dir.join(numbered(name, i));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {
                // The empty placeholder reserves the name; rename replaces it.
                std::fs::rename(part, &path)?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(err("too many files with this name"))
}

fn file_name(disposition: Option<&str>, url: &Url) -> String {
    let from_header = disposition.and_then(|d| {
        let params: Vec<_> = d.split(';').filter_map(|p| p.trim().split_once('=')).collect();
        let find = |key: &str| params.iter().find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().trim_matches('"'));
        find("filename*")
            .and_then(|v| v.splitn(3, '\'').nth(2))
            .map(percent_decode)
            .or_else(|| find("filename").map(String::from))
    });
    let raw = from_header.unwrap_or_else(|| percent_decode(url.path().rsplit('/').next().unwrap_or("")));
    sanitize(&raw)
}

/// The name comes from the server, so it must never escape the folder.
fn sanitize(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .take(150)
        .collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "download".into();
    }
    let stem = clean.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    if reserved { format!("_{clean}") } else { clean.into() }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        let u = Url::parse("https://x.com/a/my%20file.zip?x=1").unwrap();
        assert_eq!(file_name(None, &u), "my file.zip");
        assert_eq!(file_name(Some("attachment; filename=\"..\\..\\evil.exe\""), &u), "evil.exe");
        assert_eq!(file_name(Some("attachment; filename*=UTF-8''%2e%2e%2fa%3Ab.txt"), &u), "a_b.txt");
        assert_eq!(sanitize("nul.txt"), "_nul.txt");
        assert_eq!(sanitize(".."), "download");
        assert_eq!(numbered("a.zip", 2), "a (2).zip");
    }
}
