//! The local network's DNS-SD on Linux, through the addon's own Multicast DNS (RFC 6762): one UDP
//! socket on mDNS's group in the endpoint's poll, which answers for the endpoint's advertisement
//! and browses for its peers (docs/spec/sync/peers.yaml, Advertised and Book). Linux has no
//! resolver every host runs: avahi-daemon is optional, its socket protocol neither registers nor
//! browses, and the rest of it is D-Bus. The socket shares port 5353 with a responder the host
//! may run, as RFC 6762 15.1 has every responder on a host do.
//!
//! Nothing here waits on time. A browse is one query when it starts (the endpoint opening, the
//! network changing), and the advertisement one announcement then; every later packet answers an
//! event: a peer's question about the advertisement is answered with all of it, a peer's PTR
//! that arrives without its SRV and TXT asks for them, an SRV whose host has no address yet asks
//! for its addresses, a host's A or AAAA records replace those of their family held before (a
//! host's addresses are unique records, RFC 6762 10.2, flushed by the packet that names them
//! rather than a second after), and a record with TTL 0, a peer's goodbye, removes what it names.
//! RFC 6762's clocks are not kept: no probing, since the instance and host names are the key's
//! own label and so unique; no repeated announcement or query; and no record lifetime, so a peer
//! that leaves without its goodbye stays in the book, where a stale address costs a failed path
//! (Dialed). IPv4 carries the queries, and the records name every address, IPv6 among them. A
//! packet is read only from the link (RFC 6762 11): sent to the group, which no router forwards,
//! or with IP TTL 255, which a router's hop would have lowered. What a packet from anyone on the
//! link may cost is `responder.rs`'s.

use std::collections::BTreeSet;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

use mio::net::UdpSocket;
use mio::{Interest, Registry, Token};

use super::Key;
use super::advertised::{Seen, usable};
use super::net::addresses;
use super::responder::{LARGEST, Responder};

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;

/// The advertisement and the browse, on one socket joined to mDNS's group.
pub struct Discovery {
    token: Token,
    socket: Option<UdpSocket>,
    /// The IPv4 interfaces the socket joined the group on, each of which a packet is sent from.
    interfaces: Vec<Ipv4Addr>,
    ready: bool,
    responder: Responder,
    buffer: Vec<u8>,
}

impl Discovery {
    /// Advertises `key` at the endpoint's UDP `port` and browses for its peers, the socket
    /// registered with `registry` under `token`. The first event is `Browsed`.
    pub fn open(registry: &Registry, token: Token, key: Key, port: u16) -> io::Result<Self> {
        let mut discovery = Self {
            token,
            socket: None,
            interfaces: Vec::new(),
            ready: false,
            responder: Responder::new(key, port),
            buffer: vec![0; LARGEST],
        };
        discovery.start(registry)?;
        Ok(discovery)
    }

    /// Joins the group on every IPv4 interface, announces the advertisement and asks for the
    /// service's instances.
    fn start(&mut self, registry: &Registry) -> io::Result<()> {
        let addresses: Vec<IpAddr> = addresses()
            .into_iter()
            .filter(|ip| !ip.is_loopback())
            .filter_map(usable)
            .collect();
        self.interfaces = addresses
            .iter()
            .filter_map(|ip| match ip {
                IpAddr::V4(v4) => Some(*v4),
                IpAddr::V6(_) => None,
            })
            .collect();
        let mut socket = joined(&self.interfaces)?;
        registry.register(&mut socket, self.token, Interest::READABLE)?;
        self.socket = Some(socket);
        self.ready = true;
        self.responder.start(addresses);
        self.flush();
        Ok(())
    }

    /// Says goodbye to the advertisement and forgets every instance.
    fn stop(&mut self, registry: &Registry) {
        self.responder.stop();
        self.flush();
        if let Some(mut socket) = self.socket.take() {
            #[expect(
                clippy::unused_result_ok,
                reason = "a socket the poll no longer holds needs no deregistration"
            )]
            registry.deregister(&mut socket).ok();
        }
    }

    /// Whether `token` is the socket's; marks it ready.
    pub fn ready(&mut self, token: Token) -> bool {
        if token != self.token {
            return false;
        }
        self.ready = true;
        true
    }

    /// Reads every packet the socket holds until it would block, answering and learning from
    /// each. A socket that fails is opened again, its browse starting over.
    pub fn turn(&mut self, registry: &Registry) {
        if !std::mem::take(&mut self.ready) {
            return;
        }
        let mut buffer = std::mem::take(&mut self.buffer);
        let mut failed = false;
        while let Some(socket) = &self.socket {
            match receive(socket, &mut buffer) {
                Ok(received) if received.port == PORT && received.linked => {
                    if let Some(packet) = buffer.get(..received.read) {
                        self.responder.packet(packet, received.interface);
                        self.flush();
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        self.buffer = buffer;
        if failed {
            self.restart(registry);
        }
    }

    /// The keys this device wants to dial moved, `add` wanted and `drop` no more: the running
    /// browse takes the move (`Responder::browse`), the advertisement untouched; a socket that is
    /// down opens again.
    pub fn browse(&mut self, registry: &Registry, add: &[Key], drop: &[Key]) {
        self.responder.browse(add, drop);
        if self.socket.is_none() {
            return self.restart(registry);
        }
        self.flush();
    }

    /// The network changed: the socket joins the new network's interfaces, and the browse starts
    /// over, so what it finds is the new network's.
    pub fn network_changed(&mut self, registry: &Registry) {
        self.restart(registry);
    }

    fn restart(&mut self, registry: &Registry) {
        self.stop(registry);
        #[expect(
            clippy::unused_result_ok,
            reason = "a socket that does not open stays down until the next network change"
        )]
        self.start(registry).ok();
    }

    /// What the last turns found, in order.
    pub fn seen(&mut self) -> std::vec::Drain<'_, Seen> {
        self.responder.seen()
    }

    /// Sends each packet the responder made to the group from every interface the socket joined
    /// on. A packet the socket cannot take now is dropped, as the network may drop any.
    fn flush(&mut self) {
        let Some(socket) = &self.socket else {
            self.responder.sent().for_each(drop);
            return;
        };
        let group = SocketAddr::V4(SocketAddrV4::new(GROUP, PORT));
        for packet in self.responder.sent() {
            for interface in &self.interfaces {
                let from = libc::in_addr {
                    s_addr: u32::from(*interface).to_be(),
                };
                if option(socket, libc::IPPROTO_IP, libc::IP_MULTICAST_IF, &from).is_ok() {
                    #[expect(
                        clippy::unused_result_ok,
                        reason = "mDNS is datagrams the network may drop; a dropped one is answered by the next event"
                    )]
                    socket.send_to(&packet, group).ok();
                }
            }
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.responder.stop();
        self.flush();
    }
}

/// The socket at port 5353, shared with any other responder on the host, joined to the group on
/// each of `interfaces`.
fn joined(interfaces: &[Ipv4Addr]) -> io::Result<UdpSocket> {
    // SAFETY: makes a socket, which `OwnedFd` owns from here on when it is one.
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` is the socket just made, which nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let on: libc::c_int = 1;
    option(&fd, libc::SOL_SOCKET, libc::SO_REUSEADDR, &on)?;
    option(&fd, libc::SOL_SOCKET, libc::SO_REUSEPORT, &on)?;
    option(&fd, libc::IPPROTO_IP, libc::IP_PKTINFO, &on)?;
    option(&fd, libc::IPPROTO_IP, libc::IP_RECVTTL, &on)?;
    let bind = libc::sockaddr_in {
        sin_family: libc::sa_family_t::try_from(libc::AF_INET).map_err(io::Error::other)?,
        sin_port: PORT.to_be(),
        sin_addr: libc::in_addr { s_addr: 0 },
        ..sockaddr_in()
    };
    // SAFETY: `bind` is a whole `sockaddr_in` of its stated length, live through the call.
    let bound = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&raw const bind).cast(),
            libc::socklen_t::try_from(size_of::<libc::sockaddr_in>()).map_err(io::Error::other)?,
        )
    };
    if bound != 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = std::net::UdpSocket::from(fd);
    socket.set_nonblocking(true)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.set_multicast_loop_v4(true)?;
    for interface in interfaces {
        #[expect(
            clippy::unused_result_ok,
            reason = "an interface that cannot join the group is one this host browses nothing on"
        )]
        socket.join_multicast_v4(&GROUP, interface).ok();
    }
    Ok(UdpSocket::from_std(socket))
}

/// One packet the socket held: its length, its source's port, the interface it arrived on, and
/// whether it came from the link, sent to the group or at IP TTL 255 (RFC 6762 11).
struct Received {
    read: usize,
    port: u16,
    interface: u32,
    linked: bool,
}

/// Reads one packet into `buffer`, with what `IP_PKTINFO` and `IP_RECVTTL` say of it. A packet
/// cut short is read as off the link, and so dropped: one past the buffer (`MSG_TRUNC`) is past
/// [`LARGEST`] and no mDNS packet (RFC 6762 17), and one whose control messages were cut
/// (`MSG_CTRUNC`) has no interface or source check to trust.
fn receive(socket: &UdpSocket, buffer: &mut [u8]) -> io::Result<Received> {
    let mut from = sockaddr_in();
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut control = [0_u64; 16];
    // SAFETY: a `msghdr` is integers and pointers, for which all zeros is a value: no name, no
    // vector and no control buffer until they are set below.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_name = (&raw mut from).cast();
    header.msg_namelen =
        libc::socklen_t::try_from(size_of::<libc::sockaddr_in>()).map_err(io::Error::other)?;
    header.msg_iov = &raw mut iov;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = size_of_val(&control);
    // SAFETY: `header` points at `from`, `iov` (over `buffer`) and `control`, each live and of
    // its stated length through the call, which writes only within them.
    let read = unsafe { libc::recvmsg(socket.as_raw_fd(), &raw mut header, 0) };
    let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
    let mut received = Received {
        read,
        port: u16::from_be(from.sin_port),
        interface: 0,
        linked: false,
    };
    if header.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
        return Ok(received);
    }
    // SAFETY: `header` is the one `recvmsg` filled, its control buffer still live.
    let mut message = unsafe { libc::CMSG_FIRSTHDR(&raw const header) };
    while !message.is_null() {
        // SAFETY: `CMSG_FIRSTHDR` and `CMSG_NXTHDR` answer null or a header that lies whole
        // inside `control`, which is aligned for it.
        let (level, kind) = unsafe { ((*message).cmsg_level, (*message).cmsg_type) };
        match (level, kind) {
            (libc::IPPROTO_IP, libc::IP_TTL) => {
                received.linked |= carried::<libc::c_int>(&header, message) == Some(255);
            }
            (libc::IPPROTO_IP, libc::IP_PKTINFO) => {
                if let Some(info) = carried::<libc::in_pktinfo>(&header, message) {
                    received.interface = u32::try_from(info.ipi_ifindex).unwrap_or(0);
                    received.linked |= info.ipi_addr.s_addr == u32::from(GROUP).to_be();
                }
            }
            _ => {}
        }
        // SAFETY: `message` is a header of `header`'s control buffer, as above; `CMSG_NXTHDR`
        // answers the next only when it and its stated length lie inside that buffer.
        message = unsafe { libc::CMSG_NXTHDR(&raw const header, message) };
    }
    Ok(received)
}

/// The `T` that control message `message` of `header` carries, `None` when the length the
/// kernel wrote for it holds no whole `T`, or reaches past the control buffer: `CMSG_FIRSTHDR`
/// checks only that the first header fits.
fn carried<T>(header: &libc::msghdr, message: *const libc::cmsghdr) -> Option<T> {
    // SAFETY: `message` is a header `CMSG_FIRSTHDR` or `CMSG_NXTHDR` answered for `header`,
    // which lies whole inside its control buffer.
    let length = unsafe { (*message).cmsg_len };
    // SAFETY: `CMSG_LEN` is arithmetic on its argument alone.
    let whole = unsafe { libc::CMSG_LEN(u32::try_from(size_of::<T>()).ok()?) };
    let end = (message as usize)
        .checked_sub(header.msg_control as usize)?
        .checked_add(length)?;
    if length < usize::try_from(whole).ok()? || end > header.msg_controllen {
        return None;
    }
    // SAFETY: the message's data starts after its header and, as checked, its `T` ends within
    // the message's length, inside the control buffer; it is read unaligned.
    Some(unsafe { libc::CMSG_DATA(message).cast::<T>().read_unaligned() })
}

/// A `sockaddr_in` of zeros, which every field but those `joined` sets keeps.
const fn sockaddr_in() -> libc::sockaddr_in {
    // SAFETY: a `sockaddr_in` is plain integers, for which all zeros is a value.
    unsafe { std::mem::zeroed() }
}

/// Sets the socket option `name` at `level` to `value`.
fn option<T>(
    socket: &impl std::os::fd::AsRawFd,
    level: i32,
    name: i32,
    value: &T,
) -> io::Result<()> {
    // SAFETY: `value` is a whole `T` of the stated length, live through the call, which only
    // reads it.
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            name,
            std::ptr::from_ref(value).cast(),
            libc::socklen_t::try_from(size_of::<T>()).map_err(io::Error::other)?,
        )
    };
    if set == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
