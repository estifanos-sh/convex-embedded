//! The endpoint's sockets on the loop's poll: one UDP socket, dual-stack where the host has IPv6,
//! and the relay's TCP socket. No thread and no clock of their own: each is read when the poll
//! says it is readable, until it would block, and written until it would block, the rest kept
//! for its writable event. A relay host's name is resolved by the loop's owner off the loop
//! ([`Resolve`]), since resolving blocks.

use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};
use std::time::Instant;

use bytes::BytesMut;
use mio::net::{TcpStream, UdpSocket};
use mio::{Interest, Registry, Token};

use super::{Addr, Down, Endpoint, Held, Link, MESSAGE, Socket, Told, mapped};

/// A relay host whose addresses the loop's owner resolves, off the loop, and hands back through
/// [`Net::resolved`].
pub struct Resolve {
    pub host: String,
    pub port: u16,
    op: u64,
}

impl Resolve {
    /// Resolves on the calling thread, which blocks.
    pub fn run(&self) -> Resolved {
        Resolved {
            op: self.op,
            addrs: (self.host.as_str(), self.port)
                .to_socket_addrs()
                .map(Iterator::collect),
        }
    }
}

pub struct Resolved {
    op: u64,
    addrs: io::Result<Vec<SocketAddr>>,
}

/// The relay's TCP stream, which [`Socket`] holds dialing from the resolve through the connect,
/// and open once it connected.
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
    /// When to dial the relay's stream and let it go, shared with the browser module.
    socket: Socket,
    stream: Stream,
    /// Why the relay's socket last ended.
    down: Option<Down>,
    resolves: u64,
    udp_token: Token,
    relay_token: Token,
    /// The largest datagram a peer sends this endpoint, the `max_udp_payload_size` it advertises:
    /// one read of the UDP socket takes one datagram, so its buffer holds one.
    datagram: usize,
    datagrams: BytesMut,
    /// The most bytes one turn has read off the UDP socket, which every turn makes room for.
    turned: usize,
    /// The relay's bytes, each read into what is left of one largest relay message, so a message
    /// is parsed where it lies.
    relay_in: BytesMut,
    udp_ready: bool,
    relay_ready: bool,
}

impl Net {
    /// Binds the UDP socket at `bind` and registers it with `registry` under `base`; the relay's
    /// socket takes the token after it.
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

    /// The address the UDP socket is bound at.
    #[must_use]
    pub const fn bound(&self) -> SocketAddr {
        self.bound
    }

    /// Why the relay's socket last ended, if it has.
    #[must_use]
    pub const fn down(&self) -> Option<Down> {
        self.down
    }

    /// Whether `token` is one of this endpoint's sockets; marks it ready.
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

    /// A relay host to resolve, taken by the loop's owner.
    pub const fn resolving(&mut self) -> Option<Resolve> {
        match &mut self.stream {
            Stream::Unresolved { asked, .. } => asked.take(),
            Stream::None | Stream::Dialed { .. } | Stream::Open { .. } => None,
        }
    }

    /// The relay host's addresses, or why there are none.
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

    /// Dials `addr`, and the relay's stream when the dial goes through it ([`Socket::dial`]).
    pub fn dial(&mut self, registry: &Registry, now: Instant, addr: &Addr) -> Option<Link> {
        let mut told = Told::default();
        let link = self.socket.dial(&mut self.endpoint, now, addr, &mut told);
        self.perform(registry, now, &told);
        link
    }

    /// Performs what the relay's socket was told: lets go of its stream, then dials the relay.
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

    /// The network changed: the endpoint learns where its socket is reachable now, a relay
    /// stream whose interface is gone is let go, and the relay is dialed again at once, the
    /// reconnect wait ended as Convex's is by the network.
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

    /// Where this socket is reachable among the host's `addresses`: its own address when bound
    /// to one, else each interface's that can reach a peer, with its port: not loopback,
    /// unspecified or multicast, nor IPv6 link-local, which needs a scope a socket address here
    /// does not carry.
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

    /// The earliest instant the endpoint asks to be driven at, or the relay's reconnect wait
    /// ends.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.socket.deadline(&self.endpoint)
    }

    /// One turn: reads every ready socket until it would block, drives the endpoint, and writes
    /// what it owes; answers whether the relay's handshake newly completed.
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

    /// Reads datagrams until the socket would block, each split off the one buffer where it
    /// lies and held until the turn's drive reads it. A read needs a whole datagram free, and
    /// the buffer makes room for the most any turn has read, so a turn's datagrams share one
    /// allocation, which `bytes` reclaims in place once they are dropped.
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

    /// Writes what the relay owes until its stream would block; the rest waits for its writable
    /// event. A failure to seal it is the next turn's ([`Socket::turn`]).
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

    /// The relay's stream failed to connect: the next address is tried.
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

    /// The relay's open stream ended, `down` saying why.
    fn lost(&mut self, registry: &Registry, now: Instant, down: Down) {
        let released = self.release(registry);
        self.down = Some(down);
        if let Some(socket) = released {
            self.socket
                .closed(&mut self.endpoint, now, socket, &mut Told::default());
        }
    }

    /// Lets the relay's stream go.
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

/// Every address on the host's interfaces, loopback and link-local among them.
#[cfg(unix)]
pub(super) fn addresses() -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `getifaddrs` writes a list it allocated into `list`, which `freeifaddrs` releases
    // below; nothing else holds it.
    if unsafe { libc::getifaddrs(&raw mut list) } != 0 {
        return found;
    }
    let mut at = list;
    while !at.is_null() {
        // SAFETY: `at` is a node of the list `getifaddrs` returned, which stays valid until
        // `freeifaddrs`.
        let node = unsafe { &*at };
        // SAFETY: `ifa_addr`, when set, points at a whole socket address of its family.
        if let Some(ip) = unsafe { ip(node.ifa_addr) }.map(|ip| ip.to_canonical())
            && !found.contains(&ip)
        {
            found.push(ip);
        }
        at = node.ifa_next;
    }
    // SAFETY: `list` came from `getifaddrs` and is released once.
    unsafe { libc::freeifaddrs(list) };
    found
}

/// The address `addr` holds, `None` for a null one or a family other than IPv4 and IPv6.
///
/// # Safety
///
/// `addr` is null or points at a whole socket address of the family its first field names, at
/// any alignment.
#[cfg(unix)]
pub(super) unsafe fn ip(addr: *const libc::sockaddr) -> Option<IpAddr> {
    if addr.is_null() {
        return None;
    }
    // SAFETY: the caller's: the family field leads every socket address.
    let family = i32::from(unsafe { addr.read_unaligned() }.sa_family);
    match family {
        libc::AF_INET => {
            // SAFETY: an `AF_INET` address is a whole `sockaddr_in`; it is read unaligned, since a
            // socket address is promised no alignment beyond a `sockaddr`'s.
            let addr = unsafe { addr.cast::<libc::sockaddr_in>().read_unaligned() };
            Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                addr.sin_addr.s_addr,
            ))))
        }
        libc::AF_INET6 => {
            // SAFETY: an `AF_INET6` address is a whole `sockaddr_in6`, read unaligned as above.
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
