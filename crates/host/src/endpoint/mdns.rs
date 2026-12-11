//! docs/spec/runtime/host.yaml, Multicast, Bounded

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

/// docs/spec/runtime/host.yaml, Multicast
pub struct Discovery {
    token: Token,
    socket: Option<UdpSocket>,
    /// docs/spec/runtime/host.yaml, Multicast
    interfaces: Vec<Ipv4Addr>,
    ready: bool,
    responder: Responder,
    buffer: Vec<u8>,
}

impl Discovery {
    /// docs/spec/runtime/host.yaml, Multicast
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

    /// docs/spec/runtime/host.yaml, Multicast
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

    /// docs/spec/runtime/host.yaml, Multicast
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

    /// docs/spec/runtime/host.yaml, Multicast
    pub fn ready(&mut self, token: Token) -> bool {
        if token != self.token {
            return false;
        }
        self.ready = true;
        true
    }

    /// docs/spec/runtime/host.yaml, Multicast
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

    /// docs/spec/runtime/host.yaml, Multicast
    pub fn browse(&mut self, registry: &Registry, add: &[Key], drop: &[Key]) {
        self.responder.browse(add, drop);
        if self.socket.is_none() {
            return self.restart(registry);
        }
        self.flush();
    }

    /// docs/spec/runtime/host.yaml, Multicast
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

    /// docs/spec/runtime/host.yaml, Multicast
    pub fn seen(&mut self) -> std::vec::Drain<'_, Seen> {
        self.responder.seen()
    }

    /// docs/spec/runtime/host.yaml, Multicast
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

/// docs/spec/runtime/host.yaml, Multicast
fn joined(interfaces: &[Ipv4Addr]) -> io::Result<UdpSocket> {
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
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
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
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

/// docs/spec/runtime/host.yaml, Bounded
struct Received {
    read: usize,
    port: u16,
    interface: u32,
    linked: bool,
}

/// docs/spec/runtime/host.yaml, Bounded
fn receive(socket: &UdpSocket, buffer: &mut [u8]) -> io::Result<Received> {
    let mut from = sockaddr_in();
    let mut iov = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    let mut control = [0_u64; 16];
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_name = (&raw mut from).cast();
    header.msg_namelen =
        libc::socklen_t::try_from(size_of::<libc::sockaddr_in>()).map_err(io::Error::other)?;
    header.msg_iov = &raw mut iov;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = size_of_val(&control);
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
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
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    let mut message = unsafe { libc::CMSG_FIRSTHDR(&raw const header) };
    while !message.is_null() {
        // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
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
        // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
        message = unsafe { libc::CMSG_NXTHDR(&raw const header, message) };
    }
    Ok(received)
}

/// docs/spec/runtime/host.yaml, Bounded
fn carried<T>(header: &libc::msghdr, message: *const libc::cmsghdr) -> Option<T> {
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    let length = unsafe { (*message).cmsg_len };
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    let whole = unsafe { libc::CMSG_LEN(u32::try_from(size_of::<T>()).ok()?) };
    let end = (message as usize)
        .checked_sub(header.msg_control as usize)?
        .checked_add(length)?;
    if length < usize::try_from(whole).ok()? || end > header.msg_controllen {
        return None;
    }
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    Some(unsafe { libc::CMSG_DATA(message).cast::<T>().read_unaligned() })
}

/// docs/spec/runtime/host.yaml, Multicast
const fn sockaddr_in() -> libc::sockaddr_in {
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
    unsafe { std::mem::zeroed() }
}

/// docs/spec/runtime/host.yaml, Multicast
fn option<T>(
    socket: &impl std::os::fd::AsRawFd,
    level: i32,
    name: i32,
    value: &T,
) -> io::Result<()> {
    // SAFETY: docs/spec/runtime/host.yaml, Multicast, Lent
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
