use downdelta::{download, links, proxy::Proxy};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const HELP: &str = "downdelta-cli links\ndowndelta-cli speed\ndowndelta-cli get URL [FOLDER] [CONNECTIONS_PER_LINK] [ONLY_THIS_CONNECTION]\ndowndelta-cli proxy [PORT]";

fn main() {
    if let Err(e) = run() {
        eprintln!("\nError: {e}");
        std::process::exit(1);
    }
}

fn run() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let found = links::detect()?;
    for l in &found {
        println!("{:<16} {:<16} {}", l.name, l.ip.to_string(), l.description);
    }
    if found.len() < 2 {
        println!("({} connection active; two are needed to combine)", found.len());
    }
    match args.first().map(String::as_str) {
        Some("links") => Ok(()),
        Some("speed") => {
            let r = downdelta::speedtest::run(&found)?;
            for (name, mbps) in &r.links {
                println!("  {name:<16} {mbps:.1} Mbps");
            }
            println!("  Together {:.1} Mbps, used {:.1} MB", r.links.iter().map(|l| l.1).sum::<f64>(), r.used as f64 / 1e6);
            Ok(())
        }
        Some("get") if args.len() > 1 => {
            let dir = args.get(2).map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
            });
            let per_link = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(8);
            if let Some(only) = args.get(4) {
                for l in &found {
                    l.enabled.store(l.name.eq_ignore_ascii_case(only), Relaxed);
                }
            }
            let progress = Arc::new(download::Progress::default());
            let (p, ls, url) = (progress.clone(), found.clone(), args[1].clone());
            let start = Instant::now();
            let job = std::thread::spawn(move || download::download(&url, &dir, &ls, per_link, p, None));
            while !job.is_finished() {
                std::thread::sleep(Duration::from_millis(100));
                let done = progress.done.load(Relaxed) as f64;
                print!("\r{:.1} / {:.1} MB   ", done / 1e6, progress.total.load(Relaxed) as f64 / 1e6);
                let _ = std::io::stdout().flush();
            }
            let result = job.join().map_err(|_| std::io::Error::other("download thread crashed"))?;
            if let (Err(_), Some(saved)) = (&result, progress.saved.lock().unwrap().take()) {
                saved.discard(); // the command line has no resume
            }
            let path = result?;
            let secs = start.elapsed().as_secs_f64();
            println!("\nSaved {} in {secs:.1}s, {:.1} Mbps", path.display(), progress.done.load(Relaxed) as f64 * 8e-6 / secs);
            for l in &found {
                println!("  {:<16} {:.1} MB", l.name, l.bytes.load(Relaxed) as f64 / 1e6);
            }
            Ok(())
        }
        Some("proxy") => {
            let port = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(8088);
            let p = Proxy::start(port, Arc::new(RwLock::new(found)))?;
            println!("HTTP and SOCKS5 proxy on 127.0.0.1:{} (Ctrl+C to stop)", p.port);
            loop {
                std::thread::park();
            }
        }
        _ => {
            println!("\n{HELP}");
            Ok(())
        }
    }
}
