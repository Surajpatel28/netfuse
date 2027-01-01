//! Simulates two internet connections on this computer. Loopback addresses
//! 127.0.0.x act as links; the server limits the speed of each one separately.
use downdelta::download::{download, Progress};
use downdelta::links::Link;
use downdelta::mobile::Manager;
use downdelta::proxy::Proxy;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Ranges,
    NoRanges,
    /// The second link stops working after 1 MB.
    DropsB,
}

/// Shares one speed limit between all connections of a link.
struct Limit {
    rate: f64,
    next: Mutex<Instant>,
    sent: AtomicU64,
}

impl Limit {
    fn wait(&self, n: usize) {
        let until = {
            let mut next = self.next.lock().unwrap();
            *next = (*next).max(Instant::now()) + Duration::from_secs_f64(n as f64 / self.rate);
            *next
        };
        std::thread::sleep(until.saturating_duration_since(Instant::now()));
        self.sent.fetch_add(n as u64, Relaxed);
    }
}

fn data(len: usize) -> Arc<Vec<u8>> {
    let mut x = 0x9E3779B97F4A7C15u64;
    Arc::new((0..len).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect())
}

fn serve(body: Arc<Vec<u8>>, mode: Mode, rates: &[(Ipv4Addr, f64)]) -> String {
    let limits: Arc<HashMap<IpAddr, Limit>> = Arc::new(
        rates.iter().map(|(ip, mb)| (IpAddr::V4(*ip), Limit { rate: mb * 1e6, next: Mutex::new(Instant::now()), sent: AtomicU64::new(0) })).collect(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let (body, limits) = (body.clone(), limits.clone());
            std::thread::spawn(move || handle(s, &body, mode, &limits));
        }
    });
    url
}

fn handle(mut s: TcpStream, body: &[u8], mode: Mode, limits: &HashMap<IpAddr, Limit>) -> Option<()> {
    let ip = s.peer_addr().ok()?.ip();
    let limit = limits.get(&ip)?;
    loop {
        let mut req = vec![];
        let mut b = [0u8; 1];
        while !req.ends_with(b"\r\n\r\n") {
            if s.read(&mut b).ok()? == 0 {
                return None;
            }
            req.push(b[0]);
        }
        let req = String::from_utf8(req).ok()?;
        let range = req.lines().find_map(|l| l.strip_prefix("Range: bytes=")).filter(|_| mode != Mode::NoRanges);
        let (from, to) = match range {
            Some(r) => {
                let (a, z) = r.split_once('-')?;
                let (a, z): (usize, usize) = (a.parse().ok()?, z.parse().ok()?);
                write!(s, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{z}/{}\r\nContent-Length: {}\r\n\r\n", body.len(), z - a + 1).ok()?;
                (a, z + 1)
            }
            None => {
                write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).ok()?;
                (0, body.len())
            }
        };
        for piece in body[from..to].chunks(16 * 1024) {
            if mode == Mode::DropsB && ip == IpAddr::V4(B) && limit.sent.load(Relaxed) > 1_000_000 {
                return None;
            }
            limit.wait(piece.len());
            s.write_all(piece).ok()?;
        }
    }
}

const A: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
const B: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 3);

fn run(name: &str, url: &str, body: &[u8], links: &[Arc<Link>]) -> f64 {
    let dir: PathBuf = std::env::temp_dir().join(format!("downdelta-test-{}-{name}", std::process::id()));
    let start = Instant::now();
    let path = download(url, &dir, links, 4, Arc::new(Progress::default()), None).unwrap();
    let secs = start.elapsed().as_secs_f64();
    assert!(std::fs::read(&path).unwrap() == body, "file contents differ");
    std::fs::remove_dir_all(&dir).unwrap();
    secs
}

#[test]
fn two_links_add_up() {
    let body = data(24_000_000);
    let url = serve(body.clone(), Mode::Ranges, &[(A, 5.0), (B, 3.0)]);
    let (a, b) = (Link::new("A", "", A, 0), Link::new("B", "", B, 0));
    let one = run("one", &url, &body, &[a.clone()]);
    let both = run("both", &url, &body, &[a, b]);
    println!("A alone {:.2} MB/s, A+B {:.2} MB/s (ideal 5.00 and 8.00)", 24.0 / one, 24.0 / both);
    assert!(one / both > 1.4, "combined was only {:.2}x faster", one / both);
}

#[test]
fn survives_losing_a_link() {
    let body = data(12_000_000);
    let url = serve(body.clone(), Mode::DropsB, &[(A, 6.0), (B, 3.0)]);
    run("drop", &url, &body, &[Link::new("A", "", A, 0), Link::new("B", "", B, 0)]);
}

#[test]
fn works_without_range_support() {
    let body = data(3_000_000);
    let url = serve(body.clone(), Mode::NoRanges, &[(A, 50.0), (B, 50.0)]);
    run("norange", &url, &body, &[Link::new("A", "", A, 0), Link::new("B", "", B, 0)]);
}

/// Raw engine speed with no limit worth mentioning.
#[test]
fn engine_throughput() {
    let body = data(400_000_000);
    let url = serve(body.clone(), Mode::Ranges, &[(A, 1e5), (B, 1e5)]);
    let secs = run("fast", &url, &body, &[Link::new("A", "", A, 0), Link::new("B", "", B, 0)]);
    println!("engine: {:.1} Gbps", 400.0 * 8.0 / 1000.0 / secs);
}

#[test]
fn proxy_forwards_http_and_socks() {
    let body = data(200_000);
    let port = {
        // Loopback targets are dialled directly, so the client is 127.0.0.1.
        let url = serve(body.clone(), Mode::Ranges, &[(Ipv4Addr::LOCALHOST, 100.0)]);
        url.split(':').nth(2).unwrap().split('/').next().unwrap().parse::<u16>().unwrap()
    };
    let proxy = Proxy::start(0, Arc::new(RwLock::new(vec![]))).unwrap();
    let connect = || {
        let s = TcpStream::connect(("127.0.0.1", proxy.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s
    };
    let fetch = |mut s: TcpStream, target: String| {
        write!(s, "GET {target} HTTP/1.1\r\nHost: x\r\nRange: bytes=0-199999\r\n\r\n").unwrap();
        let mut got = vec![];
        let mut buf = [0u8; 65536];
        while !got.ends_with(&body[199_000..]) {
            let n = s.read(&mut buf).unwrap();
            assert!(n > 0, "closed early");
            got.extend_from_slice(&buf[..n]);
        }
        assert!(got.ends_with(&body));
    };
    fetch(connect(), format!("http://127.0.0.1:{port}/f"));

    let mut s = connect();
    write!(s, "CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n").unwrap();
    let mut ok = [0u8; 39];
    s.read_exact(&mut ok).unwrap();
    assert!(ok.starts_with(b"HTTP/1.1 200") && ok.ends_with(b"\r\n\r\n"));
    fetch(s, "/f".into());

    let mut s = connect();
    s.write_all(&[5, 1, 0]).unwrap();
    s.read_exact(&mut ok[..2]).unwrap();
    s.write_all(&[5, 1, 0, 1, 127, 0, 0, 1]).unwrap();
    s.write_all(&port.to_be_bytes()).unwrap();
    s.read_exact(&mut ok[..10]).unwrap();
    assert_eq!(ok[1], 0);
    fetch(s, "/f".into());
}

/// Stops a download part-way, then continues from `pick`ed progress. Every byte
/// the saved state calls missing is overwritten first, as if never written.
fn stop_and_resume(name: &str, from_crash: bool) {
    let body = data(48_000_000);
    let url = serve(body.clone(), Mode::Ranges, &[(A, 4.0), (B, 2.0)]);
    let links = [Link::new("A", "", A, 0), Link::new("B", "", B, 0)];
    let dir = std::env::temp_dir().join(format!("downdelta-test-{}-{name}", std::process::id()));
    let progress = Arc::new(Progress::default());
    let job = {
        let (url, dir, links, progress) = (url.clone(), dir.clone(), links.clone(), progress.clone());
        std::thread::spawn(move || download(&url, &dir, &links, 4, progress, None))
    };
    // Saving waits for the disk, so allow for a slow one.
    let limit = Instant::now() + Duration::from_secs(30);
    let mid_run = loop {
        let saved = progress.saved.lock().unwrap().clone();
        if let Some(s) = saved.filter(|s| s.done() > 5_000_000) {
            break s;
        }
        assert!(Instant::now() < limit && !job.is_finished(), "no progress was saved in time");
        std::thread::sleep(Duration::from_millis(20));
    };
    progress.cancel.store(true, Relaxed);
    assert!(job.join().unwrap().is_err());
    let saved = if from_crash { mid_run } else { progress.saved.lock().unwrap().clone().unwrap() };
    assert!(saved.done() > 5_000_000 && saved.done() < 48_000_000, "saved {}", saved.done());
    {
        use std::os::windows::fs::FileExt;
        let f = std::fs::OpenOptions::new().write(true).open(&saved.part).unwrap();
        for (a, b) in &saved.left {
            f.seek_write(&vec![0xEE; (b - a) as usize], *a).unwrap();
        }
    }
    let before: u64 = links.iter().map(|l| l.bytes.load(Relaxed)).sum();
    let path = download(&url, &dir, &links, 4, Arc::new(Progress::default()), Some(saved.clone())).unwrap();
    let fetched = links.iter().map(|l| l.bytes.load(Relaxed)).sum::<u64>() - before;
    assert!(std::fs::read(&path).unwrap() == *body, "file contents differ");
    assert!(fetched < saved.total - saved.done() + 3_000_000, "downloaded too much again: {fetched}");
    assert!(!saved.part.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn resumes_after_pause() {
    stop_and_resume("pause", false);
}

#[test]
fn resumes_after_crash() {
    stop_and_resume("crash", true);
}

#[test]
fn refuses_to_resume_a_different_file() {
    let (one, two) = (data(8_000_000), data(9_000_000));
    let links = [Link::new("A", "", A, 0)];
    let dir = std::env::temp_dir().join(format!("downdelta-test-{}-other", std::process::id()));
    let progress = Arc::new(Progress::default());
    let url = serve(one, Mode::Ranges, &[(A, 4.0)]);
    let job = {
        let (dir, links, progress) = (dir.clone(), links.clone(), progress.clone());
        std::thread::spawn(move || download(&url, &dir, &links, 4, progress, None))
    };
    std::thread::sleep(Duration::from_millis(700));
    progress.cancel.store(true, Relaxed);
    assert!(job.join().unwrap().is_err());
    let saved = progress.saved.lock().unwrap().clone().unwrap();
    let other = serve(two, Mode::Ranges, &[(A, 50.0)]);
    let e = download(&other, &dir, &links, 4, Arc::new(Progress::default()), Some(saved.clone())).unwrap_err();
    assert!(e.to_string().contains("different file"), "{e}");
    assert!(saved.part.exists(), "a failed resume must keep the unfinished file");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The Android app's queue, on two simulated links.
struct Phone {
    m: Arc<Manager>,
    dir: PathBuf,
}

impl Phone {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("downdelta-phone-{}-{name}", std::process::id()));
        let m = Manager::new(vec![Link::new("Wi-Fi", "", A, 0), Link::new("Mobile data", "", B, 0)], dir.join("state.json"), dir.clone());
        Self { m, dir }
    }

    fn see(&self) -> serde_json::Value {
        serde_json::from_str(&self.m.snapshot()).unwrap()
    }

    fn done(&self) -> u64 {
        self.see()["entries"][0]["done"].as_u64().unwrap()
    }

    fn until(&self, what: &str, test: impl Fn(&serde_json::Value) -> bool) {
        let limit = Instant::now() + Duration::from_secs(40);
        while !test(&self.see()) {
            assert!(Instant::now() < limit, "never got to: {what}; {}", self.see());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn state(&self, want: &str) {
        self.until(want, |s| s["entries"][0]["state"] == want);
    }

    fn check(self, body: &[u8]) {
        self.state("done");
        let path = self.see()["entries"][0]["path"].as_str().unwrap().to_string();
        assert!(std::fs::read(path).unwrap() == body, "file contents differ");
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[test]
fn phone_pauses_and_resumes() {
    let body = data(24_000_000);
    let url = serve(body.clone(), Mode::Ranges, &[(A, 6.0), (B, 6.0)]);
    let p = Phone::new("pause");
    p.m.command(r#"{"op":"add","url":"not a link"}"#);
    assert!(p.see()["message"]["bad"] == true && p.see()["entries"][0].is_null());
    p.m.command(&format!(r#"{{"op":"add","url":"{url}"}}"#));
    p.until("some data", |s| s["entries"][0]["done"].as_u64() > Some(5_000_000));
    p.m.command(r#"{"op":"pause","id":1}"#);
    p.state("paused");
    let kept = p.done();
    assert!(kept > 4_000_000 && kept < 24_000_000, "kept {kept}");
    p.m.command(r#"{"op":"resume","id":1}"#);
    p.check(&body);
}

#[test]
fn phone_loses_and_regains_links() {
    let body = data(30_000_000);
    let url = serve(body.clone(), Mode::Ranges, &[(A, 5.0), (B, 5.0)]);
    let p = Phone::new("links");
    p.m.set_network(1, 0); // start on Wi-Fi only, and before even that is up
    p.m.set_network(0, 0);
    p.m.command(&format!(r#"{{"op":"add","url":"{url}"}}"#));
    std::thread::sleep(Duration::from_millis(500));
    p.m.set_network(0, 1);
    p.until("some data", |s| s["entries"][0]["done"].as_u64() > Some(3_000_000));
    let mobile = |p: &Phone| p.see()["links"][1]["bytes"].as_u64().unwrap();
    assert_eq!(mobile(&p), 0, "used mobile data while it was off");
    p.m.set_network(1, 1); // mobile joins part-way
    p.until("mobile helping", |s| s["links"][1]["bytes"].as_u64() > Some(2_000_000));
    p.m.set_network(1, 0); // and must stop at once when switched off
    std::thread::sleep(Duration::from_millis(400));
    let used = mobile(&p);
    p.m.set_network(0, 0); // no internet at all: wait rather than fail
    std::thread::sleep(Duration::from_millis(400));
    let stuck = p.done();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(p.done(), stuck);
    assert_eq!(p.see()["entries"][0]["state"], "active");
    p.m.set_network(0, 1);
    p.until("done", |s| s["entries"][0]["state"] == "done");
    assert_eq!(mobile(&p), used, "used mobile data after it was switched off");
    p.check(&body);
}

#[test]
fn phone_does_not_hang_when_the_server_dies() {
    // The only working link breaks for good while the other is switched off.
    let body = data(12_000_000);
    let url = serve(body, Mode::DropsB, &[(A, 6.0), (B, 6.0)]);
    let p = Phone::new("dies");
    p.m.set_network(0, 0);
    p.m.command(&format!(r#"{{"op":"add","url":"{url}"}}"#));
    p.state("failed");
    p.m.command(r#"{"op":"remove","id":1}"#);
    assert!(std::fs::read_dir(&p.dir).unwrap().flatten().all(|f| f.path().extension().unwrap() != "part"));
    std::fs::remove_dir_all(&p.dir).unwrap();
}
