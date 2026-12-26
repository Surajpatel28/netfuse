//! Local HTTP and SOCKS5 proxy that spreads connections across links.
use crate::http::err;
use crate::links::{resolve, Link};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use url::Url;

pub type Links = Arc<RwLock<Vec<Arc<Link>>>>;
const CONNECT: Duration = Duration::from_secs(8);

pub struct Proxy {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    /// Listens on this computer only, so nobody else on the network can use it.
    pub fn start(port: u16, links: Links) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (measured, done) = (links.clone(), stop.clone());
        std::thread::spawn(move || measure(&measured, &done));
        std::thread::spawn(move || {
            for client in listener.incoming() {
                if flag.load(Relaxed) {
                    break;
                }
                let (Ok(client), links) = (client, links.clone()) else { continue };
                let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
                    let _ = serve(client, &links);
                });
            }
        });
        Ok(Self { port, stop })
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // Wake the accept loop so it can see the flag.
        let _ = TcpStream::connect(SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)));
    }
}

fn serve(mut client: TcpStream, links: &Links) -> io::Result<()> {
    client.set_nodelay(true)?;
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut first = [0u8; 1];
    client.read_exact(&mut first)?;
    if first[0] == 5 {
        socks(client, links)
    } else {
        http(client, first[0], links)
    }
}

/// Connects through the least busy link relative to its speed, else the next.
fn dial(host: &str, port: u16, links: &Links) -> io::Result<(TcpStream, Option<Active>)> {
    // Addresses on the local network are not reachable through every link.
    let addrs = resolve(host, port)?;
    let local = |ip: &Ipv4Addr| ip.is_private() || ip.is_loopback() || ip.is_link_local();
    if let Some(a) = addrs.iter().find(|a| local(a.ip())) {
        return Ok((TcpStream::connect_timeout(&SocketAddr::V4(*a), CONNECT)?, None));
    }
    let mut order: Vec<_> = links.read().unwrap().iter().filter(|l| l.is_enabled()).cloned().collect();
    order.sort_by(|a, b| load(a).total_cmp(&load(b)));
    let mut last = err("no internet connection is selected");
    for link in order {
        let active = Active::new(link.clone());
        match link.connect(host, port, CONNECT) {
            Ok(s) => return Ok((s, Some(active))),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Tracks each link's best recent speed, fading slowly so changes are noticed.
fn measure(links: &Links, stop: &AtomicBool) {
    let mut last: Vec<(Arc<Link>, u64)> = vec![];
    while !stop.load(Relaxed) {
        let now: Vec<_> = links.read().unwrap().iter().map(|l| (l.clone(), l.bytes.load(Relaxed))).collect();
        for (link, bytes) in &now {
            if let Some((_, before)) = last.iter().find(|(l, _)| Arc::ptr_eq(l, link)) {
                let faded = link.peak.load(Relaxed) / 100 * 98;
                link.peak.store(faded.max(bytes - before), Relaxed);
            }
        }
        last = now;
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn load(link: &Link) -> f64 {
    // The 1 MB/s floor lets an unmeasured link receive traffic.
    (link.active.load(Relaxed) + 1) as f64 / link.peak.load(Relaxed).max(1_000_000) as f64
}

struct Active(Arc<Link>);

impl Active {
    fn new(link: Arc<Link>) -> Self {
        link.active.fetch_add(1, Relaxed);
        Self(link)
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Relaxed);
    }
}

fn socks(mut c: TcpStream, links: &Links) -> io::Result<()> {
    let mut n = [0u8; 1];
    c.read_exact(&mut n)?;
    let mut methods = vec![0u8; n[0] as usize];
    c.read_exact(&mut methods)?;
    if !methods.contains(&0) {
        return c.write_all(&[5, 0xff]);
    }
    c.write_all(&[5, 0])?;
    let mut h = [0u8; 4];
    c.read_exact(&mut h)?;
    let reply = |code: u8| [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
    if h[0] != 5 || h[1] != 1 {
        return c.write_all(&reply(7));
    }
    let host = match h[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a)?;
            Ipv4Addr::from(a).to_string()
        }
        3 => {
            c.read_exact(&mut n)?;
            let mut d = vec![0u8; n[0] as usize];
            c.read_exact(&mut d)?;
            String::from_utf8(d).map_err(io::Error::other)?
        }
        _ => return c.write_all(&reply(8)), // IPv6
    };
    let mut port = [0u8; 2];
    c.read_exact(&mut port)?;
    match dial(&host, u16::from_be_bytes(port), links) {
        Ok((server, active)) => {
            c.write_all(&reply(0))?;
            splice(c, server, active)
        }
        Err(_) => c.write_all(&reply(5)),
    }
}

fn http(mut c: TcpStream, first: u8, links: &Links) -> io::Result<()> {
    let mut data = vec![first];
    let mut tmp = [0u8; 8192];
    let end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if data.len() > 64 * 1024 {
            return Err(err("request header too large"));
        }
        match c.read(&mut tmp)? {
            0 => return Ok(()),
            n => data.extend_from_slice(&tmp[..n]),
        }
    };
    let body = data.split_off(end);
    let bad = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    let down = b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    // Headers may hold non-UTF-8 bytes; latin-1 keeps each byte intact.
    let text: String = data.iter().map(|&b| b as char).collect();
    let mut lines = text.trim_end_matches("\r\n").split("\r\n");
    let parts: Vec<_> = lines.next().unwrap_or("").split(' ').collect();
    let [method, target, _] = parts[..] else { return c.write_all(bad) };

    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, Ok(port))) = target.rsplit_once(':').map(|(h, p)| (h, p.parse())) else {
            return c.write_all(bad);
        };
        return match dial(host, port, links) {
            Ok((mut server, active)) => {
                c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                server.write_all(&body)?;
                splice(c, server, active)
            }
            Err(_) => c.write_all(down),
        };
    }

    // Plain http:// request. Only absolute addresses are proxied.
    let Some(url) = Url::parse(target).ok().filter(|u| u.scheme() == "http") else {
        return c.write_all(bad);
    };
    let host = url.host_str().unwrap_or("");
    let query = url.query().map_or(String::new(), |q| format!("?{q}"));
    let mut out = format!("{method} {}{query} HTTP/1.1\r\n", url.path());
    let upgrade = text.to_ascii_lowercase().contains("\r\nupgrade:");
    for line in lines {
        let key = line.split(':').next().unwrap_or("").to_ascii_lowercase();
        if key == "proxy-connection" || key == "proxy-authorization" || (key == "connection" && !upgrade) {
            continue;
        }
        out += line;
        out += "\r\n";
    }
    if !upgrade {
        // One request per connection, so later ones are routed afresh.
        out += "Connection: close\r\n";
    }
    out += "\r\n";
    match dial(host, url.port().unwrap_or(80), links) {
        Ok((mut server, active)) => {
            server.write_all(&out.chars().map(|ch| ch as u8).collect::<Vec<_>>())?;
            server.write_all(&body)?;
            splice(c, server, active)
        }
        Err(_) => c.write_all(down),
    }
}

/// Copies both directions until each side is finished.
fn splice(client: TcpStream, server: TcpStream, active: Option<Active>) -> io::Result<()> {
    client.set_read_timeout(None)?;
    let (mut up_from, mut up_to) = (client.try_clone()?, server.try_clone()?);
    let up = std::thread::Builder::new().stack_size(128 * 1024).spawn(move || {
        let ok = pump(&mut up_from, &mut up_to, None, 16 * 1024);
        // A clean end is a half-close; an error ends the whole connection.
        let _ = up_to.shutdown(if ok { Shutdown::Write } else { Shutdown::Both });
    })?;
    let (mut from, mut to) = (server, client);
    pump(&mut from, &mut to, active.as_ref().map(|a| &*a.0), 128 * 1024);
    let _ = to.shutdown(Shutdown::Both);
    let _ = from.shutdown(Shutdown::Both);
    let _ = up.join();
    Ok(())
}

fn pump(from: &mut TcpStream, to: &mut TcpStream, count: Option<&Link>, size: usize) -> bool {
    let mut buf = vec![0u8; size];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) => {
                if let Some(link) = count {
                    link.bytes.fetch_add(n as u64, Relaxed);
                }
                if to.write_all(&buf[..n]).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}
