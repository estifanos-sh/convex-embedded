//! The local network's DNS-SD on Apple, through mDNSResponder's `dns_sd`: the endpoint's
//! advertisement and the browse that finds its peers (docs/spec/sync/peers.yaml, Advertised and
//! Book). A raw multicast socket would need Apple's multicast entitlement; the system's resolver
//! needs only the service type in the application's `NSBonjourServices`.
//!
//! Every operation shares one connection to mDNSResponder, whose one socket joins the loop's
//! poll; its callbacks run only inside `DNSServiceProcessResult`, which the loop calls when that
//! socket is readable. Nothing here waits on time: a browse's add starts a resolve, the resolve
//! starts an address lookup that stays open for the addresses' changes, a browse's removal ends
//! them, and a network change, the wanted set changing, or the connection failing, starts the
//! browse again. A resolve whose TXT names no key this device wants to dial, or that fails, ends
//! holding nothing of its instance, however many instances the network names; one that names a
//! wanted key replaces the instance held for that key on its interface, so each wanted key holds
//! one instance an interface (docs/spec/sync/peers.yaml, Advertised); and a device that wants no
//! key browses nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, c_char, c_void};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::os::fd::RawFd;

use mio::unix::SourceFd;
use mio::{Interest, Registry, Token};

use super::Key;
use super::advertised::{SERVICE, Seen, key, record, usable};
use super::net::ip;

/// `dns_sd.h`'s flags and protocols.
const ADD: u32 = 0x2;
const SHARE_CONNECTION: u32 = 0x4000;
const IPV4: u32 = 0x1;
const IPV6: u32 = 0x2;

#[repr(C)]
struct Service {
    _opaque: [u8; 0],
}

type Ref = *mut Service;

type Registered =
    extern "C" fn(Ref, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type Browsed =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const c_char, *const c_char, *mut c_void);
type Resolved = extern "C" fn(
    Ref,
    u32,
    u32,
    i32,
    *const c_char,
    *const c_char,
    u16,
    u16,
    *const u8,
    *mut c_void,
);
type Addressed =
    extern "C" fn(Ref, u32, u32, i32, *const c_char, *const libc::sockaddr, u32, *mut c_void);

// libSystem's `dns_sd.h`, on macOS and iOS alike.
unsafe extern "C" {
    fn DNSServiceCreateConnection(service: *mut Ref) -> i32;
    fn DNSServiceRefSockFD(service: Ref) -> i32;
    fn DNSServiceProcessResult(service: Ref) -> i32;
    fn DNSServiceRefDeallocate(service: Ref);
    fn DNSServiceRegister(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port: u16,
        txt_len: u16,
        txt: *const c_void,
        reply: Registered,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceBrowse(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        kind: *const c_char,
        domain: *const c_char,
        reply: Browsed,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceResolve(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: *const c_char,
        domain: *const c_char,
        reply: Resolved,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceGetAddrInfo(
        service: *mut Ref,
        flags: u32,
        interface: u32,
        protocol: u32,
        host: *const c_char,
        reply: Addressed,
        context: *mut c_void,
    ) -> i32;
}

/// One service instance the browse reported: its name, interface and domain.
type Named = (CString, u32, CString);

/// The domain a peer advertises in (docs/spec/sync/peers.yaml, Advertised).
const LOCAL: &CStr = c"local.";

/// An instance being resolved, or resolved and having its host's addresses looked up.
enum Instance {
    Resolve {
        named: Named,
        op: Ref,
    },
    Lookup {
        named: Named,
        op: Ref,
        key: Key,
        port: u16,
        addresses: Vec<SocketAddr>,
    },
}

impl Instance {
    const fn named(&self) -> &Named {
        match self {
            Self::Resolve { named, .. } | Self::Lookup { named, .. } => named,
        }
    }

    const fn op(&self) -> Ref {
        match self {
            Self::Resolve { op, .. } | Self::Lookup { op, .. } => *op,
        }
    }
}

#[derive(Clone, Copy)]
enum Conn {
    Down,
    Up {
        conn: Ref,
        fd: RawFd,
        browse: Option<Ref>,
    },
    Failed {
        conn: Ref,
        fd: RawFd,
    },
}

/// What the callbacks write, reached through the context pointer every operation carries.
struct Shared {
    own: Key,
    /// The keys this device wants to dial, the only ones whose instances are held.
    wanted: BTreeSet<Key>,
    /// This `Shared`'s own address, the context every operation is started with.
    context: *mut c_void,
    conn: Conn,
    next: u64,
    instances: BTreeMap<u64, Instance>,
    named: BTreeMap<Named, u64>,
    /// The instance each open resolve or address lookup answers for, by its reference.
    ops: BTreeMap<usize, u64>,
    /// The instances of each key, one an interface.
    keys: BTreeMap<Key, Vec<u64>>,
    /// Keys whose addresses changed in this turn.
    dirty: BTreeSet<Key>,
    /// References to deallocate once the callback that ended them has returned.
    doomed: Vec<Ref>,
    seen: Vec<Seen>,
}

impl Shared {
    const fn live(&self) -> Option<Ref> {
        match self.conn {
            Conn::Up { conn, .. } => Some(conn),
            Conn::Down | Conn::Failed { .. } => None,
        }
    }

    const fn fail(&mut self) {
        if let Conn::Up { conn, fd, .. } = self.conn {
            self.conn = Conn::Failed { conn, fd };
        }
    }

    fn drop_op(&mut self, op: Ref) {
        if !op.is_null() {
            self.ops.remove(&(op as usize));
            self.doomed.push(op);
        }
    }

    /// Ends instance `id`'s operation and forgets it, its key's addresses reported again.
    fn forget(&mut self, id: u64) {
        let Some(instance) = self.instances.remove(&id) else {
            return;
        };
        self.named.remove(instance.named());
        self.drop_op(instance.op());
        if let Instance::Lookup { key, .. } = instance {
            if let Some(ids) = self.keys.get_mut(&key) {
                ids.retain(|held| *held != id);
            }
            self.dirty.insert(key);
        }
    }

    /// Starts the browse for the wanted keys, none when no key is wanted; answers whether
    /// mDNSResponder took it.
    fn browse(&mut self) -> bool {
        if !self.wanted.is_empty() {
            let Conn::Up { conn, .. } = self.conn else {
                return false;
            };
            let mut browse = conn;
            // SAFETY: the browse starts from the shared connection, as `SHARE_CONNECTION`
            // requires; the service type is static, and the context is this `Shared`, which
            // outlives every operation on the connection.
            let started = unsafe {
                DNSServiceBrowse(
                    &raw mut browse,
                    SHARE_CONNECTION,
                    0,
                    SERVICE.as_ptr(),
                    std::ptr::null(),
                    browsed,
                    self.context,
                )
            };
            if started != 0 {
                return false;
            }
            if let Conn::Up { browse: held, .. } = &mut self.conn {
                *held = Some(browse);
            }
        }
        self.seen.push(Seen::Browsed);
        true
    }

    fn browsed(&mut self, flags: u32, interface: u32, name: &CStr, domain: &CStr) {
        let named = (name.to_owned(), interface, domain.to_owned());
        if flags & ADD == 0 {
            if let Some(id) = self.named.get(&named).copied() {
                self.forget(id);
            }
            return;
        }
        self.resolve(named);
    }

    /// Resolves the instance `named`, unless one is held under that name.
    fn resolve(&mut self, named: Named) {
        if self.named.contains_key(&named) {
            return;
        }
        let Some(conn) = self.live() else {
            return;
        };
        let (name, interface, domain) = (&named.0, named.1, &named.2);
        let id = self.next;
        self.next += 1;
        let mut op = conn;
        // SAFETY: `op` starts as the shared connection, as `SHARE_CONNECTION` requires; the
        // strings live through the call, and the context is this `Shared`, which outlives every
        // operation on the connection.
        let started = unsafe {
            DNSServiceResolve(
                &raw mut op,
                SHARE_CONNECTION,
                interface,
                name.as_ptr(),
                SERVICE.as_ptr(),
                domain.as_ptr(),
                resolved,
                self.context,
            )
        };
        if started != 0 {
            return;
        }
        self.ops.insert(op as usize, id);
        self.named.insert(named.clone(), id);
        self.instances.insert(id, Instance::Resolve { named, op });
    }

    /// A resolve answered `host`, none when it failed: an instance whose TXT names a wanted key
    /// looks its host's addresses up in place of the instance held for that key on its interface,
    /// and any other is forgotten.
    fn resolved(&mut self, op: Ref, host: Option<&CStr>, port: u16, txt: &[u8]) {
        let Some(id) = self.ops.get(&(op as usize)).copied() else {
            return;
        };
        if !matches!(self.instances.get(&id), Some(Instance::Resolve { .. })) {
            return;
        }
        self.drop_op(op);
        let Some(Instance::Resolve { named, .. }) = self.instances.remove(&id) else {
            return;
        };
        let wanted = key(txt).filter(|key| *key != self.own && self.wanted.contains(key));
        let interface = named.1;
        let (Some(key), Some(host), Some(conn)) = (wanted, host, self.live()) else {
            self.named.remove(&named);
            return;
        };
        let mut lookup = conn;
        // SAFETY: as for the resolve: the shared connection, a host name that lives through the
        // call, and this `Shared` as the context.
        let started = unsafe {
            DNSServiceGetAddrInfo(
                &raw mut lookup,
                SHARE_CONNECTION,
                interface,
                IPV4 | IPV6,
                host.as_ptr(),
                addressed,
                self.context,
            )
        };
        if started != 0 {
            self.named.remove(&named);
            return;
        }
        self.instances.insert(
            id,
            Instance::Lookup {
                named,
                op: lookup,
                key,
                port: u16::from_be(port),
                addresses: Vec::new(),
            },
        );
        self.ops.insert(lookup as usize, id);
        let replaced = self.keys.get(&key).and_then(|ids| {
            ids.iter().copied().find(|held| {
                self.instances
                    .get(held)
                    .is_some_and(|held| held.named().1 == interface)
            })
        });
        if let Some(replaced) = replaced {
            self.forget(replaced);
        }
        self.keys.entry(key).or_default().push(id);
    }

    fn addressed(&mut self, op: Ref, flags: u32, address: Option<IpAddr>) {
        let Some(Instance::Lookup {
            key,
            port,
            addresses,
            ..
        }) = self
            .ops
            .get(&(op as usize))
            .and_then(|id| self.instances.get_mut(id))
        else {
            return;
        };
        let key = *key;
        if let Some(ip) = address.and_then(usable) {
            let address = SocketAddr::new(ip, *port);
            let at = addresses.iter().position(|held| *held == address);
            match (flags & ADD != 0, at) {
                (true, None) => addresses.push(address),
                (false, Some(at)) => {
                    addresses.swap_remove(at);
                }
                _ => {}
            }
        }
        // dns_sd.h, DNSServiceCreateConnection, "Collective kDNSServiceFlagsMoreComing flag": on a
        // shared connection it names a result of any operation next, so one key's last address
        // can carry it ahead of another key's reply. Every answer marks its key; the turn
        // reports once the socket is drained.
        self.dirty.insert(key);
    }

    /// Reports each key whose addresses changed: every address its instances hold, sorted.
    fn report(&mut self) {
        for key in std::mem::take(&mut self.dirty) {
            let mut addresses = Vec::new();
            let ids = self.keys.get(&key).map_or(&[][..], Vec::as_slice);
            for id in ids {
                if let Some(Instance::Lookup {
                    addresses: held, ..
                }) = self.instances.get(id)
                {
                    addresses.extend_from_slice(held);
                }
            }
            if ids.is_empty() {
                self.keys.remove(&key);
            }
            addresses.sort_unstable();
            addresses.dedup();
            self.seen.push(Seen::Found { key, addresses });
        }
    }
}

/// A callback's C string, `None` for a null one.
fn text<'a>(at: *const c_char) -> Option<&'a CStr> {
    // SAFETY: mDNSResponder hands a callback null or a NUL-terminated string that lives through
    // the callback, which is all any caller holds it for.
    (!at.is_null()).then(|| unsafe { CStr::from_ptr(at) })
}

/// The `Shared` an operation's context names.
fn shared<'a>(context: *mut c_void) -> &'a mut Shared {
    // SAFETY: every operation is started with its `Discovery`'s `Shared` as the context, boxed so
    // it never moves and freed only after the connection is deallocated, and callbacks run only
    // inside `DNSServiceProcessResult` on the loop's thread, while nothing else borrows it.
    unsafe { &mut *context.cast::<Shared>() }
}

extern "C" fn registered(
    _: Ref,
    _: u32,
    error: i32,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    context: *mut c_void,
) {
    if error != 0 {
        shared(context).fail();
    }
}

extern "C" fn browsed(
    _: Ref,
    flags: u32,
    interface: u32,
    error: i32,
    name: *const c_char,
    _: *const c_char,
    domain: *const c_char,
    context: *mut c_void,
) {
    let shared = shared(context);
    if error != 0 {
        shared.fail();
        return;
    }
    if let (Some(name), Some(domain)) = (text(name), text(domain)) {
        shared.browsed(flags, interface, name, domain);
    }
}

extern "C" fn resolved(
    op: Ref,
    _: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    host: *const c_char,
    port: u16,
    txt_len: u16,
    txt: *const u8,
    context: *mut c_void,
) {
    let shared = shared(context);
    let txt = if txt.is_null() {
        &[][..]
    } else {
        // SAFETY: mDNSResponder hands the TXT record as `txt_len` bytes at `txt`, live through
        // the callback.
        unsafe { std::slice::from_raw_parts(txt, usize::from(txt_len)) }
    };
    let host = if error == 0 { text(host) } else { None };
    shared.resolved(op, host, port, txt);
}

extern "C" fn addressed(
    op: Ref,
    flags: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    address: *const libc::sockaddr,
    _: u32,
    context: *mut c_void,
) {
    if error == 0 {
        // SAFETY: mDNSResponder hands an address lookup's answer as a whole socket address of
        // its family, live through the callback.
        let address = unsafe { ip(address) };
        shared(context).addressed(op, flags, address);
    }
}

/// The advertisement and the browse, on one connection to mDNSResponder.
pub struct Discovery {
    shared: *mut Shared,
    token: Token,
    port: u16,
    record: Vec<u8>,
    ready: bool,
}

impl Discovery {
    /// Advertises `key` at the endpoint's UDP `port` and browses for its peers, the connection's
    /// socket registered with `registry` under `token`. The first event is `Browsed`.
    pub fn open(registry: &Registry, token: Token, key: Key, port: u16) -> io::Result<Self> {
        let shared = Box::into_raw(Box::new(Shared {
            own: key,
            wanted: BTreeSet::new(),
            context: std::ptr::null_mut(),
            conn: Conn::Down,
            next: 0,
            instances: BTreeMap::new(),
            named: BTreeMap::new(),
            ops: BTreeMap::new(),
            keys: BTreeMap::new(),
            dirty: BTreeSet::new(),
            doomed: Vec::new(),
            seen: Vec::new(),
        }));
        // SAFETY: the box just made, which nothing else holds yet.
        unsafe { (*shared).context = shared.cast() };
        let mut discovery = Self {
            shared,
            token,
            port,
            record: record(&key),
            ready: false,
        };
        discovery.start(registry)?;
        Ok(discovery)
    }

    fn shared(&mut self) -> &mut Shared {
        // SAFETY: `shared` is this discovery's own box, freed only in its drop; no callback runs
        // while the borrow lasts, since callbacks run only inside `turn`'s processing, which
        // borrows nothing of it.
        unsafe { &mut *self.shared }
    }

    /// Opens the connection, registers the advertisement and starts the browse.
    fn start(&mut self, registry: &Registry) -> io::Result<()> {
        let context = self.shared.cast::<c_void>();
        let port = self.port;
        let label = CString::new(self.shared().own.label()).map_err(io::Error::other)?;
        let txt_len = u16::try_from(self.record.len()).map_err(io::Error::other)?;
        let txt = self.record.as_ptr().cast();
        let mut conn: Ref = std::ptr::null_mut();
        // SAFETY: `conn` receives the connection's reference, deallocated in `stop`.
        if unsafe { DNSServiceCreateConnection(&raw mut conn) } != 0 {
            return Err(io::Error::other("mDNSResponder refused a connection"));
        }
        // SAFETY: `conn` is the live connection just created.
        let fd = unsafe { DNSServiceRefSockFD(conn) };
        self.shared().conn = Conn::Up {
            conn,
            fd,
            browse: None,
        };
        let mut advertised = conn;
        // SAFETY: the registration starts from the shared connection, the strings and the record
        // live through the call, and the context is this discovery's `Shared`.
        let registered = unsafe {
            DNSServiceRegister(
                &raw mut advertised,
                SHARE_CONNECTION,
                0,
                label.as_ptr(),
                SERVICE.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                port.to_be(),
                txt_len,
                txt,
                registered,
                context,
            ) == 0
        };
        if !registered || fd < 0 || !self.shared().browse() {
            self.stop(registry);
            return Err(io::Error::other("mDNSResponder refused the browse"));
        }
        registry.register(&mut SourceFd(&fd), self.token, Interest::READABLE)?;
        self.ready = true;
        Ok(())
    }

    /// Ends every operation, deallocating the connection with them, and forgets every instance.
    fn stop(&mut self, registry: &Registry) {
        let shared = self.shared();
        let conn = std::mem::replace(&mut shared.conn, Conn::Down);
        for doomed in shared.doomed.drain(..) {
            // SAFETY: a subordinate reference of the live connection, deallocated once.
            unsafe { DNSServiceRefDeallocate(doomed) };
        }
        if let Conn::Up { conn, fd, .. } | Conn::Failed { conn, fd } = conn {
            if fd >= 0 {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a socket the poll no longer holds needs no deregistration"
                )]
                registry.deregister(&mut SourceFd(&fd)).ok();
            }
            // SAFETY: the connection, deallocated once; its subordinate references go with it.
            unsafe { DNSServiceRefDeallocate(conn) };
        }
        shared.instances.clear();
        shared.named.clear();
        shared.ops.clear();
        shared.keys.clear();
        shared.dirty.clear();
    }

    /// Whether `token` is the connection's socket; marks it ready.
    pub fn ready(&mut self, token: Token) -> bool {
        if token != self.token {
            return false;
        }
        self.ready = true;
        true
    }

    /// Processes what mDNSResponder sent until its socket has nothing more, then reports the
    /// keys whose addresses changed. A connection that failed is opened again, its browse
    /// starting over.
    pub fn turn(&mut self, registry: &Registry) {
        if !std::mem::take(&mut self.ready) {
            return;
        }
        while let Conn::Up { conn, fd, .. } = self.shared().conn {
            // SAFETY: the live connection, its socket readable; the callbacks it runs reach
            // `Shared` through their context while nothing here borrows it.
            if unsafe { DNSServiceProcessResult(conn) } != 0 {
                self.shared().fail();
            }
            let shared = self.shared();
            for doomed in shared.doomed.drain(..) {
                // SAFETY: a subordinate reference whose callback has returned, deallocated once.
                unsafe { DNSServiceRefDeallocate(doomed) };
            }
            if !readable(fd) {
                break;
            }
        }
        self.shared().report();
        if matches!(self.shared().conn, Conn::Failed { .. }) {
            self.restart(registry);
        }
    }

    /// The keys this device wants to dial moved, `add` wanted and `drop` no more, the
    /// advertisement untouched: each dropped key's instances end, its addresses reported gone,
    /// and the running browse, which reported every instance once already, resolves each added
    /// key's instance by its name, the key's label in `local.` on every interface
    /// (docs/spec/sync/peers.yaml, Advertised). A set that was empty starts the browse instead,
    /// and one left empty ends it.
    pub fn browse(&mut self, registry: &Registry, add: &[Key], drop: &[Key]) {
        let shared = self.shared();
        for key in drop {
            if !shared.wanted.remove(key) {
                continue;
            }
            for id in shared.keys.get(key).cloned().unwrap_or_default() {
                shared.forget(id);
            }
            if let Ok(label) = CString::new(key.label())
                && let Some(id) = shared.named.get(&(label, 0, LOCAL.to_owned())).copied()
            {
                shared.forget(id);
            }
            shared.dirty.insert(*key);
        }
        let idle = shared.wanted.is_empty();
        let own = shared.own;
        let added: Vec<Key> = add
            .iter()
            .copied()
            .filter(|key| *key != own && shared.wanted.insert(*key))
            .collect();
        if matches!(shared.conn, Conn::Down) {
            return self.restart(registry);
        }
        if shared.wanted.is_empty() {
            if let Conn::Up { browse, .. } = &mut shared.conn
                && let Some(browse) = browse.take()
            {
                shared.drop_op(browse);
            }
        } else if idle {
            if !shared.browse() {
                return self.restart(registry);
            }
        } else {
            for key in added {
                if let Ok(label) = CString::new(key.label()) {
                    shared.resolve((label, 0, LOCAL.to_owned()));
                }
            }
        }
        shared.report();
        for doomed in shared.doomed.drain(..) {
            // SAFETY: a subordinate reference of the live connection, outside any callback,
            // deallocated once.
            unsafe { DNSServiceRefDeallocate(doomed) };
        }
    }

    /// The network changed: the browse starts over, so what it finds is the new network's.
    pub fn network_changed(&mut self, registry: &Registry) {
        self.restart(registry);
    }

    fn restart(&mut self, registry: &Registry) {
        self.stop(registry);
        #[expect(
            clippy::unused_result_ok,
            reason = "a connection mDNSResponder refuses stays down until the next network change"
        )]
        self.start(registry).ok();
    }

    /// What the last turns found, in order.
    pub fn seen(&mut self) -> std::vec::Drain<'_, Seen> {
        self.shared().seen.drain(..)
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let shared = self.shared();
        for doomed in shared.doomed.drain(..) {
            // SAFETY: as in `stop`.
            unsafe { DNSServiceRefDeallocate(doomed) };
        }
        if let Conn::Up { conn, .. } | Conn::Failed { conn, .. } =
            std::mem::replace(&mut shared.conn, Conn::Down)
        {
            // SAFETY: as in `stop`.
            unsafe { DNSServiceRefDeallocate(conn) };
        }
        // SAFETY: `shared` came from `Box::into_raw` in `open`, and no operation that could call
        // back with it is left.
        drop(unsafe { Box::from_raw(self.shared) });
    }
}

/// Whether `fd` has more to read now: a poll that waits for nothing.
fn readable(fd: RawFd) -> bool {
    let mut polled = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one `pollfd` it owns, and a zero timeout, so it returns at once.
    unsafe { libc::poll(&raw mut polled, 1, 0) > 0 && polled.revents & libc::POLLIN != 0 }
}
