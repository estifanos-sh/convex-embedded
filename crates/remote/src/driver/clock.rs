//! The clocks Principle 3 leaves, each Convex's own (convex-js `WebSocketManager`): the core does
//! all their arithmetic and names the earliest instant it must be woken at, and its host keeps one
//! timer at that instant (AGENTS.md, Principle 3).

use value::{Clocks, Entropy, Time};

/// Why the core asks to be woken. Principle 3 leaves exactly these three clocks: a fourth is a new
/// variant here, and a change of that law.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The reconnect backoff, while the network is up and the deployment out of reach.
    Reconnect,
    /// The inactivity close of a socket the core waits on for a frame.
    Silence,
    /// The time the application scheduled a job, or an action asleep, for.
    Scheduled,
}

/// The monotonic instant, in milliseconds, the core asks to be woken at, and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wake {
    pub at: f64,
    pub cause: Cause,
}

impl Wake {
    /// The earlier of two wakes.
    #[must_use]
    pub fn min(this: Option<Self>, other: Option<Self>) -> Option<Self> {
        match (this, other) {
            (Some(this), Some(other)) => Some(if other.at < this.at { other } else { this }),
            (this, None) => this,
            (None, other) => other,
        }
    }
}

/// The reason a host gives when a frame could not be sent: the client closes the socket itself, as
/// Convex's `closeAndReconnect("FailedToSendMessage")` does.
pub const SEND_FAILED: &str = "FailedToSendMessage";

/// How the session's last connection ended, which picks the reconnect backoff's first wait as
/// Convex's `nextBackoff` does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Close {
    /// The client closed it: a protocol failure or the silence close (reason `"client"`).
    Client,
    /// It failed for a reason Convex does not classify, or a lane's round trip failed.
    #[default]
    Unknown,
    /// The deployment closed it for a reason Convex classifies, which waits this first.
    Server(u64),
}

impl Close {
    /// The close a socket reported for `reason`: a reason starting with a key of Convex's
    /// `serverDisconnectErrors` waits that key's first wait, any other Convex's default.
    pub(crate) fn reported(reason: &str) -> Self {
        if reason.starts_with(SEND_FAILED) {
            return Self::Client;
        }
        Clocks::CLOSES
            .iter()
            .find(|(prefix, _)| reason.starts_with(prefix))
            .map_or(Self::Unknown, |(_, first)| Self::Server(*first))
    }

    const fn first_ms(self) -> u64 {
        match self {
            Self::Client => Clocks::CLIENT_MS,
            Self::Unknown => Clocks::FIRST_MS,
            Self::Server(first) => first,
        }
    }
}

/// Where the reconnect clock stands while the network is up: clear, running to its instant, or
/// fired and not yet synced past what failed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Clear,
    Armed { at: f64 },
    Fired,
}

/// Where it stands while the network is down: a wait on it has no instant, and only the network
/// coming up ends it (docs/spec/mutations/online.yaml, Offline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rest {
    Clear,
    Owed,
    Fired,
}

/// The host's network, and the clock's phase under it: one value, so no instant runs offline.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Network {
    Up(Phase),
    Down(Rest),
}

/// Convex's reconnect backoff: the first wait by how the last connection ended, doubled for each
/// failure in a row up to [`Clocks::LONGEST_MS`], jittered by up to half either way from the core's
/// entropy. It counts failures until the session syncs past them (`hasSyncedPastLastReconnect`),
/// runs only while the network is up, and outlives the replication client that armed it, so a
/// client started after one that failed waits its turn.
#[derive(Debug)]
pub(crate) struct Reconnect {
    failures: u32,
    network: Network,
}

impl Default for Reconnect {
    fn default() -> Self {
        Self {
            failures: 0,
            network: Network::Up(Phase::Clear),
        }
    }
}

impl Reconnect {
    pub(crate) const fn online(&self) -> bool {
        matches!(self.network, Network::Up(_))
    }

    pub(crate) const fn failures(&self) -> u32 {
        self.failures
    }

    pub(crate) const fn armed(&self) -> bool {
        matches!(
            self.network,
            Network::Up(Phase::Armed { .. }) | Network::Down(Rest::Owed)
        )
    }

    /// The instant it fires at, while it runs.
    pub(crate) const fn at(&self) -> Option<f64> {
        match self.network {
            Network::Up(Phase::Armed { at }) => Some(at),
            Network::Up(Phase::Clear | Phase::Fired) | Network::Down(_) => None,
        }
    }

    /// A wait on the clock began: unless it is armed, it counts a failure and runs for the next
    /// backoff. While the network is down it waits for the network instead, counting nothing.
    pub(crate) fn arm(&mut self, now: Time, close: Close, entropy: &mut Entropy) {
        if self.armed() {
            return;
        }
        if let Network::Down(_) = self.network {
            self.network = Network::Down(Rest::Owed);
            return;
        }
        let doubled = close
            .first_ms()
            .saturating_mul(1_u64 << self.failures.min(30));
        self.failures = self.failures.saturating_add(1);
        #[expect(
            clippy::cast_precision_loss,
            reason = "a wait of at most Clocks::LONGEST_MS milliseconds"
        )]
        let wait = doubled.min(Clocks::LONGEST_MS) as f64;
        let jitter = wait * (unit(entropy) - 0.5);
        self.network = Network::Up(Phase::Armed {
            at: now.mono_ms() + wait + jitter,
        });
    }

    /// Whether its instant has come: if so it fires.
    pub(crate) fn due(&mut self, now: Time) -> bool {
        let due = self.at().is_some_and(|at| at <= now.mono_ms());
        if due {
            self.network = Network::Up(Phase::Fired);
        }
        due
    }

    /// It fired, or the network came up, which ends the wait at once.
    pub(crate) const fn fired(&mut self) {
        self.network = match self.network {
            Network::Up(Phase::Armed { .. }) => Network::Up(Phase::Fired),
            Network::Down(Rest::Owed) => Network::Down(Rest::Fired),
            network @ (Network::Up(Phase::Clear | Phase::Fired)
            | Network::Down(Rest::Clear | Rest::Fired)) => network,
        };
    }

    /// Everything that failed has succeeded since it fired: its failures start over.
    pub(crate) const fn synced(&mut self) {
        match self.network {
            Network::Up(Phase::Fired) => self.network = Network::Up(Phase::Clear),
            Network::Down(Rest::Fired) => self.network = Network::Down(Rest::Clear),
            Network::Up(Phase::Clear | Phase::Armed { .. })
            | Network::Down(Rest::Clear | Rest::Owed) => return,
        }
        self.failures = 0;
    }

    /// Whether it fired and has not yet seen the session sync past what failed.
    pub(crate) const fn unsynced(&self) -> bool {
        matches!(
            self.network,
            Network::Up(Phase::Fired) | Network::Down(Rest::Fired)
        )
    }

    /// The host's network went up or down. Down stops the clock until it comes up; up ends a wait
    /// on it at once, as Convex's client's `tryReconnectImmediately` does.
    pub(crate) const fn network(&mut self, online: bool) {
        self.network = match (online, self.network) {
            (true, Network::Down(Rest::Clear)) => Network::Up(Phase::Clear),
            (true, Network::Down(Rest::Owed | Rest::Fired)) => Network::Up(Phase::Fired),
            (false, Network::Up(Phase::Clear)) => Network::Down(Rest::Clear),
            (false, Network::Up(Phase::Armed { .. })) => Network::Down(Rest::Owed),
            (false, Network::Up(Phase::Fired)) => Network::Down(Rest::Fired),
            (true, network @ Network::Up(_)) | (false, network @ Network::Down(_)) => network,
        };
    }
}

/// A uniform draw from `[0, 1)`: the top 53 bits of the entropy's next block.
fn unit(entropy: &mut Entropy) -> f64 {
    let block = entropy.read();
    let mut bits = [0; 8];
    bits.copy_from_slice(&block[..8]);
    #[expect(
        clippy::cast_precision_loss,
        reason = "53 bits, which an f64 holds exactly"
    )]
    let unit = (u64::from_le_bytes(bits) >> 11) as f64 / 9_007_199_254_740_992.0;
    unit
}

/// The inactivity close of the session's socket (`serverInactivityThreshold`), measured only while
/// the core waits on that socket for a frame: from its connect, its open and each frame it takes,
/// held while a frame waits in the core's queue, so a frame backpressure keeps back is never
/// silence.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Silence {
    #[default]
    Off,
    Live {
        socket: u32,
        since: f64,
    },
    Held {
        socket: u32,
    },
}

impl Silence {
    /// The session began waiting on `socket`: it connects, opened, or a frame of it was taken.
    pub(crate) const fn heard(&mut self, socket: u32, now: Time) {
        *self = Self::Live {
            socket,
            since: now.mono_ms(),
        };
    }

    /// Whether a frame waits in the core's queue: one does, and the clock holds; none does any
    /// more, and the core waits on the socket again from `now`.
    pub(crate) const fn queued(&mut self, waiting: bool, now: Time) {
        match *self {
            Self::Live { socket, .. } if waiting => *self = Self::Held { socket },
            Self::Held { socket } if !waiting => self.heard(socket, now),
            Self::Off | Self::Live { .. } | Self::Held { .. } => {}
        }
    }

    pub(crate) const fn off(&mut self) {
        *self = Self::Off;
    }

    /// The instant the socket has been silent too long at, while the core waits on it.
    #[expect(
        clippy::cast_precision_loss,
        reason = "Clocks::SILENCE_MS is a minute of milliseconds"
    )]
    pub(crate) const fn at(&self) -> Option<f64> {
        match *self {
            Self::Live { since, .. } => Some(since + Clocks::SILENCE_MS as f64),
            Self::Off | Self::Held { .. } => None,
        }
    }

    /// The socket silent too long by `now`, if it is.
    pub(crate) fn due(&self, now: Time) -> Option<u32> {
        match *self {
            Self::Live { socket, .. } if self.at().is_some_and(|at| at <= now.mono_ms()) => {
                Some(socket)
            }
            Self::Off | Self::Live { .. } | Self::Held { .. } => None,
        }
    }
}
