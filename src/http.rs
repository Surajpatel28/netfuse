//! Minimal HTTP/1.1 client whose connections are pinned to a chosen link.
use crate::links::Link;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use url::Url;

pub const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 64 * 1024;

pub fn err(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

#[cfg(windows)]
type Tls = native_tls::TlsStream<TcpStream>;
#[cfg(not(windows))]
type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

#[cfg(windows)]
fn encrypt(host: &str, tcp: TcpStream) -> io::Result<Tls> {
    let tls = native_tls::TlsConnector::new().map_err(io::Error::other)?;
    tls.connect(host, tcp).map_err(|e| err(format!("TLS: {e}")))
}

#[cfg(not(windows))]
fn encrypt(host: &str, mut tcp: TcpStream) -> io::Result<Tls> {
    use std::sync::{Arc, LazyLock};
    static CONFIG: LazyLock<Arc<rustls::ClientConfig>> = LazyLock::new(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.into() };
        #[allow(deprecated)] // the suggested one needs a much heavier build
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(ring).with_safe_default_protocol_versions();
        Arc::new(config.expect("ring supports TLS 1.2 and 1.3").with_root_certificates(roots).with_no_client_auth())
    });
    let name = host.trim_matches(['[', ']']).to_string().try_into().map_err(|_| err("bad server name"))?;
    let mut tls = rustls::ClientConnection::new(CONFIG.clone(), name).map_err(io::Error::other)?;
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp).map_err(|e| err(format!("TLS: {e}")))?;
    }
    Ok(rustls::StreamOwned::new(tls, tcp))
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<Tls>),
}

pub struct Conn {
    stream: Stream,
    /// Bytes read past the response head.
    extra: Vec<u8>,
    extra_pos: usize,
}

#[derive(Debug)]
pub struct Head {
    pub status: u16,
    headers: Vec<(String, String)>,
}

impl Head {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Parses `Content-Range: bytes START-END/TOTAL`.
    pub fn content_range(&self) -> Option<(u64, u64, u64)> {
        let (range, total) = self.get("content-range")?.strip_prefix("bytes ")?.split_once('/')?;
        let (start, end) = range.split_once('-')?;
        Some((start.trim().parse().ok()?, end.trim().parse().ok()?, total.trim().parse().ok()?))
    }

    pub fn strong_etag(&self) -> Option<&str> {
        self.get("etag").filter(|e| !e.starts_with("W/"))
    }

    pub fn chunked(&self) -> bool {
        self.get("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }

    pub fn closes(&self) -> bool {
        self.get("connection").is_some_and(|v| v.eq_ignore_ascii_case("close"))
    }
}

impl Conn {
    pub fn open(link: &Link, url: &Url) -> io::Result<Self> {
        let host = url.host_str().ok_or_else(|| err("URL has no host"))?;
        let port = url.port_or_known_default().ok_or_else(|| err("URL has no port"))?;
        let tcp = link.connect(host, port, TIMEOUT)?;
        tcp.set_read_timeout(Some(TIMEOUT))?;
        tcp.set_write_timeout(Some(TIMEOUT))?;
        let stream = if url.scheme() == "https" {
            Stream::Tls(Box::new(encrypt(host, tcp)?))
        } else {
            Stream::Plain(tcp)
        };
        Ok(Self { stream, extra: vec![], extra_pos: 0 })
    }

    /// Sends a GET, optionally for an inclusive byte range, and reads the head.
    pub fn get(&mut self, url: &Url, range: Option<(u64, u64)>) -> io::Result<Head> {
        let host = url.host_str().unwrap_or_default();
        let host = url.port().map_or(host.to_string(), |p| format!("{host}:{p}"));
        let query = url.query().map_or(String::new(), |q| format!("?{q}"));
        let range = range.map_or(String::new(), |(a, b)| format!("Range: bytes={a}-{b}\r\n"));
        let req = format!(
            "GET {}{query} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: DownDelta/0.1\r\nAccept: */*\r\nAccept-Encoding: identity\r\n{range}\r\n",
            url.path()
        );
        match &mut self.stream {
            Stream::Plain(s) => s.write_all(req.as_bytes())?,
            Stream::Tls(s) => {
                s.write_all(req.as_bytes())?;
                s.flush()?
            }
        }
        self.read_head()
    }

    fn read_head(&mut self) -> io::Result<Head> {
        let mut data = self.extra.split_off(self.extra_pos);
        self.extra.clear();
        self.extra_pos = 0;
        let mut tmp = [0u8; 8192];
        let end = loop {
            if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            if data.len() > MAX_HEAD {
                return Err(err("response header too large"));
            }
            match self.read_raw(&mut tmp)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => data.extend_from_slice(&tmp[..n]),
            }
        };
        self.extra = data.split_off(end + 4);
        parse_head(&String::from_utf8_lossy(&data[..end]))
    }

    fn read_raw(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.stream {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = &self.extra[self.extra_pos..];
        if !left.is_empty() {
            let n = left.len().min(buf.len());
            buf[..n].copy_from_slice(&left[..n]);
            self.extra_pos += n;
            return Ok(n);
        }
        self.read_raw(buf)
    }
}

fn parse_head(text: &str) -> io::Result<Head> {
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .filter(|l| l.starts_with("HTTP/1."))
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| err("not an HTTP response"))?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Ok(Head { status, headers })
}

/// GETs `url` through `link`, following redirects. Each link follows them
/// itself because some CDNs lock the final address to the requester's IP.
pub fn get_following(link: &Link, url: &Url, range: Option<(u64, u64)>) -> io::Result<(Conn, Head, Url)> {
    let mut url = url.clone();
    for _ in 0..10 {
        let mut conn = Conn::open(link, &url)?;
        let head = conn.get(&url, range)?;
        if !matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            return Ok((conn, head, url));
        }
        let loc = head.get("location").ok_or_else(|| err("redirect without a location"))?;
        let next = url.join(loc).map_err(|e| err(format!("bad redirect: {e}")))?;
        if !matches!(next.scheme(), "http" | "https") {
            return Err(err("redirect to an unsupported address"));
        }
        if url.scheme() == "https" && next.scheme() == "http" {
            return Err(err("refused a redirect from https to insecure http"));
        }
        url = next;
    }
    Err(err("too many redirects"))
}

/// Decodes a chunked body.
pub struct Chunked<R> {
    inner: R,
    left: u64,
    first: bool,
    done: bool,
}

impl<R: Read> Chunked<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, left: 0, first: true, done: false }
    }

    fn line(&mut self) -> io::Result<String> {
        let mut line = vec![];
        let mut b = [0u8; 1];
        while self.inner.read(&mut b)? == 1 {
            match b[0] {
                b'\n' => return Ok(String::from_utf8_lossy(&line).trim().to_string()),
                _ if line.len() > 1024 => return Err(err("bad chunk header")),
                c => line.push(c),
            }
        }
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

impl<R: Read> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.first {
                self.line()?; // CRLF that ends the previous chunk
            }
            self.first = false;
            let line = self.line()?;
            let size = line.split(';').next().unwrap_or("").trim();
            self.left = u64::from_str_radix(size, 16).map_err(|_| err("bad chunk size"))?;
            if self.left == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let want = (buf.len() as u64).min(self.left) as usize;
        match self.inner.read(&mut buf[..want])? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            n => {
                self.left -= n as u64;
                Ok(n)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_head() {
        let h = parse_head("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-9/100\r\nETag: W/\"x\"").unwrap();
        assert_eq!(h.status, 206);
        assert_eq!(h.content_range(), Some((5, 9, 100)));
        assert_eq!(h.strong_etag(), None);
        assert!(parse_head("SSH-2.0-x").is_err());
    }

    #[test]
    fn decodes_chunks_and_detects_truncation() {
        let mut out = String::new();
        Chunked::new(&b"4\r\nWiki\r\n5;x=y\r\npedia\r\n0\r\n\r\n"[..]).read_to_string(&mut out).unwrap();
        assert_eq!(out, "Wikipedia");
        assert!(Chunked::new(&b"5\r\nab"[..]).read_to_string(&mut out).is_err());
    }
}
