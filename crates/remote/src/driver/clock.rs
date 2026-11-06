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

/// How every host's reason begins for a socket that failed, or closed with no reason of the
/// deployment's: `websocket error` or `websocket closed`.
pub(crate) const SOCKET_FAILED: &str = "websocket ";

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

/// Where the reconnect clock stands: clear, armed (its instant unset while the network is down,
/// which only the network coming up ends), or fired and not yet synced past what failed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Clear,
    Armed {
        at: Option<f64>,
    },
    Fired,
}

/// Convex's reconnect backoff: the first wait by how the last connection ended, doubled for each
/// failure in a row up to [`Clocks::LONGEST_MS`], jittered by up to half either way from the core's
/// entropy. It counts failures until the session syncs past them (`hasSyncedPastLastReconnect`),
/// runs only while the network is up, and outlives the replication client that armed it, so a
/// client started after one that failed waits its turn.
#[derive(Debug)]
pub(crate) struct Reconnect {
    failures: u32,
    armed: Phase,
    online: bool,
}

impl Default for Reconnect {
    fn default() -> Self {
        Self {
            failures: 0,
            armed: Phase::Clear,
            online: true,
        }
    }
}

impl Reconnect {
    pub(crate) const fn online(&self) -> bool {
        self.online
    }

    pub(crate) const fn failures(&self) -> u32 {
        self.failures
    }

    pub(crate) fn armed(&self) -> bool {
        matches!(self.armed, Phase::Armed { .. })
    }

    /// The instant it fires at, while it runs.
    pub(crate) const fn at(&self) -> Option<f64> {
        match self.armed {
            Phase::Armed { at } => at,
            Phase::Clear | Phase::Fired => None,
        }
    }

    /// A wait on the clock began: unless it is armed, it counts a failure and runs for the next
    /// backoff. While the network is down it waits for the network instead, counting nothing.
    pub(crate) fn arm(&mut self, now: Time, close: Close, entropy: &mut Entropy) {
        if self.armed() {
            return;
        }
        if !self.online {
            self.armed = Phase::Armed { at: None };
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
        self.armed = Phase::Armed {
            at: Some(now.mono_ms() + wait + jitter),
        };
    }

    /// Whether its instant has come: if so it fires.
    pub(crate) fn due(&mut self, now: Time) -> bool {
        let due = self.at().is_some_and(|at| at <= now.mono_ms());
        if due {
            self.armed = Phase::Fired;
        }
        due
    }

    /// It fired, or the network came up, which ends the wait at once.
    pub(crate) fn fired(&mut self) {
        if self.armed() {
            self.armed = Phase::Fired;
        }
    }

    /// Everything that failed has succeeded since it fired: its failures start over.
    pub(crate) fn synced(&mut self) {
        if self.armed == Phase::Fired {
            self.armed = Phase::Clear;
            self.failures = 0;
        }
    }

    /// Whether it fired and has not yet seen the session sync past what failed.
    pub(crate) fn unsynced(&self) -> bool {
        self.armed == Phase::Fired
    }

    /// The host's network went up or down; down stops the clock until it comes up.
    pub(crate) fn network(&mut self, online: bool) {
        self.online = online;
        if !online && self.armed() {
            self.armed = Phase::Armed { at: None };
        }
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
    Listening {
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
        *self = Self::Listening {
            socket,
            since: now.mono_ms(),
        };
    }

    /// Whether a frame waits in the core's queue: one does, and the clock holds; none does any
    /// more, and the core waits on the socket again from `now`.
    pub(crate) const fn queued(&mut self, waiting: bool, now: Time) {
        match *self {
            Self::Listening { socket, .. } if waiting => *self = Self::Held { socket },
            Self::Held { socket } if !waiting => self.heard(socket, now),
            Self::Off | Self::Listening { .. } | Self::Held { .. } => {}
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
            Self::Listening { since, .. } => Some(since + Clocks::SILENCE_MS as f64),
            Self::Off | Self::Held { .. } => None,
        }
    }

    /// The socket silent too long by `now`, if it is.
    pub(crate) fn due(&self, now: Time) -> Option<u32> {
        match *self {
            Self::Listening { socket, .. } if self.at().is_some_and(|at| at <= now.mono_ms()) => {
                Some(socket)
            }
            Self::Off | Self::Listening { .. } | Self::Held { .. } => None,
        }
    }
}
