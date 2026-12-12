//! docs/spec/runtime/host.yaml, Sockets, Apart

use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use bytes::BytesMut;
use mio::net::{TcpStream, UdpSocket};
use mio::{Interest, Registry, Token};

use super::{Addr, Down, Endpoint, Held, Link, MESSAGE, Socket, Told, mapped};

/// docs/spec/runtime/host.yaml, Apart
pub struct Resolve {
    pub host: String,
    pub port: u16,
    op: u64,
}

impl Resolve {
    /// docs/spec/runtime/host.yaml, Apart
    /// docs/spec/storage/end.md, Unwind
    #[must_use]
    pub fn run(&self) -> Resolved {
        let looked = catch_unwind(AssertUnwindSafe(|| {
            (self.host.as_str(), self.port)
                .to_socket_addrs()
                .map(Iterator::collect)
        }));
        Resolved {
            op: self.op,
            addrs: looked.unwrap_or_else(|_| Err(io::Error::other("the resolve panicked"))),
        }
    }
}

pub struct Resolved {
    op: u64,
    addrs: io::Result<Vec<SocketAddr>>,
}

/// docs/spec/runtime/host.yaml, Sockets
enum Stream {
    None,
    Unresolved {
        socket: u32,
        op: u64,
        asked: Option<Resolve>,
    },
    Dialed {
        socket: u32,
        stream: TcpStream,
        addr: SocketAddr,
        untried: Vec<SocketAddr>,
    },
    Open {
        socket: u32,
        stream: TcpStream,
    },
}

pub struct Net {
    endpoint: Endpoint,
    udp: UdpSocket,
    bound: SocketAddr,
    /// docs/spec/runtime/host.yaml, Sockets
    socket: Socket,
    stream: Stream,
    /// docs/spec/runtime/host.yaml, Sockets
    down: Option<Down>,
    resolves: u64,
    udp_token: Token,
    relay_token: Token,
    /// docs/spec/runtime/host.yaml, Sockets
    datagram: usize,
    datagrams: BytesMut,
    /// docs/spec/runtime/host.yaml, Sockets
    turned: usize,
    /// docs/spec/runtime/host.yaml, Sockets
    relay_in: BytesMut,
    udp_ready: bool,
    relay_ready: bool,
}

impl Net {
    /// docs/spec/runtime/host.yaml, Sockets
    pub fn open(
        registry: &Registry,
        base: Token,
        endpoint: Endpoint,
        bind: SocketAddr,
    ) -> io::Result<Self> {
        let udp = std::net::UdpSocket::bind(bind).or_else(|error| {
            if bind.ip() == IpAddr::V6(Ipv6Addr::UNSPECIFIED) {
                std::net::UdpSocket::bind(SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                    bind.port(),
                ))
            } else {
                Err(error)
            }
        })?;
        udp.set_nonblocking(true)?;
        let mut udp = UdpSocket::from_std(udp);
        registry.register(&mut udp, base, Interest::READABLE)?;
        let bound = udp.local_addr()?;
        let datagram = endpoint.largest_datagram();
        let mut net = Self {
            endpoint,
            udp,
            bound,
            socket: Socket::new(),
            stream: Stream::None,
            down: None,
            resolves: 0,
            udp_token: base,
            relay_token: Token(base.0 + 1),
            datagram,
            datagrams: BytesMut::new(),
            turned: 0,
            relay_in: BytesMut::new(),
            udp_ready: true,
            relay_ready: false,
        };
        let now = Instant::now();
        let local = net.local(&addresses());
        net.endpoint.network_changed(now, local);
        let mut told = Told::default();
        net.socket.network(&mut net.endpoint, true, &mut told);
        net.perform(registry, now, &told);
        Ok(net)
    }

    pub const fn endpoint(&mut self) -> &mut Endpoint {
        &mut self.endpoint
    }

    /// docs/spec/runtime/host.yaml, Sockets
    #[must_use]
    pub const fn bound(&self) -> SocketAddr {
        self.bound
    }

    /// docs/spec/runtime/host.yaml, Sockets
    #[must_use]
    pub const fn down(&self) -> Option<Down> {
        self.down
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub fn ready(&mut self, token: Token) -> bool {
        if token == self.udp_token {
            self.udp_ready = true;
        } else if token == self.relay_token {
            self.relay_ready = true;
        } else {
            return false;
        }
        true
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub const fn resolving(&mut self) -> Option<Resolve> {
        match &mut self.stream {
            Stream::Unresolved { asked, .. } => asked.take(),
            Stream::None | Stream::Dialed { .. } | Stream::Open { .. } => None,
        }
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub fn resolved(&mut self, registry: &Registry, now: Instant, resolved: Resolved) {
        let Stream::Unresolved { socket, op, .. } = self.stream else {
            return;
        };
        if op != resolved.op {
            return;
        }
        let mut untried = resolved.addrs.unwrap_or_default();
        untried.reverse();
        self.next(registry, now, socket, untried);
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub fn dial(&mut self, registry: &Registry, now: Instant, addr: &Addr) -> Option<Link> {
        let mut told = Told::default();
        let link = self.socket.dial(&mut self.endpoint, now, addr, &mut told);
        self.perform(registry, now, &told);
        link
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn perform(&mut self, registry: &Registry, now: Instant, told: &Told) {
        if let Some(down) = told.downs.last() {
            self.down = Some(*down);
        }
        if told.drop {
            self.release(registry);
        }
        let Some(dial) = &told.dial else {
            return;
        };
        let socket = dial.socket;
        self.release(registry);
        let Some(url) = self.endpoint.relay() else {
            return self
                .socket
                .closed(&mut self.endpoint, now, socket, &mut Told::default());
        };
        if let Ok(ip) = url.host.parse::<IpAddr>() {
            self.next(registry, now, socket, vec![SocketAddr::new(ip, url.port)]);
        } else {
            self.resolves = self.resolves.wrapping_add(1);
            self.stream = Stream::Unresolved {
                socket,
                op: self.resolves,
                asked: Some(Resolve {
                    host: url.host.clone(),
                    port: url.port,
                    op: self.resolves,
                }),
            };
        }
    }

    fn next(
        &mut self,
        registry: &Registry,
        now: Instant,
        socket: u32,
        mut untried: Vec<SocketAddr>,
    ) {
        while let Some(addr) = untried.pop() {
            if let Some(stream) = connect(registry, self.relay_token, addr) {
                self.stream = Stream::Dialed {
                    socket,
                    stream,
                    addr,
                    untried,
                };
                return;
            }
        }
        self.stream = Stream::None;
        self.socket
            .closed(&mut self.endpoint, now, socket, &mut Told::default());
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub fn network_changed(&mut self, registry: &Registry, now: Instant) {
        let addresses = addresses();
        let local = self.local(&addresses);
        self.endpoint.network_changed(now, local);
        let vanished = match &self.stream {
            Stream::Dialed { stream, .. } | Stream::Open { stream, .. } => {
                !addresses.is_empty()
                    && stream.local_addr().is_ok_and(|addr| {
                        let ip = addr.ip().to_canonical();
                        !ip.is_unspecified() && !addresses.contains(&ip)
                    })
            }
            Stream::None | Stream::Unresolved { .. } => false,
        };
        let mut told = Told::default();
        if vanished {
            self.down = Some(Down::Socket);
            self.socket.network(&mut self.endpoint, false, &mut told);
        }
        self.socket.network(&mut self.endpoint, true, &mut told);
        self.perform(registry, now, &told);
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn local(&self, addresses: &[IpAddr]) -> Vec<SocketAddr> {
        if !self.bound.ip().is_unspecified() {
            return vec![self.bound];
        }
        addresses
            .iter()
            .filter(|ip| {
                !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local())
                    && (self.bound.is_ipv6() || ip.is_ipv4())
            })
            .map(|ip| SocketAddr::new(*ip, self.bound.port()))
            .collect()
    }

    /// docs/spec/runtime/host.yaml, Sockets
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.socket.deadline(&self.endpoint)
    }

    /// docs/spec/runtime/host.yaml, Sockets
    pub fn turn(&mut self, registry: &Registry, now: Instant) -> bool {
        let mut told = Told::default();
        if self.udp_ready {
            self.read_udp(now);
        }
        if self.relay_ready {
            self.relay_ready = false;
            self.relay(registry, now, &mut told);
        }
        let udp = &self.udp;
        let v6 = self.bound.is_ipv6();
        let newly = self.socket.turn(
            &mut self.endpoint,
            now,
            &mut |to, bytes| {
                let to = if v6 { mapped(to) } else { to };
                if to.is_ipv4() != v6 {
                    #[expect(clippy::unused_result_ok, reason = "a datagram the socket refuses is a lost packet, which QUIC's loss recovery resends")]
                    udp.send_to(bytes, to).ok();
                }
            },
            &mut told,
        );
        self.perform(registry, now, &told);
        self.flush(registry, now);
        newly
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn read_udp(&mut self, now: Instant) {
        let mut read_now = 0;
        loop {
            if self.datagrams.capacity() < self.datagram {
                self.datagrams
                    .reserve(self.datagram + read_now.max(self.turned));
            }
            self.datagrams.resize(self.datagram, 0);
            match self.udp.recv_from(&mut self.datagrams) {
                Ok((read, from)) => {
                    read_now += read;
                    self.datagrams.truncate(read);
                    let datagram = self.datagrams.split();
                    self.endpoint.datagram(now, from, None, datagram);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.datagrams.clear();
                    self.udp_ready = false;
                    self.turned = self.turned.max(read_now);
                    return;
                }
            }
        }
    }

    fn relay(&mut self, registry: &Registry, now: Instant, told: &mut Told) {
        if let Stream::Dialed {
            socket,
            stream,
            addr,
            ..
        } = &mut self.stream
        {
            let (socket, addr) = (*socket, *addr);
            if !matches!(stream.take_error(), Ok(None)) {
                return self.failed(registry, now);
            }
            match stream.peer_addr() {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotConnected => return,
                Err(_) => return self.failed(registry, now),
            }
            let Stream::Dialed { stream, .. } = std::mem::replace(&mut self.stream, Stream::None)
            else {
                return;
            };
            self.stream = Stream::Open { socket, stream };
            self.socket
                .connected(&mut self.endpoint, now, socket, addr, told);
        }
        let Stream::Open { socket, stream } = &mut self.stream else {
            return;
        };
        let socket = *socket;
        let mut lost = None;
        while self.socket.held() == (Held::Open { socket }) {
            let had = self.relay_in.len();
            if self.relay_in.capacity() == had {
                self.relay_in.reserve(MESSAGE);
            }
            self.relay_in.resize(self.relay_in.capacity(), 0);
            match stream.read(&mut self.relay_in[had..]) {
                Ok(0) => {
                    self.relay_in.truncate(had);
                    lost = Some(Down::Closed);
                    break;
                }
                Ok(read) => {
                    self.relay_in.truncate(had + read);
                    self.socket
                        .bytes(&mut self.endpoint, now, socket, &mut self.relay_in, told);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    self.relay_in.truncate(had);
                    break;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {
                    self.relay_in.truncate(had);
                }
                Err(_) => {
                    self.relay_in.truncate(had);
                    lost = Some(Down::Socket);
                    break;
                }
            }
        }
        if let Some(down) = lost {
            self.lost(registry, now, down);
        }
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn flush(&mut self, registry: &Registry, now: Instant) {
        let Stream::Open { stream, .. } = &mut self.stream else {
            return;
        };
        let Ok(Some(out)) = self.endpoint.relay_out() else {
            return;
        };
        let out = out.bytes;
        let mut failed = false;
        while !out.is_empty() {
            match stream.write(out.owed()) {
                Ok(0) => {
                    failed = true;
                    break;
                }
                Ok(wrote) => out.wrote(wrote),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            self.lost(registry, now, Down::Socket);
        }
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn failed(&mut self, registry: &Registry, now: Instant) {
        let Stream::Dialed {
            socket, untried, ..
        } = &mut self.stream
        else {
            return;
        };
        let (socket, untried) = (*socket, std::mem::take(untried));
        self.release(registry);
        self.down = Some(Down::Socket);
        self.next(registry, now, socket, untried);
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn lost(&mut self, registry: &Registry, now: Instant, down: Down) {
        let released = self.release(registry);
        self.down = Some(down);
        if let Some(socket) = released {
            self.socket
                .closed(&mut self.endpoint, now, socket, &mut Told::default());
        }
    }

    /// docs/spec/runtime/host.yaml, Sockets
    fn release(&mut self, registry: &Registry) -> Option<u32> {
        self.relay_in.clear();
        match std::mem::replace(&mut self.stream, Stream::None) {
            Stream::Dialed {
                socket, mut stream, ..
            }
            | Stream::Open { socket, mut stream } => {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "dropping the stream next closes it, which leaves the poll either way"
                )]
                registry.deregister(&mut stream).ok();
                Some(socket)
            }
            Stream::Unresolved { socket, .. } => Some(socket),
            Stream::None => None,
        }
    }
}

fn connect(registry: &Registry, token: Token, addr: SocketAddr) -> Option<TcpStream> {
    let mut stream = TcpStream::connect(addr).ok()?;
    #[expect(
        clippy::unused_result_ok,
        reason = "a socket that refuses no-delay only batches the relay's writes"
    )]
    stream.set_nodelay(true).ok();
    registry
        .register(&mut stream, token, Interest::READABLE | Interest::WRITABLE)
        .ok()?;
    Some(stream)
}

/// docs/spec/runtime/host.yaml, Sockets
#[cfg(unix)]
pub(super) fn addresses() -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
    if unsafe { libc::getifaddrs(&raw mut list) } != 0 {
        return found;
    }
    let mut at = list;
    while !at.is_null() {
        // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
        let node = unsafe { &*at };
        // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
        if let Some(ip) = unsafe { ip(node.ifa_addr) }.map(|ip| ip.to_canonical())
            && !found.contains(&ip)
        {
            found.push(ip);
        }
        at = node.ifa_next;
    }
    // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
    unsafe { libc::freeifaddrs(list) };
    found
}

/// # Safety
/// docs/spec/runtime/host.yaml, Sockets, Lent
#[cfg(unix)]
pub(super) unsafe fn ip(addr: *const libc::sockaddr) -> Option<IpAddr> {
    if addr.is_null() {
        return None;
    }
    // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
    let family = i32::from(unsafe { addr.read_unaligned() }.sa_family);
    match family {
        libc::AF_INET => {
            // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
            let addr = unsafe { addr.cast::<libc::sockaddr_in>().read_unaligned() };
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                addr.sin_addr.s_addr,
            ))))
        }
        libc::AF_INET6 => {
            // SAFETY: docs/spec/runtime/host.yaml, Sockets, Lent
            let addr = unsafe { addr.cast::<libc::sockaddr_in6>().read_unaligned() };
            Some(IpAddr::V6(Ipv6Addr::from(addr.sin6_addr.s6_addr)))
        }
        _ => None,
    }
}

#[cfg(not(unix))]
pub(super) const fn addresses() -> Vec<IpAddr> {
    Vec::new()
}
