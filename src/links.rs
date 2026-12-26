//! Finds active internet connections and opens sockets pinned to one of them.
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs};
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::Networking::WinSock::*;

pub struct Link {
    pub name: String,
    pub description: String,
    pub ip: Ipv4Addr,
    /// Windows interface index; 0 means "bind by address only" (used by tests).
    pub if_index: u32,
    pub enabled: AtomicBool,
    /// Payload bytes NetFuse received through this link.
    pub bytes: AtomicU64,
    /// Open proxy connections.
    pub active: AtomicUsize,
    /// Best recent throughput in bytes/s, used to weight the proxy.
    pub peak: AtomicU64,
}

impl Link {
    pub fn new(name: &str, description: &str, ip: Ipv4Addr, if_index: u32) -> Arc<Self> {
        Arc::new(Self {
            name: name.into(),
            description: description.into(),
            ip,
            if_index,
            enabled: AtomicBool::new(true),
            bytes: AtomicU64::new(0),
            active: AtomicUsize::new(0),
            peak: AtomicU64::new(0),
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Connects through this link, whatever Windows' preferred route is.
    pub fn connect(&self, host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, format!("no IPv4 address for {host}"));
        for addr in resolve(host, port)?.into_iter().take(3) {
            match self.connect_addr(addr, timeout) {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn connect_addr(&self, addr: SocketAddrV4, timeout: Duration) -> io::Result<TcpStream> {
        let sock = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        if self.if_index != 0 {
            // IP_UNICAST_IF takes the interface index in network byte order.
            let idx = self.if_index.to_be();
            let rc = unsafe {
                setsockopt(
                    sock.as_raw_socket() as _,
                    IPPROTO_IP,
                    IP_UNICAST_IF,
                    &idx as *const u32 as *const u8,
                    4,
                )
            };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        sock.bind(&SocketAddr::from((self.ip, 0)).into())?;
        sock.connect_timeout(&SocketAddr::V4(addr).into(), timeout)?;
        let stream: TcpStream = sock.into();
        stream.set_nodelay(true)?;
        Ok(stream)
    }
}

pub fn resolve(host: &str, port: u16) -> io::Result<Vec<SocketAddrV4>> {
    Ok((host, port)
        .to_socket_addrs()?
        .filter_map(|a| match a {
            SocketAddr::V4(v4) => Some(v4),
            _ => None,
        })
        .collect())
}

/// Every adapter that is up and has both an IPv4 address and an IPv4 gateway.
pub fn detect() -> io::Result<Vec<Arc<Link>>> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32 * 1024;
    let mut buf: Vec<u64>; // u64 keeps the structures 8-byte aligned
    let mut tries = 0;
    loop {
        buf = vec![0; (size as usize).div_ceil(8)];
        let rc = unsafe {
            GetAdaptersAddresses(AF_INET as u32, flags, std::ptr::null(), buf.as_mut_ptr().cast(), &mut size)
        };
        tries += 1;
        match rc {
            0 => break,
            111 if tries < 5 => continue, // ERROR_BUFFER_OVERFLOW: size was updated
            232 => return Ok(vec![]),     // ERROR_NO_DATA
            e => return Err(io::Error::from_raw_os_error(e as i32)),
        }
    }
    let mut out = vec![];
    let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    // SAFETY: the API filled `buf` with a linked list that lives as long as `buf`.
    unsafe {
        while let Some(a) = p.as_ref() {
            p = a.Next;
            if a.OperStatus != 1 || a.IfType == 24 {
                continue; // not up, or loopback
            }
            let has_gateway = {
                let mut g = a.FirstGatewayAddress;
                let mut found = false;
                while let Some(gw) = g.as_ref() {
                    found |= ipv4(&gw.Address).is_some_and(|ip| !ip.is_unspecified());
                    g = gw.Next;
                }
                found
            };
            let mut u = a.FirstUnicastAddress;
            let mut ip = None;
            while let Some(ua) = u.as_ref() {
                ip = ip.or(ipv4(&ua.Address).filter(|ip| !ip.is_link_local()));
                u = ua.Next;
            }
            if let (true, Some(ip)) = (has_gateway, ip) {
                out.push(Link::new(&wide(a.FriendlyName), &wide(a.Description), ip, a.Anonymous1.Anonymous.IfIndex));
            }
        }
    }
    Ok(out)
}

unsafe fn ipv4(sa: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    let p = sa.lpSockaddr;
    if p.is_null() || (*p).sa_family != AF_INET {
        return None;
    }
    let v4 = &*(p as *const SOCKADDR_IN);
    Some(Ipv4Addr::from(u32::from_be(v4.sin_addr.S_un.S_addr)))
}

unsafe fn wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
