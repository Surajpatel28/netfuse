//! Measures every link at the same moment: each one's speed and the total.
use crate::http::{err, get_following};
use crate::links::Link;
use std::io::{self, Read};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

const SOURCE: &str = "https://speed.cloudflare.com/__down?bytes=25000000";
/// Connections need a moment to reach full speed, so this part is not counted.
const WARM_UP: Duration = Duration::from_millis(1500);
const LENGTH: Duration = Duration::from_millis(6000);
/// Stops a very fast link from using too much mobile data.
const MAX_BYTES: u64 = 80_000_000;

pub struct Outcome {
    /// Link name and Mbps, in the order given.
    pub links: Vec<(String, f64)>,
    pub used: u64,
}

pub fn run(links: &[Arc<Link>]) -> io::Result<Outcome> {
    let url = Url::parse(SOURCE).map_err(io::Error::other)?;
    let start = Instant::now();
    let error = Mutex::new(None);
    let counts: Vec<_> = links.iter().map(|_| (AtomicU64::new(0), AtomicU64::new(0))).collect();
    std::thread::scope(|s| {
        for (link, (all, counted)) in links.iter().zip(&counts) {
            for _ in 0..4 {
                s.spawn(|| {
                    if let Err(e) = pull(link, &url, start, all, counted) {
                        *error.lock().unwrap() = Some(e);
                    }
                });
            }
        }
    });
    let used = counts.iter().map(|c| c.0.load(Relaxed)).sum();
    if used == 0 {
        return Err(error.into_inner().unwrap().unwrap_or_else(|| err("no data arrived")));
    }
    let secs = (LENGTH - WARM_UP).as_secs_f64();
    let links = links.iter().zip(&counts).map(|(l, c)| (l.name.clone(), c.1.load(Relaxed) as f64 * 8e-6 / secs)).collect();
    Ok(Outcome { links, used })
}

fn pull(link: &Link, url: &Url, start: Instant, all: &AtomicU64, counted: &AtomicU64) -> io::Result<()> {
    let mut buf = vec![0u8; 128 * 1024];
    while start.elapsed() < LENGTH {
        let (mut conn, head, _) = get_following(link, url, None)?;
        if head.status != 200 {
            return Err(err(format!("the test server answered with error {}", head.status)));
        }
        let mut left: u64 = head.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(25_000_000);
        while left > 0 {
            let n = conn.read(&mut buf)? as u64;
            let now = start.elapsed();
            if n == 0 {
                break;
            }
            left = left.saturating_sub(n);
            link.bytes.fetch_add(n, Relaxed);
            if now >= WARM_UP && now < LENGTH {
                counted.fetch_add(n, Relaxed);
            }
            if all.fetch_add(n, Relaxed) > MAX_BYTES || now >= LENGTH {
                return Ok(());
            }
        }
    }
    Ok(())
}
