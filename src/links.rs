//! Finds active internet connections and opens sockets pinned to one of them.
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[cfg(windows)]
pub use windows::detect;

pub struct Link {
    pub name: String,
    pub description: String,
    pub ip: Ipv4Addr,
    /// Windows interface index; 0 means "bind by address only" (used by tests).
    pub if_index: u32,
    /// Android's handle for this network; 0 means it is not used.
    pub network: AtomicU64,
    pub enabled: AtomicBool,
    /// Set while the link is missing or switched off. Downloads carry on
    /// without it and pick it up again when it returns.
    pub offline: AtomicBool,
    /// Payload bytes DownDelta received through this link.
    pub bytes: AtomicU64,
    /// The part of `bytes` written into downloaded files, for showing shares.
    pub kept: AtomicU64,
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
            network: AtomicU64::new(0),
            enabled: AtomicBool::new(true),
            offline: AtomicBool::new(false),
            bytes: AtomicU64::new(0),
            kept: AtomicU64::new(0),
            active: AtomicUsize::new(0),
            peak: AtomicU64::new(0),
        })
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn is_online(&self) -> bool {
        !self.offline.load(Ordering::Relaxed)
    }

    /// Connects through this link, whatever the system's preferred route is.
    pub fn connect(&self, host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, format!("no address for {host}"));
        for addr in self.resolve(host, port)?.into_iter().take(4) {
            match self.connect_addr(addr, timeout) {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        #[cfg(target_os = "android")]
        if self.network.load(Ordering::Relaxed) != 0 {
            return android::resolve(self.network.load(Ordering::Relaxed), host, port);
        }
        Ok(resolve(host, port)?.into_iter().map(SocketAddr::V4).collect())
    }

    fn connect_addr(&self, addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
        let sock = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
        #[cfg(windows)]
        if self.if_index != 0 {
            windows::pin(&sock, self.if_index)?;
        }
        #[cfg(target_os = "android")]
        if self.network.load(Ordering::Relaxed) != 0 {
            android::pin(&sock, self.network.load(Ordering::Relaxed))?;
        }
        if !self.ip.is_unspecified() {
            sock.bind(&SocketAddr::from((self.ip, 0)).into())?;
        }
        sock.connect_timeout(&addr.into(), timeout)?;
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

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::*;

    pub fn pin(sock: &Socket, if_index: u32) -> io::Result<()> {
        // IP_UNICAST_IF takes the interface index in network byte order.
        let idx = if_index.to_be();
        let rc = unsafe {
            setsockopt(sock.as_raw_socket() as _, IPPROTO_IP, IP_UNICAST_IF, &idx as *const u32 as *const u8, 4)
        };
        if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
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
}

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use std::ffi::{c_char, c_int, CString};
    use std::net::{Ipv6Addr, SocketAddrV6};
    use std::os::fd::AsRawFd;

    #[link(name = "android")]
    extern "C" {
        fn android_setsocknetwork(network: u64, fd: c_int) -> c_int;
        fn android_getaddrinfofornetwork(
            network: u64,
            node: *const c_char,
            service: *const c_char,
            hints: *const libc::addrinfo,
            res: *mut *mut libc::addrinfo,
        ) -> c_int;
    }

    pub fn pin(sock: &Socket, network: u64) -> io::Result<()> {
        match unsafe { android_setsocknetwork(network, sock.as_raw_fd()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// Looks the name up on this network. IPv4 comes first, but mobile
    /// networks that only offer IPv6 work too.
    pub fn resolve(network: u64, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        let node = CString::new(host.trim_matches(['[', ']'])).map_err(io::Error::other)?;
        let mut list = std::ptr::null_mut();
        let mut out = vec![];
        // SAFETY: the list is only read before it is freed.
        unsafe {
            let mut hints: libc::addrinfo = std::mem::zeroed();
            hints.ai_socktype = libc::SOCK_STREAM;
            let rc = android_getaddrinfofornetwork(network, node.as_ptr(), std::ptr::null(), &hints, &mut list);
            if rc != 0 {
                return Err(io::Error::new(io::ErrorKind::NotFound, format!("could not find {host}")));
            }
            let mut p = list;
            while let Some(a) = p.as_ref() {
                p = a.ai_next;
                match a.ai_family {
                    libc::AF_INET => {
                        let v4 = &*(a.ai_addr as *const libc::sockaddr_in);
                        out.push(SocketAddr::from((Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr)), port)));
                    }
                    libc::AF_INET6 => {
                        let v6 = &*(a.ai_addr as *const libc::sockaddr_in6);
                        let ip = Ipv6Addr::from(v6.sin6_addr.s6_addr);
                        out.push(SocketAddr::V6(SocketAddrV6::new(ip, port, 0, v6.sin6_scope_id)));
                    }
                    _ => {}
                }
            }
            libc::freeaddrinfo(list);
        }
        // Keep at least one of each kind within the few that get tried.
        let (v4, v6): (Vec<_>, Vec<_>) = out.into_iter().partition(|a| a.is_ipv4());
        Ok(v4.into_iter().take(2).chain(v6.into_iter().take(2)).collect())
    }
}
