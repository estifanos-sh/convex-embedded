//! The endpoint's sockets on the loop's poll: one UDP socket, dual-stack where the host has IPv6,
//! and the relay's TCP socket. No thread and no clock of their own: each is read when the poll
//! says it is readable, until it would block, and written until it would block, the rest kept
//! for its writable event. A relay host's name is resolved by the loop's owner off the loop
//! ([`Resolve`]), since resolving blocks.

use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};
use std::time::{Duration, Instant};

use bytes::BytesMut;
use mio::net::{TcpStream, UdpSocket};
use mio::{Interest, Registry, Token};

use value::Clocks;

use super::relay::MESSAGE;
use super::{Down, Endpoint, mapped};

/// A relay host whose addresses the loop's owner resolves, off the loop, and hands back through
/// [`Net::resolved`].
pub struct Resolve {
    pub host: String,
    pub port: u16,
}

impl Resolve {
    /// Resolves on the calling thread, which blocks.
    pub fn run(&self) -> io::Result<Vec<SocketAddr>> {
        Ok((self.host.as_str(), self.port).to_socket_addrs()?.collect())
    }
}

enum Socket {
    /// No relay, or the last attempt failed before its handshake: down until a network change
    /// or a dial wants it.
    Down,
    Resolving,
    Connecting {
        stream: TcpStream,
        addr: SocketAddr,
    },
    Open {
        stream: TcpStream,
    },
}

pub struct Net {
    endpoint: Endpoint,
    udp: UdpSocket,
    bound: SocketAddr,
    socket: Socket,
    /// Why the relay's socket last ended.
    down: Option<Down>,
    /// Whether the current relay socket reached the relay's handshake; such a socket is
    /// reconnected after Convex's reconnect backoff when it closes, a failed attempt is not.
    reached: bool,
    /// Relay sockets in a row that reached the handshake and closed before the relay served
    /// them a frame, which double the backoff as Convex's failures do.
    failures: u32,
    /// The instant the backoff lets the relay be dialed again, while it runs.
    retry: Option<Instant>,
    /// The relay's addresses not yet tried, the next last: an attempt that fails before the
    /// relay's handshake moves to the next.
    untried: Vec<SocketAddr>,
    resolving: Option<Resolve>,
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
            socket: Socket::Down,
            down: None,
            reached: false,
            failures: 0,
            retry: None,
            untried: Vec::new(),
            resolving: None,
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
        net.connect(registry);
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
        self.resolving.take()
    }

    /// The relay host's addresses, or why there are none.
    pub fn resolved(&mut self, registry: &Registry, addrs: io::Result<Vec<SocketAddr>>) {
        if !matches!(self.socket, Socket::Resolving) {
            return;
        }
        self.untried = addrs.unwrap_or_default();
        self.untried.reverse();
        self.next(registry);
    }

    /// Asks for the relay's socket when it is down: a dial through the relay, or a network
    /// change. While the reconnect backoff runs, the dial waits for it, as Convex's start does.
    pub fn connect(&mut self, registry: &Registry) {
        if !matches!(self.socket, Socket::Down) || self.retry.is_some() {
            return;
        }
        let Some(url) = self.endpoint.relay() else {
            return;
        };
        if let Ok(ip) = url.host.parse::<IpAddr>() {
            self.untried = vec![SocketAddr::new(ip, url.port)];
            self.next(registry);
        } else {
            self.resolving = Some(Resolve {
                host: url.host.clone(),
                port: url.port,
            });
            self.socket = Socket::Resolving;
        }
    }

    fn next(&mut self, registry: &Registry) {
        while matches!(self.socket, Socket::Down | Socket::Resolving) {
            let Some(addr) = self.untried.pop() else {
                self.socket = Socket::Down;
                return;
            };
            self.dial(registry, addr);
        }
    }

    fn dial(&mut self, registry: &Registry, addr: SocketAddr) {
        self.reached = false;
        self.socket = match TcpStream::connect(addr) {
            Ok(mut stream) => {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a socket that refuses no-delay only batches the relay's writes"
                )]
                stream.set_nodelay(true).ok();
                match registry.register(
                    &mut stream,
                    self.relay_token,
                    Interest::READABLE | Interest::WRITABLE,
                ) {
                    Ok(()) => Socket::Connecting { stream, addr },
                    Err(_) => Socket::Down,
                }
            }
            Err(_) => Socket::Down,
        };
    }

    /// The network changed: the endpoint learns where its socket is reachable now, a relay
    /// socket whose interface is gone is let go, and the relay is dialed again at once, the
    /// backoff ended as Convex's is by the network.
    pub fn network_changed(&mut self, registry: &Registry, now: Instant) {
        let addresses = addresses();
        let local = self.local(&addresses);
        self.endpoint.network_changed(now, local);
        let vanished = match &self.socket {
            Socket::Connecting { stream, .. } | Socket::Open { stream } => {
                !addresses.is_empty()
                    && stream.local_addr().is_ok_and(|addr| {
                        let ip = addr.ip().to_canonical();
                        !ip.is_unspecified() && !addresses.contains(&ip)
                    })
            }
            Socket::Down | Socket::Resolving => false,
        };
        if vanished {
            self.release(registry, Down::Socket);
        }
        self.retry = None;
        self.connect(registry);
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

    /// The earliest instant the endpoint asks to be driven at, or the relay's backoff ends.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        match (self.endpoint.deadline(), self.retry) {
            (Some(due), Some(retry)) => Some(due.min(retry)),
            (due, retry) => due.or(retry),
        }
    }

    /// One turn: reads every ready socket until it would block, drives the endpoint, and writes
    /// what it owes.
    pub fn turn(&mut self, registry: &Registry, now: Instant) {
        if self.retry.is_some_and(|retry| retry <= now) {
            self.retry = None;
            self.connect(registry);
        }
        if self.udp_ready {
            self.read_udp(now);
        }
        if self.relay_ready {
            self.relay_ready = false;
            self.relay(registry, now);
        }
        let udp = &self.udp;
        let v6 = self.bound.is_ipv6();
        self.endpoint.drive(now, &mut |to, bytes| {
            let to = if v6 { mapped(to) } else { to };
            if to.is_ipv4() != v6 {
                #[expect(clippy::unused_result_ok, reason = "a datagram the socket refuses is a lost packet, which QUIC's loss recovery resends")]
                udp.send_to(bytes, to).ok();
            }
        });
        self.flush(registry, now);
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

    fn relay(&mut self, registry: &Registry, now: Instant) {
        if let Socket::Connecting { stream, addr } = &mut self.socket {
            if !matches!(stream.take_error(), Ok(None)) {
                self.drop_relay(registry, Down::Socket, now);
                return;
            }
            match stream.peer_addr() {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::NotConnected => return,
                Err(_) => {
                    self.drop_relay(registry, Down::Socket, now);
                    return;
                }
            }
            let addr = *addr;
            let Socket::Connecting { stream, .. } =
                std::mem::replace(&mut self.socket, Socket::Down)
            else {
                return;
            };
            self.socket = Socket::Open { stream };
            if let Err(down) = self.endpoint.relay_opened(now, addr) {
                self.drop_relay(registry, down, now);
                return;
            }
        }
        let Socket::Open { stream, .. } = &mut self.socket else {
            return;
        };
        let mut down = None;
        loop {
            let had = self.relay_in.len();
            if self.relay_in.capacity() == had {
                self.relay_in.reserve(MESSAGE);
            }
            self.relay_in.resize(self.relay_in.capacity(), 0);
            match stream.read(&mut self.relay_in[had..]) {
                Ok(0) => {
                    self.relay_in.truncate(had);
                    down = Some(Down::Closed);
                    break;
                }
                Ok(read) => {
                    self.relay_in.truncate(had + read);
                    if let Err(refused) = self.endpoint.relay_bytes(now, &mut self.relay_in) {
                        down = Some(refused);
                        break;
                    }
                    if self.endpoint.relayed() {
                        self.reached = true;
                    }
                    if self.endpoint.relay_served() {
                        self.failures = 0;
                    }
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
                    down = Some(Down::Socket);
                    break;
                }
            }
        }
        if let Some(down) = down {
            self.drop_relay(registry, down, now);
        }
    }

    /// Writes what the relay owes until its socket would block; the rest waits for its writable
    /// event.
    fn flush(&mut self, registry: &Registry, now: Instant) {
        let Socket::Open { stream, .. } = &mut self.socket else {
            return;
        };
        let out = match self.endpoint.relay_out() {
            Ok(Some(out)) => out,
            Ok(None) => return,
            Err(down) => {
                self.drop_relay(registry, down, now);
                return;
            }
        };
        let mut written = 0;
        let mut failed = false;
        while written < out.len() {
            match stream.write(&out[written..]) {
                Ok(0) => {
                    failed = true;
                    break;
                }
                Ok(wrote) => written += wrote,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        out.drain(..written);
        if failed {
            self.drop_relay(registry, Down::Socket, now);
        }
    }

    /// The relay's socket ended, `down` saying why: one that reached the relay is dialed again
    /// once Convex's reconnect backoff has passed (the network up, the relay out of reach), a
    /// failed attempt moves to the next address, then waits for a network change or a dial
    /// through the relay.
    fn drop_relay(&mut self, registry: &Registry, down: Down, now: Instant) {
        if self.release(registry, down) {
            self.retry = Some(now + self.backoff());
        } else {
            self.next(registry);
        }
    }

    /// Convex's reconnect wait (convex-js `WebSocketManager`, `nextBackoff`): the first wait
    /// doubled for each failure in a row up to the longest, jittered by up to half either way.
    fn backoff(&mut self) -> Duration {
        let doubled = Clocks::FIRST_MS.saturating_mul(1_u64 << self.failures.min(30));
        self.failures = self.failures.saturating_add(1);
        let wait = doubled.min(Clocks::LONGEST_MS);
        let mut bits = [0u8; 8];
        let draw = getrandom04::fill(&mut bits).map_or(wait / 2, |()| {
            u64::from_le_bytes(bits) % wait.saturating_add(1)
        });
        Duration::from_millis(wait / 2 + draw)
    }

    /// Lets the relay's socket go, `down` saying why: whether it had reached the relay.
    fn release(&mut self, registry: &Registry, down: Down) -> bool {
        self.down = Some(down);
        match std::mem::replace(&mut self.socket, Socket::Down) {
            Socket::Connecting { mut stream, .. } | Socket::Open { mut stream } => {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "dropping the stream next closes it, which leaves the poll either way"
                )]
                registry.deregister(&mut stream).ok();
            }
            Socket::Down | Socket::Resolving => {}
        }
        self.endpoint.relay_closed();
        self.relay_in.clear();
        std::mem::take(&mut self.reached)
    }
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
