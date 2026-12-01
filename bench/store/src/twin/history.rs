//! A history as the TypeScript oracle draws it (`packages/embedded/bench/oracle/history.ts`):
//! the same splitmix32 stream and the same draw, so a seed names the same history on both sides,
//! and the same replay JSON. The twin's own steps (`crash`, `reopen`, `reconnect`) are drawn
//! after, from a second stream of the same seed, between the drawn steps: the TypeScript oracle
//! has no device store to crash, and its histories are the twin's with those removed. A third
//! stream of the seed turns half the texts rich and half the objects papers (`Kind::Rich`,
//! `Kind::Paper`), which the TypeScript oracle does not draw: their histories are the TypeScript's
//! of a text or an object, half of them unstarted. Half the unstarted histories take a `move` in
//! their first third, a plain write the twin draws, so the field starts from a value the devices'
//! seeds are not of and their landings re-key (docs/spec/fields/log.yaml, Unlanded). A fourth
//! stream draws what a device's call meets on the wire: a `fly` puts a device's unsent records on
//! the wire, the deployment commits them at once and their answer lands only at that device's next
//! push, sync, crash or reopen, so it writes on before the answer lands; a `session` has a device
//! join a peer session at a member's place or leave it (docs/spec/sync/peers.yaml, Placed); and a
//! born history, the row inserted by device 1's first call, which holds the field bare
//! (docs/spec/fields/log.yaml, Born), that device writing on before the bare answer lands. A
//! fifth stream peers half the started histories, every device a member of one session, and
//! draws `frame` steps between them: a device's frames go out stamped and reach another member
//! out of order or again (docs/spec/sync/peers.yaml, Stamp, Placed, Released). A sixth stream
//! draws, in a history not peered, a power cut after a device's push or call on the wire, which
//! takes the device back to what its last fence synced, the deployment having admitted what it
//! sent since, then a write of that device, which takes the counter of a record the cut took
//! back, and its push (docs/spec/sync/reclaim.yaml, Taken). A peered history draws none yet: the
//! twin does not model when a member lets go of a placed record such a cut took back from its
//! author, which no push ever decides (docs/spec/sync/reclaim.yaml, Peered).

use serde_json::{Value as Json, json};

use super::Kind;
use super::values::KEYS;

/// splitmix32: one seed, one stream.
pub(super) struct Random(u32);

impl Random {
    pub(super) const fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub(super) fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9);
        let mut z = self.0;
        z = (z ^ (z >> 16)).wrapping_mul(0x85eb_ca6b);
        z = (z ^ (z >> 13)).wrapping_mul(0xc2b2_ae35);
        f64::from(z ^ (z >> 16)) / 4_294_967_296.0
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a draw below a small count"
    )]
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64).floor() as usize
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Write {
        d: usize,
        pick: f64,
        at: f64,
        run: f64,
    },
    Push {
        d: usize,
        stale: u32,
    },
    Refuse {
        d: usize,
        pick: f64,
        at: f64,
    },
    Hosted {
        pick: f64,
        at: f64,
        stale: u32,
    },
    Plain {
        pick: f64,
        at: f64,
    },
    Settle,
    Sync {
        d: usize,
    },
    Offline {
        d: usize,
    },
    Online {
        d: usize,
    },
    /// The device's process ends without a close; its store opens again.
    Crash {
        d: usize,
    },
    /// The device's store closes and opens again.
    Reopen {
        d: usize,
    },
    /// The device loses power: its store keeps what its last fence synced, and opens again
    /// (docs/spec/storage/durability.md, Commit).
    Cut {
        d: usize,
    },
    /// The device's call reaches the deployment, the answer is lost with the socket, and the
    /// call goes again on the next one.
    Reconnect {
        d: usize,
    },
    /// A plain mutation's write, as `Plain`, the twin draws so a field not started starts from
    /// a value the devices' seeds are not of.
    Move {
        pick: f64,
        at: f64,
    },
    /// The device's unsent records go on the wire in one call, which the deployment commits at
    /// once; its answer lands at the device's next push, sync, crash or reopen.
    Fly {
        d: usize,
    },
    /// The device joins a peer session at member `place`, or leaves it: its unindexed writer
    /// folds under the place's index while it is a member (docs/spec/sync/peers.yaml, Placed).
    Session {
        d: usize,
        place: Option<u32>,
    },
    /// Device `from` sends its own records' frames in counter order, each stamped at its first
    /// send, and one frame of it already sent reaches device `to`: an undelivered one drawn at
    /// `pick`, so frames arrive out of order, or below `DUPLICATE` one `to` placed already
    /// (docs/spec/sync/peers.yaml, Stamp, Placed).
    Frame {
        from: usize,
        to: usize,
        pick: f64,
    },
}

impl Step {
    pub(super) const fn device(&self) -> Option<usize> {
        match self {
            Self::Write { d, .. }
            | Self::Push { d, .. }
            | Self::Refuse { d, .. }
            | Self::Sync { d }
            | Self::Offline { d }
            | Self::Online { d }
            | Self::Crash { d }
            | Self::Reopen { d }
            | Self::Cut { d }
            | Self::Reconnect { d }
            | Self::Fly { d }
            | Self::Session { d, .. }
            | Self::Frame { from: d, .. } => Some(*d),
            Self::Hosted { .. } | Self::Plain { .. } | Self::Move { .. } | Self::Settle => None,
        }
    }

    const fn with(&self, d: usize) -> Self {
        match *self {
            Self::Write { pick, at, run, .. } => Self::Write { d, pick, at, run },
            Self::Push { stale, .. } => Self::Push { d, stale },
            Self::Refuse { pick, at, .. } => Self::Refuse { d, pick, at },
            Self::Sync { .. } => Self::Sync { d },
            Self::Offline { .. } => Self::Offline { d },
            Self::Online { .. } => Self::Online { d },
            Self::Crash { .. } => Self::Crash { d },
            Self::Reopen { .. } => Self::Reopen { d },
            Self::Cut { .. } => Self::Cut { d },
            Self::Reconnect { .. } => Self::Reconnect { d },
            Self::Fly { .. } => Self::Fly { d },
            Self::Session { place, .. } => Self::Session { d, place },
            Self::Frame { to, pick, .. } => Self::Frame { from: d, to, pick },
            Self::Hosted { pick, at, stale } => Self::Hosted { pick, at, stale },
            Self::Plain { pick, at } => Self::Plain { pick, at },
            Self::Move { pick, at } => Self::Move { pick, at },
            Self::Settle => Self::Settle,
        }
    }

    pub(super) fn line(&self) -> String {
        let f = |n: f64| format!("{n:.3}");
        match self {
            Self::Write { d, pick, at, run } => format!(
                "write d{} pick={} at={} run={}",
                d + 1,
                f(*pick),
                f(*at),
                if *run < 0.7 {
                    "as"
                } else if *run >= 0.9 {
                    "kept"
                } else {
                    "more"
                }
            ),
            Self::Refuse { d, pick, at } => {
                format!("refuse d{} pick={} at={}", d + 1, f(*pick), f(*at))
            }
            Self::Push { d, stale } => format!("push d{} stale={stale}", d + 1),
            Self::Hosted { pick, at, stale } => {
                format!("hosted pick={} at={} stale={stale}", f(*pick), f(*at))
            }
            Self::Plain { pick, at } => format!("plain pick={} at={}", f(*pick), f(*at)),
            Self::Move { pick, at } => format!("move pick={} at={}", f(*pick), f(*at)),
            Self::Settle => "settle".to_owned(),
            Self::Sync { d } => format!("sync d{}", d + 1),
            Self::Offline { d } => format!("offline d{}", d + 1),
            Self::Online { d } => format!("online d{}", d + 1),
            Self::Crash { d } => format!("crash d{}", d + 1),
            Self::Reopen { d } => format!("reopen d{}", d + 1),
            Self::Cut { d } => format!("cut d{}", d + 1),
            Self::Reconnect { d } => format!("reconnect d{}", d + 1),
            Self::Fly { d } => format!("fly d{}", d + 1),
            Self::Session { d, place } => match place {
                Some(place) => format!("session d{} joins at {place}", d + 1),
                None => format!("session d{} leaves", d + 1),
            },
            Self::Frame { from, to, pick } => {
                format!("frame d{} to d{} pick={}", from + 1, to + 1, f(*pick))
            }
        }
    }

    fn encode(&self) -> Json {
        match self {
            Self::Write { d, pick, at, run } => {
                json!({"t": "write", "d": d, "pick": pick, "at": at, "run": run})
            }
            Self::Refuse { d, pick, at } => json!({"t": "refuse", "d": d, "pick": pick, "at": at}),
            Self::Push { d, stale } => json!({"t": "push", "d": d, "stale": stale}),
            Self::Hosted { pick, at, stale } => {
                json!({"t": "hosted", "pick": pick, "at": at, "stale": stale})
            }
            Self::Plain { pick, at } => json!({"t": "plain", "pick": pick, "at": at}),
            Self::Move { pick, at } => json!({"t": "move", "pick": pick, "at": at}),
            Self::Settle => json!({"t": "settle"}),
            Self::Sync { d } => json!({"t": "sync", "d": d}),
            Self::Offline { d } => json!({"t": "offline", "d": d}),
            Self::Online { d } => json!({"t": "online", "d": d}),
            Self::Crash { d } => json!({"t": "crash", "d": d}),
            Self::Reopen { d } => json!({"t": "reopen", "d": d}),
            Self::Cut { d } => json!({"t": "cut", "d": d}),
            Self::Reconnect { d } => json!({"t": "reconnect", "d": d}),
            Self::Fly { d } => json!({"t": "fly", "d": d}),
            Self::Session { d, place } => json!({"t": "session", "d": d, "place": place}),
            Self::Frame { from, to, pick } => {
                json!({"t": "frame", "d": from, "to": to, "pick": pick})
            }
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a replay's small counts"
    )]
    fn decode(step: &Json) -> Option<Self> {
        let number = |key: &str| step.get(key).and_then(Json::as_f64).unwrap_or(0.0);
        let d = number("d") as usize;
        let (pick, at, stale) = (number("pick"), number("at"), number("stale") as u32);
        Some(match step.get("t")?.as_str()? {
            "write" => Self::Write {
                d,
                pick,
                at,
                run: number("run"),
            },
            "refuse" => Self::Refuse { d, pick, at },
            "push" => Self::Push { d, stale },
            "hosted" => Self::Hosted { pick, at, stale },
            "plain" => Self::Plain { pick, at },
            "move" => Self::Move { pick, at },
            "settle" => Self::Settle,
            "sync" => Self::Sync { d },
            "offline" => Self::Offline { d },
            "online" => Self::Online { d },
            "crash" => Self::Crash { d },
            "reopen" => Self::Reopen { d },
            "cut" => Self::Cut { d },
            "reconnect" => Self::Reconnect { d },
            "fly" => Self::Fly { d },
            "session" => Self::Session {
                d,
                place: step
                    .get("place")
                    .and_then(Json::as_f64)
                    .map(|place| place as u32),
            },
            "frame" => Self::Frame {
                from: d,
                to: number("to") as usize,
                pick,
            },
            _ => return None,
        })
    }
}

/// What a write's replayed handler writes at its push (`history.ts`, `decodeHandler`): its
/// record's value, more drawn at `pick` and `at` over what the record's ops render, or what it
/// read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Handler {
    As,
    More { pick: f64, at: f64 },
    Kept,
}

impl Handler {
    pub(super) fn decode(run: f64) -> Self {
        if run < 0.7 {
            return Self::As;
        }
        if run >= 0.9 {
            return Self::Kept;
        }
        let scaled = (run - 0.7) / 0.2;
        Self::More {
            pick: scaled,
            at: (scaled * 7.31) % 1.0,
        }
    }
}

#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "a replay's drawn flags, each a field of its JSON"
)]
pub(super) struct History {
    pub seed: u32,
    pub kind: Kind,
    pub size: usize,
    pub devices: usize,
    pub steps: Vec<Step>,
    pub unstarted: bool,
    /// `history.ts`, `named`: the row's first value names its list and tree items by `_id`.
    pub named: bool,
    /// `history.ts`, `keys`: how many keys a map draws from.
    pub keys: usize,
    /// The row inserted by device 1's first call, which holds the field bare
    /// (docs/spec/fields/log.yaml, Born): the twin's own, as its `fly`, `session` and born steps.
    pub born: bool,
    /// Device 1's place in a peer session from the start (docs/spec/sync/peers.yaml, Placed).
    pub session: Option<u32>,
    /// Every device a member of one peer session from the start, device `d` at place `d`, and
    /// `frame` steps drawn between the others: the twin's own, from a fifth stream of the seed.
    pub peered: bool,
}

pub(super) const SIZES: [usize; 5] = [0, 5, 40, 400, 3000];
const KINDS: [Kind; 5] = [Kind::Text, Kind::List, Kind::Tree, Kind::Map, Kind::Object];
/// Every kind a replay names: the TypeScript's and the twin's own.
const NAMED: [Kind; 7] = [
    Kind::Text,
    Kind::List,
    Kind::Tree,
    Kind::Map,
    Kind::Object,
    Kind::Rich,
    Kind::Paper,
];
const STALE: [u32; 5] = [0, 0, 1, 2, 4];
/// `history.ts`, `WIDE`: the keys a wide map draws from, past four.
const WIDE: [usize; 2] = [16, 64];
/// The twin's own steps: one before a drawn step this often.
const DEVICE_STEPS: f64 = 0.15;
/// A `fly` before a drawn step this often, and a `session` step this often.
const FLY: f64 = 0.12;
const SESSION: f64 = 0.04;
/// Born histories this often, their rows small enough that a later write lands on an item an
/// earlier one inserted.
const BORN: f64 = 0.3;
const BORN_SIZES: [usize; 3] = [0, 5, 40];
/// A peer session holds 2 to 8 members: a place among them.
const PLACES: usize = 8;
/// Started histories peered this often, and a `frame` before a drawn step of one this often.
const PEERED: f64 = 0.5;
const FRAME: f64 = 0.6;
/// A peered history's device writes and pushes first this often, which registers its store, and
/// two such devices other than a third cross this often: each writes one drawn write over the
/// same view, the higher place framing first, so the third places the lower place's at the
/// higher stamp (docs/spec/sync/peers.yaml, Placed).
const REGISTERED: f64 = 0.8;
const CROSSED: f64 = 0.5;
/// A registered device writes again and frames it to another, which writes over it this many
/// times and pushes before the author does, so its push waits on the placed record
/// (docs/spec/sync/peers.yaml, Waited).
const OVER: usize = 4;

/// A `frame` delivers one its member placed already below this pick.
pub(super) const DUPLICATE: f64 = 0.25;
/// A power cut after a device's push or call on the wire this often.
const CUT: f64 = 0.2;
/// A cut after a push follows the device's records on the wire, one answered replaced, this often.
const WRONGED: f64 = 0.5;
/// A write's `run` its handler takes as writing more than its ops (`Handler::More`).
const REPLACED: f64 = 0.8;

impl History {
    /// `history.ts`, `Histories.draw`, word for word, then the twin's own steps.
    pub(super) fn draw(seed: u32) -> Self {
        let mut random = Random::new(seed);
        let kind = KINDS[random.below(KINDS.len()) % KINDS.len()];
        let size = Self::sized(random.next());
        let devices = 2 + random.below(2);
        let length = 8 + random.below(23);
        let mut drawn = Vec::with_capacity(length);
        for _ in 0..length {
            let d = random.below(devices);
            let pick = random.next();
            let at = random.next();
            let stale = STALE[random.below(STALE.len()) % STALE.len()];
            let roll = random.next();
            let run = random.next();
            drawn.push(if roll < 0.34 {
                Step::Write { d, pick, at, run }
            } else if roll < 0.54 {
                Step::Push { d, stale }
            } else if roll < 0.59 {
                Step::Refuse { d, pick, at }
            } else if roll < 0.66 {
                Step::Hosted { pick, at, stale }
            } else if roll < 0.71 {
                Step::Plain { pick, at }
            } else if roll < 0.81 {
                Step::Settle
            } else if roll < 0.91 {
                Step::Sync { d }
            } else if roll < 0.955 {
                Step::Offline { d }
            } else {
                Step::Online { d }
            });
        }
        let mut unstarted = random.next() < 0.25;
        let named = random.next() < 0.25;
        let keys = Self::keyed(random.next());
        let mut third = Random::new(seed ^ 0x7269_6300);
        let turned = third.next() < 0.5;
        let kind = match kind {
            Kind::Text if turned => Kind::Rich,
            Kind::Object if turned => Kind::Paper,
            kind => kind,
        };
        let mut own = Random::new(seed ^ 0x7417_0000);
        let mut steps = Vec::with_capacity(length + length / 4);
        for step in drawn {
            if own.next() < DEVICE_STEPS {
                let d = own.below(devices);
                let which = own.next();
                steps.push(if which < 0.4 {
                    Step::Crash { d }
                } else if which < 0.7 {
                    Step::Reopen { d }
                } else {
                    Step::Reconnect { d }
                });
            }
            steps.push(step);
        }
        if matches!(kind, Kind::Rich | Kind::Paper) {
            unstarted |= third.next() < 0.5;
        }
        let mut fourth = Random::new(seed ^ 0x626f_726e);
        let born = Self::born(&mut fourth);
        let (size, session) = born.unwrap_or((size, None));
        unstarted |= born.is_some();
        if unstarted && third.next() < 0.5 {
            let at = third.below(steps.len() / 3 + 1);
            let (pick, place) = (third.next(), third.next());
            steps.insert(at, Step::Move { pick, at: place });
        }
        let mut steps = Self::flown(&mut fourth, steps, devices);
        if born.is_some() {
            let mut prefix = Self::inserted(&mut fourth);
            prefix.append(&mut steps);
            steps = prefix;
        }
        let mut fifth = Random::new(seed ^ 0x7065_6572);
        let peered = !unstarted && fifth.next() < PEERED;
        if peered {
            steps = Self::framed(&mut fifth, steps, devices);
        }
        if !peered {
            steps = Self::cut(seed, steps);
        }
        Self {
            seed,
            kind,
            size,
            devices,
            steps,
            unstarted,
            named,
            keys,
            born: born.is_some(),
            session,
            peered,
        }
    }

    /// `steps` with a `frame` between two devices drawn before a step this often, after a
    /// prefix that registers the devices drawn to (a write, its push) and lands every device
    /// past it, so their gates open (docs/spec/fields/conflicts.yaml, Front), and, among three
    /// or more, one crossing: two registered devices write over the one view they landed, the
    /// higher place framing first to a third, which then lands their statuses.
    fn framed(fifth: &mut Random, steps: Vec<Step>, devices: usize) -> Vec<Step> {
        let mut framed = Vec::with_capacity(steps.len() + steps.len() / 2 + 4 * devices);
        let mut registered = Vec::with_capacity(devices);
        for d in 0..devices {
            if fifth.next() < REGISTERED {
                framed.push(Step::Write {
                    d,
                    pick: fifth.next(),
                    at: fifth.next(),
                    run: 0.0,
                });
                framed.push(Step::Push { d, stale: 0 });
                registered.push(d);
            }
        }
        framed.extend((0..devices).map(|d| Step::Sync { d }));
        let registered_all = registered.clone();
        if devices >= 3 && fifth.next() < CROSSED {
            let member = fifth.below(devices);
            let authors: Vec<usize> = registered.into_iter().filter(|d| *d != member).collect();
            if authors.len() >= 2 {
                let first = fifth.below(authors.len());
                let second = (first + 1 + fifth.below(authors.len() - 1)) % authors.len();
                let (one, two) = (
                    authors.get(first).copied().unwrap_or_default(),
                    authors.get(second).copied().unwrap_or_default(),
                );
                let (pick, at) = (fifth.next(), fifth.next());
                for author in [one.max(two), one.min(two)] {
                    framed.push(Step::Write {
                        d: author,
                        pick,
                        at,
                        run: 0.0,
                    });
                    framed.push(Step::Frame {
                        from: author,
                        to: member,
                        pick: 1.0 - DUPLICATE,
                    });
                }
                framed.push(Step::Sync { d: member });
            }
        }
        if devices >= 2 && !registered_all.is_empty() {
            let author = registered_all[fifth.below(registered_all.len())];
            let member = (author + 1 + fifth.below(devices - 1)) % devices;
            let (pick, at) = (fifth.next(), fifth.next());
            framed.push(Step::Write {
                d: author,
                pick,
                at,
                run: 0.0,
            });
            framed.push(Step::Frame {
                from: author,
                to: member,
                pick: 1.0 - DUPLICATE,
            });
            for _ in 0..OVER {
                framed.push(Step::Write {
                    d: member,
                    pick: fifth.next(),
                    at: fifth.next(),
                    run: 0.0,
                });
            }
            framed.push(Step::Push {
                d: member,
                stale: 0,
            });
        }
        for step in steps {
            // A member's place is its own for the session's life: one that left joins again at
            // it, never at another member's (docs/spec/sync/peers.yaml, Placed).
            let step = match step {
                Step::Session { d, place: Some(_) } => Step::Session {
                    d,
                    place: u32::try_from(d).ok(),
                },
                step => step,
            };
            if fifth.next() < FRAME {
                let from = fifth.below(devices);
                let to = (from + 1 + fifth.below(devices - 1)) % devices;
                framed.push(Step::Frame {
                    from,
                    to,
                    pick: fifth.next(),
                });
            }
            framed.push(step);
        }
        framed
    }

    fn sized(roll: f64) -> usize {
        if roll < 0.15 {
            0
        } else if roll < 0.3 {
            5
        } else if roll < 0.55 {
            40
        } else if roll < 0.8 {
            400
        } else {
            3000
        }
    }

    /// How many keys a map's writes draw from: past [`KEYS`] in a wide history.
    fn keyed(wide: f64) -> usize {
        if wide < 0.2 {
            WIDE[1]
        } else if wide < 0.45 {
            WIDE[0]
        } else {
            KEYS.len()
        }
    }

    /// A born history's row size and device 1's place in a peer session, drawn this often.
    fn born(fourth: &mut Random) -> Option<(usize, Option<u32>)> {
        if fourth.next() >= BORN {
            return None;
        }
        let size = BORN_SIZES[fourth.below(BORN_SIZES.len()) % BORN_SIZES.len()];
        let session = if fourth.next() < 0.5 {
            u32::try_from(fourth.below(PLACES)).ok()
        } else {
            None
        };
        Some((size, session))
    }

    /// `steps` with a `fly` or a `session` drawn before a step this often.
    fn flown(fourth: &mut Random, steps: Vec<Step>, devices: usize) -> Vec<Step> {
        let mut flown = Vec::with_capacity(steps.len() + steps.len() / 4);
        for step in steps {
            let roll = fourth.next();
            if roll < FLY {
                flown.push(Step::Fly {
                    d: fourth.below(devices),
                });
            } else if roll < FLY + SESSION {
                let d = fourth.below(devices);
                let place = (fourth.next() < 0.7)
                    .then(|| u32::try_from(fourth.below(PLACES)).ok())
                    .flatten();
                flown.push(Step::Session { d, place });
            }
            flown.push(step);
        }
        flown
    }

    /// `steps` with a power cut after a device's push or call on the wire this often, and a write
    /// of that device at once, before any landing. A cut after a push draws, this often, two more
    /// writes of the device on the wire before it, the first answered replaced, so the writer the
    /// cut retires keeps an after-image for its later record while the fresh writer writes
    /// (docs/spec/mutations/revisions.yaml, Shown).
    fn cut(seed: u32, steps: Vec<Step>) -> Vec<Step> {
        let (sixth, seventh) = (
            &mut Random::new(seed ^ 0x6375_7400),
            &mut Random::new(seed ^ 0x7761_7300),
        );
        let mut cut = Vec::with_capacity(steps.len() + steps.len() / 4);
        for step in steps {
            let after = match step {
                Step::Push { d, .. } | Step::Fly { d } => Some(d),
                _ => None,
            };
            let pushed = matches!(step, Step::Push { .. });
            cut.push(step);
            if let Some(d) = after
                && sixth.next() < CUT
            {
                if pushed && seventh.next() < WRONGED {
                    for run in [REPLACED, 0.0] {
                        cut.push(Step::Write {
                            d,
                            pick: seventh.next(),
                            at: seventh.next(),
                            run,
                        });
                    }
                    cut.push(Step::Fly { d });
                }
                cut.push(Step::Cut { d });
                cut.push(Step::Write {
                    d,
                    pick: sixth.next(),
                    at: sixth.next(),
                    run: sixth.next(),
                });
                cut.push(Step::Push { d, stale: 0 });
            }
        }
        cut
    }

    /// The call inserting a born row: device 1's writes, its call on the wire, and the writes it
    /// makes before the answer lands.
    fn inserted(fourth: &mut Random) -> Vec<Step> {
        let mut prefix = Vec::with_capacity(8);
        let write = |fourth: &mut Random| Step::Write {
            d: 0,
            pick: fourth.next(),
            at: fourth.next(),
            run: fourth.next(),
        };
        for _ in 0..=fourth.below(3) {
            prefix.push(write(fourth));
        }
        prefix.push(Step::Fly { d: 0 });
        for _ in 0..=fourth.below(4) {
            prefix.push(write(fourth));
        }
        prefix
    }

    pub(super) fn encode(&self) -> Json {
        json!({
            "seed": self.seed,
            "kind": self.kind.name(),
            "size": self.size,
            "devices": self.devices,
            "steps": self.steps.iter().map(Step::encode).collect::<Vec<_>>(),
            "unstarted": self.unstarted,
            "named": self.named,
            "keys": self.keys,
            "born": self.born,
            "session": self.session,
            "peered": self.peered,
        })
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a replay's small counts"
    )]
    pub(super) fn decode(input: &Json) -> Option<Self> {
        let kind = NAMED
            .into_iter()
            .find(|kind| Some(kind.name()) == input.get("kind").and_then(Json::as_str))?;
        Some(Self {
            seed: input.get("seed")?.as_f64()? as u32,
            kind,
            size: input.get("size")?.as_f64()? as usize,
            devices: input.get("devices")?.as_f64()? as usize,
            steps: input
                .get("steps")?
                .as_array()?
                .iter()
                .map(Step::decode)
                .collect::<Option<_>>()?,
            unstarted: input.get("unstarted").and_then(Json::as_bool) == Some(true),
            named: input.get("named").and_then(Json::as_bool) == Some(true),
            keys: input
                .get("keys")
                .and_then(Json::as_f64)
                .map_or(KEYS.len(), |keys| keys as usize),
            born: input.get("born").and_then(Json::as_bool) == Some(true),
            session: input
                .get("session")
                .and_then(Json::as_f64)
                .map(|place| place as u32),
            peered: input.get("peered").and_then(Json::as_bool) == Some(true),
        })
    }

    /// The history without device `gone`, each later device's steps renumbered down.
    pub(super) fn without(&self, gone: usize) -> Self {
        let steps = self
            .steps
            .iter()
            .filter_map(|step| match *step {
                Step::Frame { from, to, .. } if from == gone || to == gone => None,
                Step::Frame { from, to, pick } => Some(Step::Frame {
                    from: from - usize::from(from > gone),
                    to: to - usize::from(to > gone),
                    pick,
                }),
                _ => match step.device() {
                    Some(d) if d == gone => None,
                    Some(d) if d > gone => Some(step.with(d - 1)),
                    _ => Some(step.clone()),
                },
            })
            .collect();
        Self {
            devices: self.devices - 1,
            steps,
            ..self.clone()
        }
    }
}
