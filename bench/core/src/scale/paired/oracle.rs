//! `oracle <notes pack> <socket> <dir> [<n> <first seed> | replay <steps>]`: the whole-system
//! oracle's room world, `n` histories drawn in process from seeds `first seed..`, each failure
//! class shrunk and printed with its replay (`tape.rs`).
//!
//! The world is the notes demo where it ships: three real kernel cores over the demo's pack, on
//! file-backed stores, signed in to its deployment's own functions in process (`socket.mjs notes`),
//! Alice's shared space with Bob seated in its room ([`super::space`]) and Alice's second device
//! signed in locked beside them, which her first approves, and Carol's first launch, links played in process. Every event between them is a choice the driver makes, never an order the
//! world fixes: a device's host turn (its socket exchanged with the deployment, its host effects
//! answered, its frames sent), the frames and link events its co-member sent taken, whole or one
//! stream's next, a link lost with what was in flight on it or ended idle at its dialer alone, a
//! host `listen` that does not bind, the deployment's answers to the
//! queries a commit moved, a network change, a dropped connection, the deployment refusing a
//! device, a relaunch, a power cut, an engine read as corrupt, a marker write the host's file system refuses and the deployment's clock reaching its next scheduled job;
//! beside the demo's own calls. No timer stands between them (principles.Events), so these are
//! every order the product can take.
//!
//! Checked after every step, from what the devices show and their calls answer:
//!
//! - **whole**: a page `pages:get` shows has its `meta`, which `pages:create` inserted in the same
//!   transaction (principles.Convex);
//! - **written**: a write the demo makes to a page or block its device shows is never refused or
//!   failed (principles.NoLoss);
//! - **opened**: no answer a device's core ever published to a watch of `pages:get`, `pages:blocks`,
//!   `rev:newest` or `spaces:get` is a failure or `null` for a row its device holds or made, unless
//!   that page was trashed or deleted, the deployment refused its insert, its reader left or was
//!   removed from its space, the watch stood in another account, or an emptying of the device's
//!   store took the row and it has not shown it since
//!   (docs/spec/patterns.yaml, Settled);
//! - **recreated**: a page view made again, after it closed or its device relaunched, first answers
//!   each query as the view before last did where its device took no transition and ran no mutation
//!   between, and otherwise still lists each row that view listed which a mutation of the device's
//!   still unsettled inserted (docs/spec/queries.yaml, Shown);
//! - **agreed**: a page view, one release of one client, lists each block once across its levels,
//!   each level in its index's order; **landed**, so at the end of every core turn, and no block a
//!   release listed missing from the next unless the world took it away;
//! - **kept**: once quiet, each device still holds every `rejected` revision of a page, the
//!   rejected revision of a block its page showed newest unless a newer stands over it, and every
//!   pin its store alone held at the last quiet, whatever emptied the store between
//!   (docs/spec/storage/outbox.md, Kept);
//! - **ran**: no device's core ends in a turn of its host, where only an act that ends a store
//!   ends one (docs/spec/runtime/calls.yaml, Ended, Terminal);
//! - **restated**: the documents each page subscription of a device brought it, held and new, stay
//!   within three times those it brought new;
//! - **marked**: no host finds two writes of one slot's marker asked at once, each a write the
//!   core asked before the last was answered, and no frame leaves a device while its host's last
//!   marker write was refused (docs/spec/storage/durability.md, Marker);
//! - **launched**: Carol's first call, a space created in the turn her fresh device signs in while
//!   its keys load, returns and the deployment holds her membership (docs/spec/sync/keys.yaml,
//!   Added);
//! - **carried**: the deployment fails no carried push, one the world's own failed mutation or
//!   reset refuses aside (docs/spec/mutations/admission.yaml, Carried);
//! - **stopped**: once a device's host stops replication and the world settles, every call it
//!   made has settled but a replicated mutation it laid, which waits on unanswered
//!   (docs/spec/runtime/kernel.yaml, Loaded, Admitted);
//!
//! and at `quiet`, every device online and the world settled: **settled**, every call a device
//! made has settled, a stalled socket closed by its core's inactivity clock and dialed again first; **lost**, the deployment holds every
//! space, page and block a device made and still holds, and every reaction and visit called but
//! one a restart ended unrun (docs/spec/runtime/kernel.yaml, Admitted);
//! **twice**, no reaction, visit or room page more than was called, a reaction or visit a restored
//! copy held waiting aside (docs/spec/storage/outbox.md, Twice);
//! **keyed**, the deployment holds a keyring of every private space (docs/spec/sync/keys.yaml,
//! Borne); **excluded**, a device removed from a private space holds no wrap of its newest
//! generation, and its core opens no block a co-member made there after the removal, at `quiet`
//! and at `gather` (docs/spec/sync/keys.yaml, Forwarded); **retired**, no forwarded
//! call's receipt its writer acknowledged, and no writer's receipts collected by two passes at
//! once (docs/spec/mutations/admission.yaml, Retired); **online**, each device's open view shows
//! its page, and its blocks as the deployment holds them, every level of its body in order; **answered**, each view of a room page
//! shows what the deployment answers another client of its user; **searched**, each open search
//! palette lists the deployment's answer to its search; **kept**, no view shows a block
//! the deployment does not hold; **refused**, a device whose role change the deployment refused
//! shows it on its Members sheet (`members:refused`); **archived**, a device whose purge the
//! deployment refused shows it on its page view's `rev:newest`; **closed**, a keystroke in flight
//! when its device's app closed, or typed while the deployment failed `blocks:type`, is in the
//! deployment's text, or refused on that view's `rev:newest`, unless a later rewrite of its block
//! took it or a later savepoint or whole value of its page stands over its refusal; **edited**, a
//! rich text a device wrote whole from its view (`blocks:edit`) keeps its letter in the
//! deployment's text beside every other edit's, or its device keeps its refusal; **joined**, a
//! link a device opened joined it and the deployment holds its membership, whatever it left
//! before; **removed**, a device its co-member removed from a space holds no membership of it at
//! the deployment;
//! **called**, each call revision a device keeps names a forward of its own the deployment
//! refused, by mutation id, or a call an emptied store's outbox replayed that the deployment
//! refused, and each such replay and each refused visit no caller heard is one; **identity**, every
//! application mutation a device's push ran ran as the account one of its calls was bound to as
//! it was made (docs/spec/runtime/kernel.yaml, Gated); **alone**, no record a device pushed carries
//! a frame of the room of an account no other device stood in (docs/spec/sync/peers.yaml, Scope).
//! At `gather`, every
//! device's network up and the deployment refusing each, the world settled between the devices
//! alone: **local**, each shows every block another made out of the deployment's reach, and none
//! another removed there.

use binding::Sourced;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use kernel::Blocker;
use serde::{Deserialize, Serialize};
use value::Value;

use super::super::device::Publication;
use super::{Driven, Keychain, Peer, Socket, World, object, request};

mod tape;

/// The first watch id this world hands out, past every one `paired.rs` uses.
const WATCHES: u32 = 1_000;
const PAGES: usize = 7;
const BLOCKS: usize = 12;
/// The blocks a page of `pages:blocks` asks, as the demo's editor reads them
/// (`demos/notes/lib/editor.ts`).
const PAGED: f64 = 64.0;
/// The lines a paste writes: one page of a page's list.
const PASTED: u32 = 64;
/// The rows a split view's page reads at most (`maximumRowsRead`): past three quarters of it,
/// fewer than one page of [`PAGED`] rows, the deployment recommends a split
/// (`packages/embedded/src/client/scan.ts`, `status`).
const SPLIT_ROWS: f64 = 80.0;
/// The keystrokes of a comment after its first.
const BURST: usize = 3;
/// The characters a keystroke into an odd block pastes: more than one chunk of a text holds
/// (`storage::held::BOUND`), so a history's texts cross chunks.
const POURED: usize = 5_000;
/// The comments a thread's first page asks, the demo's (`demos/notes/lib/workspace.ts`, `PAGE`).
const COMMENTS: f64 = 64.0;
/// The sample pages of Alice's the world can open, with their blocks.
const SAMPLES: usize = 2;
/// Alice's second device, which signs in locked beside her first and Bob's.
const SECOND: usize = 2;
const DEVICES: usize = 3;
/// The steps a history takes at most.
pub(super) const STEPS: u32 = 24;

/// One step ([`Act::KINDS`] kinds). Per device: `reauth` as either account, `open` split or not,
/// and `rewind` and `withhold` of either kind, but none of an account's own (`space`, `role`,
/// `invite`, `join`, `leave`, `expel`, `intrude`) on Alice's second; Alice's `sample` and her
/// sample comment's `react`, `quiet`, `gather`, `elapse`, `lag` and `launch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub(super) enum Act {
    /// `pages:create`, its view opened at once as the demo's editor opens it, in the space `into`
    /// names. Only a planted row asks any but the room.
    Page {
        at: usize,
        #[serde(default, skip_serializing_if = "Placed::room")]
        into: Placed,
    },
    /// `pages:create` in the space, its view left closed, as a page made from a list or a link.
    Draft {
        at: usize,
    },
    /// One of Alice's sample pages opened from her sidebar, the next one not open yet.
    Sample {
        at: usize,
    },
    /// The page view of `page` opened; where `split`, as an app whose pages read at most
    /// [`SPLIT_ROWS`] rows opens it, so the deployment recommends a split of a page that grows past
    /// three quarters of them, which the view takes as Convex's `usePaginatedQuery` does.
    Open {
        at: usize,
        page: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        split: bool,
    },
    /// The page view of `page` closed.
    Close {
        at: usize,
        page: usize,
    },
    /// A keystroke in `page`'s title (`pages:editTitle`).
    Title {
        at: usize,
        page: usize,
    },
    /// A comment on `page` typed as its box opens: `comments:create` with its first keystroke,
    /// then [`BURST`] more (`comments:edit`, the body whole, the demo's one write of an argument
    /// into a held text) faster than the host renders, each naming the landing the host rendered
    /// before the create (docs/spec/fields/base.yaml, Landed).
    Comment {
        at: usize,
        page: usize,
    },
    /// `page`'s comments opened from its view (`comments:list`, a first page) where they are not,
    /// else a keystroke into the first comment they list of device `at`'s account
    /// (`comments:edit`, the body whole), as its box offers its author alone: after a store
    /// emptied or rewound, a comment whose body the device does not hold (docs/spec/fields/log.yaml,
    /// Unlanded).
    Remark {
        at: usize,
        page: usize,
    },
    /// The co-member's role in the room changed from device `at`'s Members sheet
    /// (`members:update`), which the deployment refuses unless `at` is its owner when the write
    /// lands: an owner to editor, a viewer back to editor, and an editor to owner, or to viewer
    /// where `viewer`, whose room writes the app's own check then refuses, a device that has not
    /// heard of it running them first (principles.yaml, Reach).
    Role {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        viewer: bool,
    },
    /// An invite link to device `at`'s own space minted for the co-member (`keys:invite`, then
    /// `invites:create`), as the demo's Share sheet mints one. Its first invite makes the space,
    /// private (its name sealed, so its keyring holds a generation from the start) where `sealed`,
    /// else shared (which seals nothing); a later one names the space it made, of its kind.
    Invite {
        at: usize,
        sealed: bool,
    },
    /// The newest link device `at` was sent, opened (`keys:unlock`, then `spaces:join`).
    Join {
        at: usize,
    },
    /// Device `at` leaves the space it joined (`members:remove` of itself, the demo's Leave).
    Leave {
        at: usize,
    },
    /// Device `at` removes its co-member from the space it shared with them (`members:remove`
    /// from its Members sheet), keyless or sealed as it made it (docs/spec/sync/keys.yaml,
    /// Removed). Where `named`, the co-member's id comes from `members:named`, as a removal
    /// offered beside a mention finds it, which returns no `readers` row, so the device holds none.
    Expel {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        named: bool,
    },
    /// Device `at`, removed from a space, makes a page in it (`pages:create`), whether or not it
    /// has heard of its removal.
    Intrude {
        at: usize,
    },
    /// `pages:trash` of `page` from the demo's sidebar, its view open or not.
    Trash {
        at: usize,
        page: usize,
    },
    /// Device `at`'s Trash screen opened or closed: the room's `pages:trashed`, held while it is
    /// open, as the demo's Trash route holds it.
    Trashes {
        at: usize,
        open: bool,
    },
    /// Device `at` painted `block`'s text from its view (`blocks:mark`), as the demo's editor marks
    /// a selection bold or clears it.
    Mark {
        at: usize,
        block: usize,
        paint: Paint,
    },
    /// Device `at` wrote `block`'s rich text whole from its view (`blocks:edit`), one letter no
    /// other edit types added at its end, as an editor that writes what it shows does; `same`,
    /// with nothing added, as a form saved unchanged.
    Edit {
        at: usize,
        block: usize,
        #[serde(default)]
        same: bool,
    },
    /// Device `at`'s network slowed so its host holds each upload its core asks in flight, or,
    /// `held` false, let them land, as a phone's POSTs wait on a slow link
    /// (docs/spec/files/upload.yaml, Order).
    Hold {
        at: usize,
        held: bool,
    },
    /// Device `at` dismissed the first refusal its Home's "Not saved" list shows (`rev:dismiss`),
    /// a revision of a row or a call the deployment refused (docs/spec/mutations/revisions.yaml,
    /// Refused).
    Dismiss {
        at: usize,
    },
    /// Device `at` removed the newest refusal of a page row it keeps (`rev:remove`), its card's
    /// notice moved to the newest refusal left at its place (docs/spec/mutations/revisions.yaml,
    /// Refused, Kept).
    Unrefuse {
        at: usize,
    },
    /// A file attached to `page` in the room or a sealed space from its view: posted to the URL
    /// `files:generateUploadUrl` answers, then named by `blocks:image`, which seals it where its
    /// space is sealed, its upload going before the block's replay (docs/spec/files/upload.yaml,
    /// Order; docs/spec/fields/sealed.yaml, Attached).
    Attach {
        at: usize,
        page: usize,
    },
    /// Device `at`'s search palette asked for `page`'s title as the device knows it, in the room:
    /// `pages:search`, held while the palette is open, as the demo's palette holds it. A later
    /// search replaces it.
    Search {
        at: usize,
        page: usize,
    },
    /// `pages:restore` of `page`, trashed, from the demo's Trash screen.
    Restore {
        at: usize,
        page: usize,
    },
    /// `pages:purge` of `page`, trashed, from the demo's Trash screen: deleted for good, or
    /// refused `NOT_TRASHED` where a restore landed first.
    Purge {
        at: usize,
        page: usize,
    },
    /// `blocks:insert` at the top of `page`; when `forged`, under an id claiming the prefix of
    /// `page`'s, another writer's, as a forging device mints it: the deployment refuses it and
    /// every member it reaches convicts its author (docs/spec/fields/ids.yaml, Prefix;
    /// docs/spec/sync/peers.yaml, Checked). Only a planted row asks `forged`.
    Block {
        at: usize,
        page: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        forged: bool,
        /// With `forged`, under the prefix of a replica id the device's push names retired for
        /// sealing, which no push of it was ever admitted under (docs/spec/sync/reclaim.yaml,
        /// Sealed): sealing it gives no prefix.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sealed: bool,
        /// Under the device's own prefix, its frame's header naming a commitment its writer does
        /// not derive from under its key: every member it reaches convicts its author
        /// (docs/spec/fields/ids.yaml, Owner; docs/spec/sync/peers.yaml, Checked).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        miswritten: bool,
    },
    /// [`PAGED`] lines pasted at the top of `page`, one `blocks:insert` each, as the demo's
    /// editor writes a paste: the page then holds more blocks than one page of its list.
    Paste {
        at: usize,
        page: usize,
    },
    /// A keystroke at the end of `block` (`blocks:type`), a paste of [`POURED`] characters where
    /// `block` is odd.
    Type {
        at: usize,
        block: usize,
    },
    /// Enter before `block`'s last character (`blocks:split`): the new block seeded with it.
    Break {
        at: usize,
        block: usize,
    },
    /// `block`'s whole text replaced with another, as a paste over a selection (`blocks:type`).
    Retype {
        at: usize,
        block: usize,
    },
    /// `block`'s whole text deleted (`blocks:type` of "").
    Clear {
        at: usize,
        block: usize,
    },
    /// Enter at the end of `block` (`blocks:split`).
    Split {
        at: usize,
        block: usize,
    },
    /// `block` dragged to the top of its page, or, already first, after the last block its view
    /// lists (`blocks:move`), as the demo's editor drags one: across a page seam where the page
    /// lists more blocks than one page of its list.
    Drag {
        at: usize,
        block: usize,
    },
    /// `blocks:remove` of `block`.
    Remove {
        at: usize,
        block: usize,
    },
    Network {
        at: usize,
        online: bool,
    },
    /// Device `at`'s connection dropped and back, as a phone's does between two host turns: its
    /// socket closed and dialed again, what it had in flight sent again.
    Reconnect {
        at: usize,
    },
    /// The deployment stops sending device `at`'s socket transitions, still answering every
    /// mutation and ping, as Convex's sync worker does while it retries a query update that fell
    /// out of retention; until that socket reopens.
    Stall {
        at: usize,
    },
    /// Device `at`'s host installs its token source again, as an app's sign-in refresh does: an
    /// in-place authentication, paused until the deployment's identity read answers. Its token is
    /// its own user's, or, when `other`, the co-member's, as a sign-in to another account whose
    /// store stands in the partition it left until that read answers
    /// (docs/spec/patterns.yaml, Subject). When `refused`, its provider answers
    /// that read with no token, forced or not, as a sign-in the user abandons: the device ends
    /// signed out, and every call laid while the read was pending ends `signedOut`
    /// (docs/spec/runtime/kernel.yaml, Gated). No seed draws it, since a device left signed out
    /// shows none of its pages once the world is quiet; a tape takes it.
    Reauth {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        other: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        refused: bool,
    },
    /// Device `at`'s second tab's source installed again, the token it signed in with: a read the
    /// core asks again, which renames no call an admission already named. No seed draws it
    /// (docs/spec/runtime/kernel.yaml, Gated).
    Resign {
        at: usize,
    },
    /// Device `at`'s second tab inserts another block in `page` as its provider, admitted by now
    /// where its read answered: a call made as no account yet, the account its store stands in
    /// once it runs. No seed draws it (docs/spec/runtime/kernel.yaml, Gated).
    Again {
        at: usize,
        page: usize,
    },
    /// Device `at`'s host turn: its socket exchanged with the deployment while online, its host
    /// effects answered, its frames and link events queued at its co-member.
    Serve {
        at: usize,
    },
    /// [`Self::Serve`], the deployment's answers to the calls it decides held back, or where
    /// `push` to the pushes it runs (a parked run's commit among them): the device's next close
    /// (offline, a reconnect, a refusal, a relaunch, a power cut) loses them, and its next turn
    /// without one takes them late (docs/spec/storage/outbox.md, Twice, Parked).
    Withhold {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        push: bool,
    },
    /// [`Self::Serve`], the deployment's answer to device `at`'s next query set change held back
    /// with every frame after it, as Convex's sync worker hands a commit's transition before it
    /// takes up a query set change sent after that commit: a page lands while a sibling still owes
    /// its follow-up read. Its next turn takes them; its next close loses them.
    Late {
        at: usize,
    },
    /// A reaction (`comments:react`) to the room's first comment where `room`, which both members
    /// reach, else to the first comment of Alice's sample pages, as its count beside the comment
    /// offers it, whether or not the device holds the comment: a call the deployment decides where
    /// it does not (docs/spec/mutations/online.yaml, Unheld).
    React {
        at: usize,
        #[serde(default)]
        room: bool,
    },
    /// Each reaction device `at`'s callers heard `EMBEDDED_STORE_ENDED` for made again, as that
    /// code tells an app to (docs/spec/errors/codes.yaml, Store): the same user action, so it
    /// counts no new reaction, and one the end kept would count twice.
    Reissue {
        at: usize,
    },
    /// Device `at`'s visit (`pages:visit`) to `page`, which the sharded counter the deployment
    /// installs counts: a call the deployment decides (docs/spec/mutations/replay.yaml, Deployment).
    Visit {
        at: usize,
        #[serde(default)]
        page: usize,
    },
    /// Device `at` closed and relaunched with its store's layout unreadable, so its open empties
    /// the store, keeps its outbox and replays the outbox's calls (docs/spec/storage/outbox.md,
    /// Recovery, Reconcile).
    Empty {
        at: usize,
    },
    /// Device `at`'s app closed and its store and outbox copied as a backup holds them; the
    /// host's slot markers, which no backup holds, stay with the device
    /// (docs/spec/storage/durability.md, Marker).
    Backup {
        at: usize,
    },
    /// Device `at` restored from its backup once the world is quiet, so every write it made since
    /// has landed: its app closed, its store and outbox replaced by the backup's and a fresh core
    /// opened online over them while its host's markers keep the counts they last wrote. `late`,
    /// its host answers the fresh core's slot reads only at the next quiet, as a keystore that
    /// answers late does (docs/spec/sync/keys.yaml, Slot; docs/spec/sync/reclaim.yaml, Fresh,
    /// Copies; docs/spec/runtime/kernel.yaml, Slotted).
    Rewind {
        at: usize,
        late: bool,
    },
    /// Device `at`'s next send rotates its writer as a `taken` answer does, the records it holds
    /// queued moved to a fresh writer under its root (docs/spec/sync/reclaim.yaml, Taken, Rotate).
    /// Only a planted row asks it.
    Remint {
        at: usize,
    },
    /// The deployment runs device `at`'s next push of a record as its co-member's account and keeps
    /// what it wrote though it rolls back, as no deployment does: only a caught row asks it, for **identity** to fail (docs/spec/runtime/
    /// kernel.yaml, Gated).
    Impersonate {
        at: usize,
    },
    /// Device `at`, locked, unlocked with the recovery code its locked screen shows, which its
    /// synced slot holds (`keys:unlock`; docs/spec/sync/keys.yaml, Recovery, Unlock).
    Recover {
        at: usize,
    },
    /// Device `at`, locked, approved from its account's other device, which opens the request
    /// `at`'s locked screen shows (`keys:unlock`; docs/spec/sync/keys.yaml, Approved).
    Approve {
        at: usize,
    },
    /// Carol, a new account, launches the demo on a fresh device and creates a space in the turn
    /// she signs in, as a sign-up that makes a note at once (docs/spec/sync/keys.yaml, Founded).
    Launch,
    /// Device `at`'s file system refuses its host's next marker write, as a full or failing disk
    /// does, offered while the device is linked, so the write it refuses holds room frames
    /// (docs/spec/storage/durability.md, Marker).
    Unmark {
        at: usize,
    },
    /// Device `at`'s host stops replication, its core running on its store alone until the host
    /// starts it again (docs/spec/runtime/kernel.yaml, Loaded; docs/spec/sync/replication.yaml).
    Stop {
        at: usize,
    },
    /// Device `at`'s host starts replication again after [`Self::Stop`].
    Start {
        at: usize,
    },
    /// The frames and link events device `at`'s co-member sent it, taken.
    Take {
        at: usize,
    },
    /// One input device `at`'s co-member sent it, taken: the next on the `stream`-th of the
    /// streams it has waiting, each link's streams delivered apart as a QUIC connection's are.
    Arrive {
        at: usize,
        stream: usize,
    },
    /// The deployment refuses device `at`'s sockets while its network stays up, as an outage or a
    /// network that reaches the co-member and not the deployment does, or takes them again.
    Refuse {
        at: usize,
        refused: bool,
    },
    /// The deployment out of every device's reach, their networks up: every turn and link taken
    /// until the world is quiet between the devices alone.
    Gather,
    /// `spaces:create` of a private space, which seals its name at the call's commit and roots
    /// its keyring, then `pages:create` in it the moment it returns, before the deployment
    /// answered anything of it: a fresh space's first writes.
    Space {
        at: usize,
    },
    /// Device `at`'s links lost, as a path that drops: both ends told `lost`, and what either sent
    /// the other and it had not taken gone with them.
    Cut {
        at: usize,
    },
    /// Device `at`'s host's next `listen` opens nothing, as a socket that does not bind: answered
    /// closed with its failure (docs/spec/runtime/kernel.yaml, Listened).
    Unbind {
        at: usize,
    },
    /// A link device `at` dialed ends idle at `at` alone, as QUIC's idle deadline can pass at one
    /// end first, while the end that accepted it still counts it: what `at` had not taken gone
    /// with it (docs/spec/sync/peers.yaml, Members, Dialed).
    Idle {
        at: usize,
    },
    /// Device `at`'s store's engine reads as corrupt, as bytes a checksum refuses: its core
    /// empties the store with no keep and reopens it in place, its app still running
    /// (docs/spec/storage/end.md, Corrupt; docs/spec/storage/outbox.md, Kept).
    Corrupt {
        at: usize,
    },
    /// A byte of the oldest base device `at`'s outbox holds rots, which the call that wrote
    /// `block` stands on, and its store then ends corrupt as `corrupt` ends it
    /// (docs/spec/storage/outbox.md, Rot). Only a planted row asks it.
    Rot {
        at: usize,
        block: usize,
    },
    /// Device `at`'s cached token runs past its lifetime and its provider hands it over unforced,
    /// as a sign-in refresh hands a cached token: the deployment refuses it (`AuthError`) and the
    /// core's forced refetch renews it (docs/spec/sync/auth/switch.yaml, Refreshed).
    Expire {
        at: usize,
    },
    /// Device `at`'s account signs out with its writes still unpushed, the world settles, and it
    /// signs in again: its partition's writes wait unpushed while it is out and land once it is
    /// back (docs/spec/patterns.yaml, Subject; docs/spec/sync/auth/switch.yaml, Refused).
    /// `answered`, the token reads its core still waits on are answered in the turn that clears
    /// it, ahead of the clear (docs/spec/runtime/kernel.yaml, Admitted, Turn). No seed draws it.
    Signout {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        answered: bool,
    },
    /// Device `at`'s app relaunched with its device slot unreadable, as a damaged slot or marker
    /// file or a platform read error leaves it, every read of it refused until the app opens
    /// again, a read the store standing elsewhere asks included
    /// (docs/spec/runtime/kernel.yaml, Slotted).
    Unslot {
        at: usize,
    },
    /// Device `at`'s store's durable sync fails, as a disk that cannot flush: the instance ends,
    /// the call it held answers indeterminate, and the core reopens the same log in place, which
    /// decides whether its commits landed (docs/spec/storage/end.md, Sync, Reopen).
    Unsync {
        at: usize,
    },
    /// Device `at`'s app leaves for the background: its host flushes the store at the edge and
    /// lets its lease go, and hands its core nothing until it returns
    /// (docs/spec/storage/durability.md, Edges; docs/spec/storage/owner.yaml, Suspended).
    Background {
        at: usize,
    },
    /// Device `at`'s app returns to the foreground: the lease taken again, the socket the system
    /// closed meanwhile reconnecting.
    Foreground {
        at: usize,
    },
    /// `page` pinned or unpinned from its open view (`local/pins:toggle`): a row of a local table,
    /// which only device `at`'s store holds (docs/spec/runtime/local.yaml, Device).
    Pin {
        at: usize,
        page: usize,
    },
    /// The deployment hands device `at` the commits that moved its queries.
    Moved {
        at: usize,
    },
    /// Device `at`'s app relaunched: its core closed and a fresh one opened on its store.
    Relaunch {
        at: usize,
    },
    /// Device `at`'s power cut: its core ended with no close, and a fresh one opened.
    Crash {
        at: usize,
    },
    /// A second tab of device `at`'s app opens on its core: its own token provider arrives and
    /// signs in, as the device's account or, `other`, as its co-user's, and the tab inserts a
    /// block in `page`, or when `visit` visits it, as that provider before its admission
    /// (docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked).
    Tab {
        at: usize,
        page: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        visit: bool,
        #[serde(default)]
        other: bool,
    },
    /// Device `at`'s second tab closes: its host retires its provider, whose laid calls the core
    /// keeps for a provider naming the account they were made as (docs/spec/runtime/kernel.yaml,
    /// Gated). `late`, its host answers the slot reads the store's move asks only at the next
    /// quiet (docs/spec/runtime/kernel.yaml, Slotted).
    Retire {
        at: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        late: bool,
    },
    /// Both online, every turn taken until the world is quiet.
    Quiet,
    /// The deployment's clock reaches its next scheduled job's time, as the trash's retention
    /// passes: each job then due runs (`pages.expire` among them).
    Elapse,
    /// The deployment's scheduler lags its commits, as Convex's does: each job a mutation
    /// schedules waits until the next quiet or launch runs it.
    Lag,
    /// The deployment's stamp moves to a contract no device of the release holds, as a release
    /// whose wire rotates does: each device's next round trip is refused, and it resets its
    /// contract's state, its application's rows and unsent writes kept (docs/spec/sync/reset.md).
    Rotate,
    /// A savepoint of `page` from device `at`'s history panel (`rev:create`): a revision of the
    /// page and each of its blocks' values beside it.
    Save {
        at: usize,
        page: usize,
    },
    /// `page` put back to the newest savepoint device `at` took of it (`rev:restore`): every block
    /// it saved put back, one deleted since under a new id, and each made since deleted
    /// (docs/spec/mutations/revisions.yaml, Restore, History).
    Revert {
        at: usize,
        page: usize,
    },
    /// Device `at`'s session token lapses: the deployment reports it, no token update of its
    /// causing, as the core's next `Authenticate` crosses it, a report the core takes as nothing
    /// while that newer token awaits confirmation (docs/spec/sync/auth/switch.yaml, Stale).
    Lapse {
        at: usize,
    },
    /// Device `at`'s host sync thread turns slow: it holds every fence handed to it, unsynced,
    /// until the next [`Act::Unflush`], so the frames laid meanwhile pile up past the last sync that
    /// returned (docs/spec/runtime/host.yaml, Synced). Offered to tapes alone.
    Slow {
        at: usize,
    },
    /// Device `at`'s host flushes and its disk fails the sync, doing to the frames laid since the
    /// last sync what `disk` says: the instance ends and reopens, and the flush answers done once
    /// the reopened store reads every one of those frames whole, `EMBEDDED_STORAGE` where it reads
    /// none of them whole, nothing of them applied, and `EMBEDDED_COMMIT_INDETERMINATE` where it
    /// reads some whole and not others (docs/spec/storage/end.md, Sync). Offered to tapes alone.
    Unflush {
        at: usize,
        #[serde(default, skip_serializing_if = "Disk::kept")]
        disk: Disk,
    },
    /// The deployment fails every record of `blocks:type` untyped, as Convex fails a mutation
    /// whose handler crosses a transaction limit, a stub's aside, which runs no handler: each such
    /// record goes alone and then as a stub, refused `EMBEDDED_REJECTED`
    /// (docs/spec/sync/push.yaml, Resent; docs/spec/mutations/settlement.yaml, Outcomes). With
    /// `dismissal` it fails `rev:dismiss` so instead, offered to tapes alone.
    Fail {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dismissal: bool,
    },
    /// The failed mutation runs again, as a release mending its handler does.
    Mend,
    /// A cell of table block `block` set to new text (`blocks:cell`), as its table editor writes
    /// one: the row and the column the block's edits so far pick in turn.
    Cell {
        at: usize,
        block: usize,
    },
    /// `blocks:insert` at the top of `page` from a forging device: its record also carries a
    /// held entry (`forge`) naming, as the field of its `text` argument, the `text` of a sample's block
    /// on a page its account is no member of, by the hosted id a stale link carries, or, where
    /// `shown`, of a block its device's view lists. Its handler writes a block of its own and not
    /// that field, so the record commits nothing of the field's head (**entrusted**;
    /// docs/spec/fields/log.yaml, Prepared; principles.Reach).
    /// `forge` is the entry it carries.
    Pry {
        at: usize,
        page: usize,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        shown: bool,
        #[serde(default, skip_serializing_if = "Forge::plain")]
        forge: Forge,
    },
    /// Device `at` makes a page in the room whose commit's outbox write fails as `tear` says: the
    /// instance ends and reopens, and the call answers its own value once the reopened store reads
    /// its frames whole, `EMBEDDED_STORAGE` where the cut's frames were lost or one rotted, and
    /// `EMBEDDED_COMMIT_INDETERMINATE` where the write failed before it staged a frame, nothing of
    /// it applied (docs/spec/storage/outbox.md, Withdrawn; docs/spec/storage/end.md, Sync).
    /// Offered to tapes alone.
    Uncut {
        at: usize,
        #[serde(default, skip_serializing_if = "Tear::whole")]
        tear: Tear,
        /// The commit types into this block instead of making a page: a whole frame's success never
        /// reaches the device while its view of the block shows the text before it
        /// (docs/spec/storage/end.md, Watches; docs/spec/queries.yaml, Together).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<usize>,
    },
    /// Device `at` closed, then launched while `read` of a file of calls fails: that open refuses
    /// `EMBEDDED_STORAGE`, but where one copy of a header is unread and the other holds, and the
    /// launch after it holds every call and kept item the device held
    /// (docs/spec/storage/outbox.md, Left). Offered to tapes alone.
    Unread {
        at: usize,
        read: Read,
    },
    /// Device `at` closed, its current file of calls left as `left` says, then launched: the open
    /// writes past its mark again (docs/spec/storage/outbox.md,
    /// Rewritten). Offered to tapes alone.
    Reshut {
        at: usize,
        left: Reshut,
    },
}

impl Act {
    /// How many kinds of step there are.
    pub(super) const KINDS: usize = 87;

    /// This step's kind, whatever its device or target: an index below [`Self::KINDS`].
    pub(super) const fn kind(&self) -> usize {
        match self {
            Self::Page { .. } => 0,
            Self::Draft { .. } => 1,
            Self::Open { .. } => 2,
            Self::Close { .. } => 3,
            Self::Title { .. } => 4,
            Self::Trash { .. } => 5,
            Self::Block { .. } => 6,
            Self::Type { .. } => 7,
            Self::Break { .. } => 8,
            Self::Retype { .. } => 9,
            Self::Clear { .. } => 10,
            Self::Split { .. } => 11,
            Self::Remove { .. } => 12,
            Self::Network { .. } => 13,
            Self::Reconnect { .. } => 14,
            Self::Serve { .. } => 15,
            Self::Take { .. } => 16,
            Self::Moved { .. } => 17,
            Self::Relaunch { .. } => 18,
            Self::Crash { .. } => 19,
            Self::Quiet => 20,
            Self::Sample { .. } => 21,
            Self::Stall { .. } => 22,
            Self::Reauth { .. } => 23,
            Self::Arrive { .. } => 24,
            Self::Cut { .. } => 25,
            Self::Refuse { .. } => 26,
            Self::Gather => 27,
            Self::Space { .. } => 28,
            Self::Paste { .. } => 29,
            Self::Comment { .. } => 30,
            Self::Remark { .. } => 64,
            Self::Withhold { .. } => 31,
            Self::React { .. } => 32,
            Self::Role { .. } => 33,
            Self::Invite { .. } => 34,
            Self::Join { .. } => 35,
            Self::Leave { .. } => 36,
            Self::Restore { .. } => 37,
            Self::Purge { .. } => 38,
            Self::Elapse => 39,
            Self::Trashes { .. } => 40,
            Self::Empty { .. } => 41,
            Self::Visit { .. } => 42,
            Self::Backup { .. } => 43,
            Self::Rewind { .. } => 44,
            Self::Recover { .. } => 45,
            Self::Approve { .. } => 46,
            Self::Launch => 47,
            Self::Unmark { .. } => 48,
            Self::Expel { .. } => 49,
            Self::Intrude { .. } => 50,
            Self::Unbind { .. } => 51,
            Self::Idle { .. } => 52,
            Self::Stop { .. } => 53,
            Self::Start { .. } => 54,
            Self::Corrupt { .. } | Self::Rot { .. } => 55,
            Self::Pin { .. } => 56,
            Self::Expire { .. } => 57,
            Self::Signout { .. } => 58,
            Self::Unslot { .. } => 59,
            Self::Tab { .. } => 60,
            Self::Retire { .. } => 61,
            Self::Drag { .. } => 62,
            Self::Late { .. } => 63,
            Self::Unsync { .. } => 65,
            Self::Background { .. } => 66,
            Self::Foreground { .. } => 67,
            Self::Lag => 68,
            Self::Search { .. } => 69,
            Self::Attach { .. } => 70,
            Self::Dismiss { .. } => 71,
            Self::Unrefuse { .. } => 88,
            Self::Mark { .. } => 72,
            Self::Remint { .. } => 86,
            Self::Impersonate { .. } => 89,
            Self::Hold { .. } => 73,
            Self::Rotate => 74,
            Self::Save { .. } => 75,
            Self::Revert { .. } => 76,
            Self::Lapse { .. } => 77,
            Self::Unflush { .. } => 78,
            Self::Fail { .. } => 79,
            Self::Mend => 80,
            Self::Cell { .. } => 81,
            Self::Pry { .. } => 90,
            Self::Uncut { .. } => 82,
            Self::Unread { .. } => 92,
            Self::Reshut { .. } => 93,
            Self::Resign { .. } => 83,
            Self::Reissue { .. } => 84,
            Self::Slow { .. } => 85,
            Self::Again { .. } => 87,
            Self::Edit { .. } => 91,
        }
    }
}

/// A row a partition's queued calls name, the same under every name a rename bound to it
/// (docs/spec/storage/outbox.md, Renames).
type Handle = u64;

/// One partition of a device's outbox: the rows its unanswered calls name, each under one handle
/// whatever spelling a call used, and the writes those calls excuse, each excusing one
/// (docs/spec/patterns.yaml, Subject).
#[derive(Default)]
struct Part {
    names: BTreeMap<String, Handle>,
    rows: BTreeMap<Handle, Named>,
    next: Handle,
    /// `pages:editTitle` calls by the page they name.
    titles: BTreeMap<Handle, usize>,
    /// Rows by the row a call inserted.
    inserts: BTreeMap<Handle, usize>,
    /// `blocks:type` calls by the block they name and the edit they make.
    typed: BTreeMap<(Handle, u64), usize>,
}

/// A row's spellings, its current name last, and how many credits name it.
struct Named {
    spellings: Vec<String>,
    credits: usize,
}

/// What one unanswered call of a partition excuses, kept until the outbox changes the call.
struct Owed {
    partition: String,
    title: Option<Handle>,
    typed: Option<(Handle, u64)>,
    inserts: Vec<Handle>,
}

impl Part {
    /// The handle of the row a call names by `name`, which takes one more credit.
    fn credit(&mut self, name: &str) -> Handle {
        let next = self.next;
        let handle = *self.names.entry(name.to_owned()).or_insert(next);
        if handle == next {
            self.next += 1;
        }
        self.rows
            .entry(handle)
            .or_insert_with(|| Named {
                spellings: vec![name.to_owned()],
                credits: 0,
            })
            .credits += 1;
        handle
    }

    /// Row `handle` gives back one credit, and goes with its last.
    fn debit(&mut self, handle: Handle) {
        let Some(row) = self.rows.get_mut(&handle) else {
            return;
        };
        row.credits -= 1;
        if row.credits == 0
            && let Some(row) = self.rows.remove(&handle)
        {
            for spelling in row.spellings {
                self.names.remove(&spelling);
            }
        }
    }

    /// The outbox bound `from` to `to`: the row named `from` goes by `to` now.
    fn renamed(&mut self, from: &str, to: &str) -> Result<(), String> {
        let Some(&handle) = self.names.get(from) else {
            return Ok(());
        };
        match self.names.get(to) {
            Some(&other) if other != handle => {
                return Err(format!(
                    "an outbox bound {from} to {to}, a row another queued call already named"
                ));
            }
            Some(_) => {}
            None => {
                self.names.insert(to.to_owned(), handle);
            }
        }
        // docs/spec/storage/outbox.md, Chained
        if let Some(row) = self.rows.get_mut(&handle) {
            row.spellings.push(to.to_owned());
        }
        Ok(())
    }

    /// The row whose current name is `name`.
    fn named(&self, name: &str) -> Option<Handle> {
        self.names.get(name).copied().filter(|handle| {
            self.rows
                .get(handle)
                .and_then(|row| row.spellings.last())
                .is_some_and(|current| current == name)
        })
    }

    fn count<K: Ord>(counts: &mut BTreeMap<K, usize>, key: K, up: bool) {
        if up {
            *counts.entry(key).or_default() += 1;
        } else if let Some(count) = counts.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&key);
            }
        }
    }
}

/// A device's outbox as its change journal reports it: each unanswered call by id, and each
/// partition's rows and credits.
#[derive(Default)]
struct Ledger {
    calls: BTreeMap<String, Owed>,
    parts: BTreeMap<String, Part>,
    standing: String,
}

impl Ledger {
    /// A call the outbox holds live now.
    fn admit(&mut self, call: storage::outbox::Queued) {
        if call.answered {
            return;
        }
        let part = self.parts.entry(call.partition.clone()).or_default();
        let title = (call.path == "pages:editTitle")
            .then(|| call.args.get("id").and_then(Value::as_str))
            .flatten()
            .map(|id| part.credit(id));
        let typed = (call.path == TYPED)
            .then(|| {
                call.args
                    .get("block")
                    .and_then(Value::as_str)
                    .zip(call.args.get("text").and_then(Value::as_str))
            })
            .flatten()
            .map(|(block, text)| (part.credit(block), Ledger::edit(text)));
        let inserts: Vec<Handle> = call
            .inserts
            .iter()
            .map(|(_, row)| part.credit(row))
            .collect();
        if let Some(title) = title {
            Part::count(&mut part.titles, title, true);
        }
        if let Some(typed) = typed {
            Part::count(&mut part.typed, typed, true);
        }
        for &row in &inserts {
            Part::count(&mut part.inserts, row, true);
        }
        self.calls.insert(
            call.id,
            Owed {
                partition: call.partition,
                title,
                typed,
                inserts,
            },
        );
    }

    /// Applies what the outbox journaled: each rename re-keys one row, then each call laid or
    /// settled is read once by its id, as the outbox holds it now (`call`).
    /// Answers the keystroke credits it dropped, each `(partition, block, edit)`.
    fn changed(
        &mut self,
        changed: &storage::outbox::Changed,
        call: &mut dyn FnMut(&str) -> Result<Option<storage::outbox::Queued>, String>,
    ) -> Result<Vec<(String, Handle, u64)>, String> {
        let mut dropped = Vec::new();
        for (partition, from, to) in &changed.renamed {
            self.parts
                .entry(partition.clone())
                .or_default()
                .renamed(from, to)?;
        }
        for id in &changed.calls {
            dropped.extend(self.forget(id));
            if let Some(call) = call(id)? {
                self.admit(call);
            }
        }
        Ok(dropped)
    }

    /// A call the outbox no longer holds as the ledger last saw it; answers the keystroke credit
    /// it held, `(partition, block, edit)`.
    fn forget(&mut self, id: &str) -> Option<(String, Handle, u64)> {
        let owed = self.calls.remove(id)?;
        let part = self.parts.get_mut(&owed.partition)?;
        if let Some(title) = owed.title {
            Part::count(&mut part.titles, title, false);
            part.debit(title);
        }
        if let Some(typed) = owed.typed {
            Part::count(&mut part.typed, typed, false);
            part.debit(typed.0);
        }
        for row in owed.inserts {
            Part::count(&mut part.inserts, row, false);
            part.debit(row);
        }
        owed.typed
            .map(|(block, edit)| (owed.partition, block, edit))
    }

    /// The partitions other than the one the device stands in, whose calls wait for their
    /// partition's next session.
    fn left(&self) -> impl Iterator<Item = &Part> {
        self.parts
            .iter()
            .filter(|(partition, _)| **partition != self.standing)
            .map(|(_, part)| part)
    }

    /// A keystroke's text as a fixed-size identity of the edit it makes.
    fn edit(text: &str) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(text, &mut hasher);
        std::hash::Hasher::finish(&hasher)
    }
}

/// A closed keystroke a quiet judges: its device, block, the account it waits for, its edit, and
/// the savepoints its page took before it.
type Closed = (usize, usize, Option<&'static str>, u64, u64);

/// A keystroke credit of a device's partition: `(device, partition, block, edit)`.
type Credit = (usize, String, Handle, u64);

/// Every device's ledger, what the current quiet has spent of its insert credits, and the closed
/// keystrokes the keystroke credits excuse: each is parked on its credit, out of every quiet's
/// judging, until the credit goes or its device stands in that partition again.
#[derive(Default)]
struct Outboxes {
    devices: [Ledger; DEVICES],
    spent: BTreeMap<(usize, String), usize>,
    parked: BTreeMap<Credit, Vec<Closed>>,
    /// The credits each block's parked keystrokes wait on.
    blocks: BTreeMap<usize, BTreeSet<Credit>>,
    /// The keystrokes let go since the last quiet, judged at the next.
    released: Vec<Closed>,
}

impl Outboxes {
    /// The title calls naming page `id` that wait in a partition their device has left.
    fn titled(&self, id: &Value) -> usize {
        id.as_str().map_or(0, |id| {
            self.devices
                .iter()
                .flat_map(Ledger::left)
                .filter_map(|part| part.titles.get(&part.named(id)?))
                .sum()
        })
    }

    /// Spends one credit for row `row` that device `device` inserted.
    fn inserted(&mut self, device: usize, row: Option<&str>) -> bool {
        let Some(row) = row else { return false };
        let held = self.devices.get(device).map_or(0, |ledger| {
            ledger
                .left()
                .filter_map(|part| part.inserts.get(&part.named(row)?))
                .sum()
        });
        Outboxes::spend(&mut self.spent, (device, row.to_owned()), held)
    }

    /// Parks closed keystroke `closed` into the block named `key` on a credit of its device that
    /// no other parked keystroke holds, where one is.
    fn typed(&mut self, closed: Closed, key: &str) -> bool {
        let (device, block, _, edit, _) = closed;
        let Some(ledger) = self.devices.get(device) else {
            return false;
        };
        let parked = &self.parked;
        let credit = ledger
            .parts
            .iter()
            .filter(|(partition, _)| **partition != ledger.standing)
            .find_map(|(partition, part)| {
                let handle = part.named(key)?;
                let held = *part.typed.get(&(handle, edit))?;
                let credit = (device, partition.clone(), handle, edit);
                (parked.get(&credit).map_or(0, Vec::len) < held).then_some(credit)
            });
        let Some(credit) = credit else {
            return false;
        };
        self.blocks.entry(block).or_default().insert(credit.clone());
        self.parked.entry(credit).or_default().push(closed);
        true
    }

    /// Lets go one keystroke parked on `credit`, whose call the outbox no longer holds.
    fn release(&mut self, credit: &Credit) {
        let Some(parked) = self.parked.get_mut(credit) else {
            return;
        };
        if let Some(closed) = parked.pop() {
            if parked.is_empty() {
                self.parked.remove(credit);
                self.unblock(closed.1, credit);
            }
            self.released.push(closed);
        }
    }

    /// Lets go every keystroke parked on a credit in `range`: its device stands in that partition
    /// again, or its ledger was listed afresh.
    fn release_all(&mut self, range: std::ops::Range<Credit>) {
        let credits: Vec<Credit> = self
            .parked
            .range(range)
            .map(|(credit, _)| credit.clone())
            .collect();
        for credit in credits {
            if let Some(parked) = self.parked.remove(&credit) {
                if let Some(&(_, block, ..)) = parked.first() {
                    self.unblock(block, &credit);
                }
                self.released.extend(parked);
            }
        }
    }

    /// Drops the keystrokes parked for `block`, which a later act on it supersedes.
    fn drop_block(&mut self, block: usize) {
        for credit in self.blocks.remove(&block).into_iter().flatten() {
            if let Some(parked) = self.parked.get_mut(&credit) {
                parked.retain(|closed| closed.1 != block);
                if parked.is_empty() {
                    self.parked.remove(&credit);
                }
            }
        }
    }

    fn unblock(&mut self, block: usize, credit: &Credit) {
        if let Some(credits) = self.blocks.get_mut(&block) {
            credits.remove(credit);
            if credits.is_empty() {
                self.blocks.remove(&block);
            }
        }
    }

    fn spend<K: Ord>(spent: &mut BTreeMap<K, usize>, key: K, held: usize) -> bool {
        let count = spent.entry(key).or_default();
        let spends = *count < held;
        if spends {
            *count += 1;
        }
        spends
    }
}

/// The `rejected` revisions of one page a device's store alone held at a quiet (**kept**).
#[derive(Default)]
struct Kept {
    /// The page row's, by id (`rev:list`).
    rows: BTreeSet<String>,
    /// Its blocks' newest, by id and creation time, where the page's newest revision was one
    /// (`rev:newest`): a block's revisions are read only through it.
    block: Option<(String, f64)>,
}

impl Kept {
    /// Whether the device's store alone held any.
    fn holds(&self) -> bool {
        !self.rows.is_empty() || self.block.is_some()
    }
}

/// The accounts one device's calls of one function were bound to as they were made
/// (docs/spec/runtime/kernel.yaml, Gated; **identity**).
#[derive(Default)]
struct Bound {
    /// The calls bound to each account by its subject, `None` the signed-out partition's.
    named: BTreeMap<Option<String>, u32>,
    /// The calls made while their provider's token was unread, bound to the account a token its
    /// host delivers names, else ended `signedOut` (docs/spec/storage/outbox.md, Parked).
    unread: u32,
}

/// What a call's success makes of the world, applied once it settles returned: a call refused or
/// failed changes nothing.
enum Then {
    /// An upload URL for a file attached to `page` in a block under `key`, `bytes` its content:
    /// its answer the URL the file is posted to before `blocks:image` names it.
    Upload {
        page: usize,
        key: String,
        bytes: Vec<u8>,
    },
    /// A savepoint of `page`: its answer the revision, whose `revId` a revert names.
    Saved {
        page: usize,
    },
    /// `page` put back to a savepoint.
    Reverted {
        page: usize,
    },
    /// A file attached to `page` in a block under `key`, its file under the token `token-{key}`,
    /// `bytes` its content.
    Attached {
        page: usize,
        key: String,
        bytes: Vec<u8>,
    },
    /// What was asked of refused revision `rev`.
    Asked {
        rev: String,
        asked: Asked,
    },
    /// A pin toggled on `page`, named `id` as its device named it: its answer whether the page
    /// is pinned now.
    Pinned {
        page: usize,
        id: Value,
    },
    /// A call naming a row no keyring seating the device roots: refused `EMBEDDED_UNHELD`
    /// (docs/spec/fields/sealed.yaml, Looked).
    Foreign,
    /// A block inserted under a forged id ([`Act::Block`]): the device's run returns it, the
    /// deployment holds none; under a miswritten header, `held`, the deployment holds it.
    Forged {
        page: usize,
        key: String,
        held: bool,
    },
    /// A page in `space`, the device's `alone` when private, its view opened on the device
    /// that made it when `view`.
    Page {
        view: bool,
        space: Value,
        alone: Option<usize>,
    },
    /// A private space, a page then made in it at once.
    Space,
    Title {
        page: usize,
        typed: String,
    },
    Trash {
        page: usize,
    },
    Restore {
        page: usize,
    },
    /// A purge of `page` its device ran: where the deployment still holds the page once quiet, it
    /// refused the purge's replay, which the device keeps (**archived**).
    Purge {
        page: usize,
    },
    /// A block of `page` under `key`, its text on the device that made it `text`, split from
    /// `from`, whose shown text becomes `head`; `pasted`, a line of a paste.
    Block {
        page: usize,
        key: String,
        text: String,
        from: Option<(usize, String)>,
        pasted: bool,
    },
    Typed {
        block: usize,
        typed: String,
        /// The savepoints its page took before it (**closed**).
        saved: u64,
    },
    /// The cell at `column` of `block`'s table row `row` (its place and `_id`) set to `text`.
    Celled {
        block: usize,
        row: (usize, String),
        column: usize,
        text: String,
    },
    /// [`Act::Pry`]: the block inserted under `key` into `page`, and the key and text of the
    /// block its forged row named, where the deployment held one.
    Pried {
        page: usize,
        key: String,
        named: Option<(String, String)>,
        shown: bool,
        forge: Forge,
    },
    /// `paint` over `block`'s text, `base` as its device showed it.
    Marked {
        block: usize,
        base: String,
        paint: Paint,
    },
    /// `block`'s rich text written whole, `letter` added to the text its device showed, none
    /// where it wrote what it showed.
    Edited {
        block: usize,
        letter: Option<char>,
        over: Vec<char>,
    },
    Remove {
        block: usize,
    },
    Dragged {
        block: usize,
    },
    /// The device seated in the space its view opened (`spaces:seat`).
    Seated,
    /// A comment's keystroke, held by **written** alone.
    Commented,
    /// A keystroke into comment `comment` from `page`'s comments, which they list typed once quiet.
    Remarked {
        page: usize,
        comment: String,
        body: String,
    },
    /// A reaction to the comment the deployment names `comment`, held by **lost** and **twice**
    /// alone.
    Reacted {
        comment: String,
    },
    /// A visit to the room page the deployment names `page`, held by **lost** and **twice** alone.
    Visited {
        page: String,
        /// Whether its page's visits still count it: one ended unread no longer does, so the
        /// refusal its caller hears takes none away again.
        counted: bool,
    },
    /// The co-member's room role asked to be `role`.
    Role {
        role: &'static str,
    },
    /// The device's own space to share, sealed or not, an invite to it minted at once.
    Shared {
        sealed: bool,
    },
    /// An invite to `space` minted, filed at once for the co-member.
    Invited {
        space: Value,
    },
    /// An invite filed: its link is the co-member's to open.
    Offered {
        link: String,
    },
    /// A link opened: its join page opens.
    Unlocked,
    /// A locked device unlocked by its recovery code.
    Recovered,
    /// Device `at`, locked, approved by the device that called.
    Approved {
        at: usize,
    },
    /// The device a member of the space its join returned.
    Joined,
    /// The device out of the space it joined.
    Left,
    /// Device `at` removed from `space`, by its id as `at` names it.
    Expelled {
        at: usize,
        space: Value,
    },
    /// A page a removed device made: refused with a code, or run on a device that has not heard
    /// of its removal, whose record the deployment then refuses.
    Intruded,
}

impl Then {
    /// Whether the call writes a sealed field, which its device signs and seals under its
    /// audience's key: a move, a removal or a bin change writes none and needs no key
    /// (docs/spec/fields/sealed.yaml, Call).
    fn signs(&self) -> bool {
        matches!(
            self,
            Self::Page { .. }
                | Self::Title { .. }
                | Self::Block { .. }
                | Self::Forged { .. }
                | Self::Pried { .. }
                | Self::Typed { .. }
                | Self::Edited { .. }
                | Self::Marked { .. }
                | Self::Attached { .. }
        )
    }

    /// Whether the call needs the device's key: it seals a field, or it creates, seats in,
    /// shares, invites to or leaves a space, or comments, each of which the device signs
    /// (docs/spec/sync/keys.yaml, Added, Borne, Invited), or it is a `keys.unlock`, refused
    /// while the keys did not load (Unlocked, Unlock).
    fn keyed(&self) -> bool {
        self.signs()
            || matches!(
                self,
                Self::Space
                    | Self::Invited { .. }
                    | Self::Left
                    | Self::Seated
                    | Self::Commented
                    | Self::Remarked { .. }
                    | Self::Shared { .. }
                    | Self::Unlocked
                    | Self::Approved { .. }
                    | Self::Recovered
            )
    }
}

/// The marks a block's writes made since the last quiet ([`Act::Mark`]).
enum Formatted {
    /// One mark, device `by`'s `paint` over the text `base` it showed.
    Painted {
        by: usize,
        base: String,
        paint: Paint,
    },
    /// Two devices' bold over the same text `base`: whichever is canonically latest, every scalar
    /// either paints renders bold (docs/spec/fields/conflicts.yaml, Marks).
    Merged { base: String, paints: [Paint; 2] },
    /// More, a clear beside another mark, or a keystroke since: their order is the log's.
    Contested,
}

/// A file a device attached ([`Act::Attach`]) whose call returned.
struct Attached {
    by: usize,
    page: usize,
    key: String,
    bytes: Vec<u8>,
    /// Its upload still waited when its device's store was emptied unread, which keeps no
    /// waiting file (docs/spec/storage/outbox.md, Kept).
    unkept: bool,
}

/// A device's open search palette: its `pages:search` watch, its query, and who ranked its answer.
#[derive(Clone)]
struct Palette {
    watch: u32,
    query: String,
    ranked: Ranked,
}

/// The devices' search palettes, and the deployment's version at the last quiet.
#[derive(Default)]
struct Searches {
    /// Each device's search palette, while it is open.
    palettes: [Option<Palette>; DEVICES],
    /// The deployment's version at the last quiet ([`Ranked::Own`]).
    quieted: Option<String>,
}

/// Who ranks a search palette's answer (principles.Deterministic).
#[derive(Clone, PartialEq, Eq)]
enum Ranked {
    /// The deployment, its answer the device's copy: asked online, or offline where the device
    /// may hold other rows than the deployment.
    Copied,
    /// The device, from its store: asked offline while the deployment stood at `version`, the
    /// version of the last quiet, where every device held what the deployment did, and the device
    /// had no call unsettled.
    Own { version: String },
}

/// A page the history made, the id its call returned, and each device's view of it.
struct Page {
    id: Value,
    /// docs/spec/mutations/revisions.yaml, Archive
    by: usize,
    /// The space it is in, and the device whose it is alone (a sample page, Alice's): the room's
    /// are both members'.
    space: Value,
    alone: Option<usize>,
    views: [Option<View>; DEVICES],
    title: [String; DEVICES],
    /// Whether each device's sidebar lists it: the device made it, or a view of it showed it.
    seen: [bool; DEVICES],
    bin: Bin,
    /// Whether a paste went into it: one a page, each crossing a page of its list.
    pasted: bool,
    /// The title keystrokes its devices' calls settled, each one character appended to its
    /// base; `None` once one settled while the page was trashed, which its run may refuse.
    titled: Option<usize>,
    /// A sample page, its blocks the deployment's plain writes.
    sample: bool,
}

/// The call whose commit [`Act::Uncut`] failed so that its frames are not read whole: the next
/// device `Armed` makes, then that call until it settles.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Torn {
    Idle,
    Armed(usize, Tear),
    Made(usize, u32, Tear),
}

/// A call this world made that has not settled: its device and call, what it was, what its world
/// did to it since, what its success makes, and how its device laid it.
struct Unsettled {
    at: usize,
    call: u32,
    name: String,
    excuse: Excuse,
    then: Then,
    bind: Bind,
    /// Made by its device's open second tab as that tab's provider: its first call or an
    /// [`Act::Again`].
    tabbed: bool,
    signed: Signed,
    /// Made in a tab of its device's own account since retired: it waits for a provider naming
    /// its account (docs/spec/runtime/kernel.yaml, Gated).
    retired: bool,
    /// Held unanswered when its store's durable sync failed or a rot took its base
    /// ([`Act::Unsync`], [`Act::Unflush`], [`Act::Rot`]; docs/spec/storage/end.md, Sync).
    unsynced: bool,
    /// The durable id its outbox call was laid or forwarded under, once it has one
    /// (docs/spec/storage/outbox.md, Parked, Forwarded).
    mutation: Option<String>,
    /// Sealed, with the emptyings its device's store had met when it was made: an emptying
    /// after that crosses it (docs/spec/mutations/online.yaml, Crossed).
    sealed: Option<u64>,
}

/// How a call is bound to the account it runs as (docs/spec/runtime/kernel.yaml, Gated;
/// docs/spec/storage/outbox.md, Parked).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bind {
    /// As it was made, or as the sign-in after the one it was made awaiting judged it: the
    /// account its token named, none where no token named anyone.
    Made(Option<&'static str>),
    /// Made while this provider's token was unread: laid naming no account until a token its
    /// host delivers for that provider names someone.
    Unread(u32),
    /// To the account a token its host delivered for its provider named, the account whose
    /// token answered it.
    Delivered(&'static str),
}

impl Bind {
    /// The account the call runs as, once a token names one.
    const fn account(self) -> Option<&'static str> {
        match self {
            Self::Made(account) => account,
            Self::Delivered(account) => Some(account),
            Self::Unread(_) => None,
        }
    }
}

/// Whether a call was made while its device's provider awaited a sign-in.
#[derive(Clone, Copy)]
enum Signed {
    Admitted,
    /// Bound to the admission that ends that wait, by the wait it was made in, and the account
    /// whose partition the store stood in, which a crash before that admission binds it to
    /// (docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked).
    Bound(usize, Option<&'static str>),
}

impl Signed {
    /// The account a call made awaiting a sign-in waits for: none for one made admitted.
    const fn waits(self) -> Option<&'static str> {
        match self {
            Self::Admitted => None,
            Self::Bound(_, stood) => stood,
        }
    }
}

/// What a pending call's world did to it since it was made, beside what [`Rooms::expect`] finds
/// when it settles.
#[derive(Clone)]
enum Excuse {
    None,
    /// Made while its device's provider awaited a sign-in, as that provider's next admission.
    Unadmitted,
    /// Made in a tab signed in to another account than its device's: it runs as that account,
    /// unkeyed where the device holds none of that account's keys (docs/spec/fields/sealed.yaml,
    /// Unkeyed), waits for a provider naming it, or is refused `EMBEDDED_REJECTED` once that
    /// account signs out (docs/spec/runtime/kernel.yaml, Gated).
    Account,
    /// [`Self::Account`] once its tab closed, or a call made awaiting its device's sign-in to an
    /// account the device then left: it runs only once its device signs in to that account again
    /// (docs/spec/runtime/kernel.yaml, Gated).
    Closed(&'static str),
    /// Laid while its device's sign-in read was pending, a read its provider then answered with
    /// no token, forced or not: refused `EMBEDDED_REJECTED` before the gate opens
    /// (docs/spec/runtime/kernel.yaml, Gated).
    Ended,
    /// The world took its target away as it was made: its handler's error is Convex's answer.
    Taken,
    /// Answered with one of any allowance's codes, or its handler's error for
    /// [`Refused::Thrown`], whatever else holds: what every act since the call was made allows.
    Either(Vec<Allowance>),
    /// Its run ended before a move its account left by, only its answer held: what the world it
    /// ran in expected of it (docs/spec/runtime/kernel.yaml, Gated, Released).
    Ran(Expect),
}

/// Refusals a rule admits, and the rule.
type Allowance = (&'static [Refused], &'static str);

impl Excuse {
    /// An act's allowance joins what the acts before it allowed a pending call, never replaces it:
    /// a call's allowance is the union of what every act since it was made allows.
    fn widen(&mut self, codes: &'static [Refused], rule: &'static str) {
        match self {
            Self::Either(allowed) => allowed.push((codes, rule)),
            // Its taken target's handler error stays Convex's answer (principles.Convex).
            Self::Taken => *self = Self::Either(vec![(THROWN, "principles.Convex"), (codes, rule)]),
            Self::None | Self::Unadmitted => *self = Self::Either(vec![(codes, rule)]),
            // Its account's verdict stays its answer (docs/spec/runtime/kernel.yaml, Gated).
            Self::Account | Self::Closed(_) => {
                *self = Self::Either(vec![
                    (ACCOUNT, "docs/spec/runtime/kernel.yaml, Gated"),
                    (codes, rule),
                ]);
            }
            Self::Ended => {
                *self = Self::Either(vec![
                    (ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated"),
                    (codes, rule),
                ]);
            }
            Self::Ran(expect) => {
                let mut allowed = match std::mem::replace(expect, Expect::Returns) {
                    Expect::Returns => Vec::new(),
                    Expect::Refuses { codes, rule } => vec![(codes, rule)],
                    Expect::Either(allowed) | Expect::RefusesAny(allowed) => allowed,
                };
                allowed.push((codes, rule));
                *self = Self::Either(allowed);
            }
        }
    }
}

/// Whether a device's store has accepted the identity its provider names
/// (docs/spec/runtime/kernel.yaml, Admitted).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Admitted(Stands),
    /// Since a sign-in moved it to another account, or its store was emptied, corrupted or signed
    /// out, until a settle runs with the deployment in reach, or its core reports an admission
    /// beyond the count it had reported then.
    Unadmitted(Stands, usize),
}

impl Admission {
    const fn stands(self) -> Stands {
        match self {
            Self::Admitted(stands) | Self::Unadmitted(stands, _) => stands,
        }
    }
}

/// The partition a device's store stands in: an account's, or the signed-out one a settle
/// admitted with no token or an emptying opened (docs/spec/runtime/kernel.yaml, Gated).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stands {
    Account,
    SignedOut,
}

/// Whether a device's session last heard the deployment answer, or an attempt failed since
/// (docs/spec/sync/driver.yaml, Reach).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Attempt {
    Answered,
    /// Its socket reset ([`Act::Refuse`]): out of reach until a socket opens again.
    Missed,
}

/// What an [`Act::Mark`] paints over its block's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Paint {
    /// Bold over its first half.
    Head,
    /// Bold over its second half.
    Tail,
    /// Bold cleared from the whole of it.
    Cleared,
}

impl Paint {
    /// The scalars of a text `length` long it paints, and whether it sets bold there.
    fn range(self, length: u32) -> (std::ops::Range<u32>, bool) {
        match self {
            Self::Head => (0..length / 2, true),
            Self::Tail => (length / 2..length, true),
            Self::Cleared => (0..length, false),
        }
    }
}

/// What a disk whose sync failed does to the frames laid since the last sync ([`Act::Unflush`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Disk {
    /// Keeps every one.
    #[default]
    Kept,
    /// Loses every one.
    Lost,
    /// Keeps the first and loses every one after it.
    Prefix,
    /// Rots the first and keeps every one after it (docs/spec/storage/outbox.md, Rot).
    Rotted,
}

impl Disk {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if hands the field by reference"
    )]
    const fn kept(&self) -> bool {
        matches!(self, Self::Kept)
    }

    const fn fault(self) -> storage::outbox::Fault {
        match self {
            Self::Kept => storage::outbox::Fault::Fails,
            Self::Lost => storage::outbox::Fault::Loses,
            Self::Prefix => storage::outbox::Fault::Keeps,
            Self::Rotted => storage::outbox::Fault::Rots,
        }
    }
}

/// The row an [`Act::Pry`] forges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Forge {
    /// A held field's entry naming the argument, of no ops (docs/spec/fields/log.yaml, Prepared).
    #[default]
    Held,
    /// A held field's entry of no ops and no argument, naming that block's `text` by a reference
    /// that is not its cell's: the deployment refuses it before it reads a chunk for its record
    /// (docs/spec/patterns.yaml, Contained).
    Astray,
}

impl Forge {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if hands the field by reference"
    )]
    const fn plain(&self) -> bool {
        matches!(self, Self::Held)
    }
}

/// The read of a file of calls an [`Act::Unread`] fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Read {
    /// Copy `copy` of the header of file `file`.
    Header { file: usize, copy: usize },
    /// Both copies of the header of file `file`.
    Headers { file: usize },
    /// The current file's region.
    Region,
    /// The current file's frames past its region.
    Frames,
    /// The current file, once the open compacts in its replay, which the probe makes it do.
    Compaction,
}

impl Read {
    const ALL: [Self; 9] = [
        Self::Header { file: 0, copy: 0 },
        Self::Header { file: 0, copy: 1 },
        Self::Header { file: 1, copy: 0 },
        Self::Header { file: 1, copy: 1 },
        Self::Headers { file: 0 },
        Self::Headers { file: 1 },
        Self::Region,
        Self::Frames,
        Self::Compaction,
    ];

    const fn armed(self) -> storage::outbox::Unread {
        match self {
            Self::Header { file, copy } => storage::outbox::Unread::Header { file, copy },
            Self::Headers { file } => storage::outbox::Unread::Headers { file },
            Self::Region => storage::outbox::Unread::Region,
            Self::Frames => storage::outbox::Unread::Frames,
            Self::Compaction => storage::outbox::Unread::Compaction,
        }
    }
}

/// What an [`Act::Reshut`] leaves of the file its close left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Reshut {
    /// A nonzero byte past the frames, as rot at rest leaves one.
    Stray,
    /// Copy `copy` of its header unread by the launch.
    Unread { copy: usize },
}

impl Reshut {
    const ALL: [Self; 3] = [
        Self::Stray,
        Self::Unread { copy: 0 },
        Self::Unread { copy: 1 },
    ];

    /// Leaves the closed store at `path` so.
    fn leave(self, path: &Path) -> Result<(), String> {
        let (file, name, mut bytes) = current(path)?;
        match self {
            Self::Stray => *bytes.last_mut().ok_or("an empty file of calls")? = 1,
            Self::Unread { copy } => {
                drop(storage::outbox::unread_at_open(
                    storage::outbox::Unread::Header { file, copy },
                ));
                return Ok(());
            }
        }
        std::fs::write(name, bytes).map_err(|error| error.to_string())
    }
}

/// The current file of calls of the store at `path`, of the higher epoch: its number, its name and
/// its bytes.
fn current(path: &Path) -> Result<(usize, String, Vec<u8>), String> {
    let path = path.to_str().ok_or("a store path that is no text")?;
    let mut files = Vec::new();
    for (file, name) in storage::outbox::names(path).into_iter().take(2).enumerate() {
        let bytes = std::fs::read(&name).map_err(|error| error.to_string())?;
        if bytes.starts_with(b"CEOUTBOX") {
            files.push((file, name, bytes));
        }
    }
    files
        .into_iter()
        .max_by(|(_, _, one), (_, _, two)| one.get(12..20).cmp(&two.get(12..20)))
        .ok_or_else(|| "no file of calls holds a header".to_owned())
}

/// How often any device synced a file of calls.
fn syncs() -> u64 {
    storage::FILES.read()[lsm::counted::Class::Outbox as usize].syncs
}

/// How an [`Act::Uncut`] fails its commit's outbox write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Tear {
    /// Its cut fails, its frames left whole.
    #[default]
    Whole,
    /// Its cut fails, its frames lost.
    Lost,
    /// Its cut fails, the first of its frames rotted and the rest whole.
    Rot,
    /// It fails before it stages a frame, so no cut is tried.
    Unstaged,
}

impl Tear {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if hands the field by reference"
    )]
    const fn whole(&self) -> bool {
        matches!(self, Self::Whole)
    }

    /// What the call answers where its frames are not read whole.
    const fn allowed(self) -> Option<&'static [Refused]> {
        match self {
            Self::Whole => None,
            Self::Lost | Self::Rot => Some(&[Refused::Code("EMBEDDED_STORAGE")]),
            Self::Unstaged => Some(&[Refused::Code("EMBEDDED_COMMIT_INDETERMINATE")]),
        }
    }
}

/// The space an [`Act::Page`] is made in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Placed {
    /// The room.
    #[default]
    Room,
    /// A private space device `at` is no member of, named by the hosted id a stale link carries,
    /// whose row its store never held: refused, never left waiting (docs/spec/fields/sealed.yaml,
    /// Unkeyed).
    Foreign,
    /// The co-member's space device `at` joined, which it seals into as a member
    /// (docs/spec/sync/keys.yaml, Join).
    Joined,
    /// A foreign space, under a parent page of another whose read the deployment refuses: one
    /// call naming two rows its store never held, one refused alone and the other answered
    /// (docs/spec/fields/sealed.yaml, Looked).
    Foreigners,
}

impl Placed {
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's skip_serializing_if hands the field by reference"
    )]
    const fn room(&self) -> bool {
        matches!(self, Self::Room)
    }
}

/// Whether a device's keys load (docs/spec/sync/keys.yaml, Slot, Recovery, Approved).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lock {
    Open,
    /// Locked since its rewind, a device its account's log does not name: its synced slot holds
    /// the recovery code its locked screen shows ([`Act::Recover`]), or its account's other device
    /// approves it ([`Act::Approve`]). `rolled`, its keychain's count of dropped keys before the
    /// rewind: one no later kept the key its account's log may name (docs/spec/sync/reclaim.yaml,
    /// Copies).
    Rewound {
        rolled: u32,
    },
    /// A new device its account's log does not name, its slot holding no recovery code: its
    /// account's other device approves it ([`Act::Approve`]).
    New,
}

/// Whether a device's host keeps replication started ([`Act::Stop`], [`Act::Start`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Replication {
    Started,
    /// A stop asked and settling, where every call parked on the deployment is judged
    /// (docs/spec/runtime/kernel.yaml, Loaded).
    Asked,
    Stopped,
}

/// What the rules make of a settling call, each case naming the rule that decides it.
#[derive(Clone)]
enum Expect {
    /// It returns: any refusal is red.
    Returns,
    /// It refuses with one of `codes`: a return is red, as is any other refusal.
    Refuses {
        codes: &'static [Refused],
        rule: &'static str,
    },
    /// It returns or refuses with one of any allowance's codes, as facts this world does not
    /// order decide.
    Either(Vec<Allowance>),
    /// It refuses with one of any allowance's codes: a return is red.
    RefusesAny(Vec<Allowance>),
}

impl Expect {
    /// The rule a return breaks, where one does.
    fn refuses(&self) -> Option<&'static str> {
        match self {
            Self::Refuses { rule, .. } => Some(rule),
            Self::RefusesAny(allowed) => allowed.last().map(|(_, rule)| *rule),
            Self::Returns | Self::Either(_) => None,
        }
    }

    /// An unslotted device's keyed write: its refusal comes at the commit, after the handler's
    /// own over a taken target (docs/spec/runtime/kernel.yaml, Slotted).
    fn slotted(taken: bool) -> Self {
        let slotted = (UNSLOTTED, "docs/spec/runtime/kernel.yaml, Slotted");
        Self::RefusesAny(if taken {
            vec![(THROWN, "principles.Convex"), slotted]
        } else {
            vec![slotted]
        })
    }

    /// principles.yaml, Reach: a viewer's write may also be refused by the app's own check,
    /// which its handler runs before any refusal at the commit, and a refusal a rule requires
    /// stays required.
    fn forbidden(self) -> Self {
        let forbidden = (FORBIDDEN, "principles.yaml, Reach");
        match self {
            Self::Returns => Self::Either(vec![forbidden]),
            Self::Refuses { codes, rule } => Self::RefusesAny(vec![forbidden, (codes, rule)]),
            Self::RefusesAny(mut allowed) => {
                allowed.insert(0, forbidden);
                Self::RefusesAny(allowed)
            }
            Self::Either(mut allowed) => {
                allowed.push(forbidden);
                Self::Either(allowed)
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    fn unmapped(self) -> Self {
        let unmapped = (UNMAPPED, "docs/spec/runtime/kernel.yaml, Mapped");
        match self {
            Self::Returns => Self::Either(vec![unmapped]),
            Self::Refuses { codes, rule } => Self::RefusesAny(vec![unmapped, (codes, rule)]),
            Self::RefusesAny(mut allowed) => {
                allowed.push(unmapped);
                Self::RefusesAny(allowed)
            }
            Self::Either(mut allowed) => {
                allowed.push(unmapped);
                Self::Either(allowed)
            }
        }
    }

    /// docs/spec/fields/base.yaml, Restart: a whole value written from a state its device no longer
    /// holds is refused, and a refusal a rule requires stays required.
    fn rewound(self) -> Self {
        let rewound = (REWOUND, "docs/spec/fields/base.yaml, Restart");
        match self {
            Self::Returns => Self::Either(vec![rewound]),
            Self::Refuses { .. } | Self::RefusesAny(_) => self,
            Self::Either(mut allowed) => {
                allowed.push(rewound);
                Self::Either(allowed)
            }
        }
    }

    /// docs/spec/storage/end.md, Sync
    /// docs/spec/mutations/online.yaml, Crossed
    fn crossed(self) -> Self {
        let crossed = (UNHELD, "docs/spec/mutations/online.yaml, Crossed");
        match self {
            Self::Returns => Self::Either(vec![crossed]),
            Self::Refuses { codes, rule } => Self::RefusesAny(vec![crossed, (codes, rule)]),
            Self::Either(mut allowed) => {
                allowed.push(crossed);
                Self::Either(allowed)
            }
            Self::RefusesAny(mut allowed) => {
                allowed.insert(0, crossed);
                Self::RefusesAny(allowed)
            }
        }
    }

    fn ended(self) -> Self {
        let ended = (ENDED, "docs/spec/storage/end.md, Sync");
        match self {
            Self::Returns => Self::Either(vec![ended]),
            Self::Refuses { codes, rule } => Self::Either(vec![ended, (codes, rule)]),
            Self::Either(mut allowed) => {
                allowed.push(ended);
                Self::Either(allowed)
            }
            Self::RefusesAny(mut allowed) => {
                allowed.insert(0, ended);
                Self::RefusesAny(allowed)
            }
        }
    }
}

/// A refusal a rule admits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// A typed code: a device's refusal carries it in the core's record, the deployment's in its
    /// thrown error's data (docs/spec/errors/codes.yaml, Bridged, Typed).
    Code(&'static str),
    /// The handler's own error, as the application's code throws it: no code of the core's, its
    /// data the application's.
    Thrown,
    /// [`Self::Thrown`] whose data's `code` is this one.
    Data(&'static str),
}

/// Drives `inputs` and then a fresh sign-in of `provider`, from its source or not.
fn signin(
    driven: &mut Driven,
    provider: u32,
    mut inputs: Vec<CoreInput<'static>>,
    source: bool,
) -> Result<(), String> {
    let call = driven.next_call();
    inputs.push(CoreInput::Auth {
        call,
        provider,
        source: if source {
            Sourced::Again
        } else {
            Sourced::None
        },
        fresh: true,
    });
    driven.drive(inputs)
}

/// A reaction or visit pending as its device's process went ([`Rooms::stood`]): its device and
/// the id it counts.
struct Stood {
    at: usize,
    of: String,
}

/// The emptyings a device's store has met: those its current core counted when last read, and
/// every one since the world began.
#[derive(Default)]
struct Emptied {
    read: u64,
    count: u64,
}

/// How a call left before it settled, so that its device keeps a `rejected` revision of its own
/// that no refusal of the deployment's names (docs/spec/mutations/revisions.yaml, Called).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Left {
    /// Its app went, or its caller heard it indeterminate as its store ended: the revision keeps
    /// whatever code its device refused it with.
    Went,
    /// Ended `signedOut`, its revision refused `EMBEDDED_REJECTED`, by the signout of the account
    /// it was laid naming, with the durable id it was laid under (docs/spec/runtime/kernel.yaml,
    /// Gated).
    SignedOut(String),
    /// Ended `signedOut` before a token named anyone, its revision refused `EMBEDDED_REJECTED`:
    /// laid naming no account, it runs as no account (docs/spec/runtime/kernel.yaml, Gated), with
    /// the durable id it was laid under.
    Unread(Option<String>),
    /// Sealed, laid with no caller left to hear it and carried across its store's emptying, its
    /// revision refused `EMBEDDED_UNHELD` (docs/spec/mutations/online.yaml, Crossed), with the
    /// durable id it was laid under.
    Crossed(Option<String>),
}

/// The calls that left before they settled, by device, path and how, with how many.
type Lefts = BTreeMap<(usize, String, Left), usize>;

/// A call that left laid naming no account while its source still stands: a token its provider's
/// host delivers binds it (docs/spec/runtime/kernel.yaml, Gated).
struct Bindable {
    name: String,
    mutation: Option<String>,
    /// Its place among the orphaned page creations, where it is one.
    orphan: Option<usize>,
}

/// A retired tab's call its account's signout ended: its device, durable id, path and that
/// account's partition.
type SignedOff = (usize, String, String, String);

/// What a refused revision a device's Not saved list showed names: a call's by the mutation id
/// it was laid under, a row's by the row's id, and the card dismissed by the refusal's revision id
/// it showed (docs/spec/mutations/revisions.yaml, Refused).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Refusal {
    Call(String),
    Row(String),
    /// The revision itself, removed from a store no emptying met since it was asked, so no outbox
    /// brings it back (docs/spec/mutations/revisions.yaml, Refused).
    Revision(String),
}

/// A card whose dismissal the deployment accepted: `crossed` where the store was emptied or rewound
/// since it was asked, so it stands or does not, and `beneath` the refusals its place kept as it was
/// asked, since one written there later brings it back
/// (docs/spec/mutations/revisions.yaml, Refused).
#[derive(Clone)]
struct Cleared {
    crossed: bool,
    beneath: BTreeSet<String>,
}

/// One device's refusals read once: its Not saved list's first page as the app's watch asks it,
/// with what that watch showed as the read returned, since a later read may file an id mapping
/// that renames a listed row; every card it shows; each refusal the app lists at a place a card
/// gave it (`rev:refused`), its rows by table and id and the revisions that keep a call; and every
/// `rejected` revision its partition keeps, reached or not (docs/spec/mutations/revisions.yaml,
/// Refused, Kept).
struct Unsaved {
    first: Value,
    open: Option<Value>,
    cards: Vec<Value>,
    listed: Vec<Value>,
    rows: BTreeSet<(String, String)>,
    calls: Vec<Value>,
    kept: Vec<Value>,
}

/// What a call on a refusal asked: its row's refusal removed (`rev:remove`), or the card showing it
/// cleared (`rev:dismiss`), `beneath` the refusals its place kept then.
enum Asked {
    Removed { row: String, mutation: String },
    Dismissed { beneath: BTreeSet<String> },
}

impl Asked {
    const fn path(&self) -> &'static str {
        match self {
            Self::Removed { .. } => "rev:remove",
            Self::Dismissed { .. } => "rev:dismiss",
        }
    }
}

/// A removal or dismissal of refusal `rev` whose device run returned: its device and that device's
/// seat, which no relaunch changes, the emptyings its store had met, and whether a backup older
/// than it has come back since.
struct Unrefused {
    at: usize,
    seat: u64,
    rev: String,
    emptied: u64,
    rewound: bool,
    asked: Asked,
}

/// A device's [`SignedOff`] entries, removed refusals, cleared cards and replayed calls as its
/// backup held them.
#[derive(Clone, Default)]
struct SignedBackup {
    signed: Vec<SignedOff>,
    removed: Vec<(usize, Refusal)>,
    cleared: Vec<((usize, String), Cleared)>,
    replayed: Vec<(usize, String)>,
    /// The id each reaction and visit the copy holds waiting counts.
    waiting: Vec<String>,
}

/// Where `revision`'s card stands: a row's scope, else its row; a call's, its own revision
/// (docs/spec/mutations/revisions.yaml, Refused).
fn place_of(revision: &Value) -> String {
    let text = |field: &str| revision.get(field).and_then(Value::as_str);
    if text("subject") == Some("row") {
        text("scope").or_else(|| text("rowId"))
    } else {
        text("revId")
    }
    .unwrap_or_default()
    .to_owned()
}

/// The call `revision` keeps, its path and arguments: a call's own, or the one a replayed write's
/// row keeps (docs/spec/mutations/revisions.yaml, Called).
pub(super) fn call_of(revision: &Value) -> Option<(String, Option<&Value>)> {
    let (held, args) = if revision.get("subject").and_then(Value::as_str) == Some("call") {
        (
            revision,
            revision.get("data").and_then(|data| data.get("args")),
        )
    } else {
        let held = revision.get("call")?;
        (held, held.get("args"))
    };
    Some((held.get("path")?.as_str()?.to_owned(), args))
}

/// Whether a call revision of device `at` that no forward names, laid under `mutation` and refusing
/// `(path, code)`, is a call of `left`, counting it: first an unread call laid under that id, then
/// one its account's signout ended, then one whose app went, then an unread call whose id is
/// unknown; only a `rejected` revision takes a `signedOut` end. The credit it took.
fn left(
    left: &mut Lefts,
    at: usize,
    mutation: &str,
    (path, code): &(Option<String>, Option<String>),
) -> Option<Left> {
    let path = path.as_ref()?;
    let rejected = code.as_deref() == Some("EMBEDDED_REJECTED");
    let unheld = code.as_deref() == Some("EMBEDDED_UNHELD");
    [
        (Left::Unread(Some(mutation.to_owned())), rejected),
        (Left::SignedOut(mutation.to_owned()), rejected),
        (Left::Crossed(Some(mutation.to_owned())), unheld),
        (Left::Went, true),
        (Left::Unread(None), rejected),
        (Left::Crossed(None), unheld),
    ]
    .into_iter()
    .find_map(|(how, allowed)| {
        let count = left
            .get_mut(&(at, path.clone(), how.clone()))
            .filter(|_| allowed)?;
        *count = count.checked_sub(1)?;
        Some(how)
    })
}

const UNHELD: &[Refused] = &[Refused::Code("EMBEDDED_UNHELD")];
/// [`UNHELD`] as a forwarded call's caller hears it, its code in the error's data.
const UNHELD_HEAD: &[Refused] = &[Refused::Data("EMBEDDED_UNHELD")];
const THROWN: &[Refused] = &[Refused::Thrown];
/// The app's refusal of a role below the one a write needs (`lib/access.ts`, `member`).
const FORBIDDEN: &[Refused] = &[Refused::Data("FORBIDDEN")];
/// A call naming a row whose own insert was refused, which no write will map: refused on the
/// device, or by the app's own read where the deployment runs it.
const UNMAPPED: &[Refused] = &[
    Refused::Code("EMBEDDED_DEPENDENCY_FAILED"),
    Refused::Data("NOT_FOUND"),
];
/// The mutation [`Act::Fail`] fails.
const TYPED: &str = "blocks:type";

/// docs/spec/fields/log.yaml, Unshown
const UNKEYED: &str = "a collaborative field's write was refused before it was keyed";
/// How the deployment's refusal of a block's `text` named by a reference that is not its cell's
/// ends (docs/spec/patterns.yaml, Contained).
const ASTRAY: &str = "is not blocks.text";
const ENDED: &[Refused] = &[
    Refused::Code("EMBEDDED_COMMIT_INDETERMINATE"),
    Refused::Code("EMBEDDED_HOSTED_INDETERMINATE"),
    Refused::Code("EMBEDDED_STORE_ENDED"),
];
const REWOUND: &[Refused] = &[Refused::Code("EMBEDDED_REJECTED")];
const SIGNED_OUT: &[Refused] = &[Refused::Thrown, Refused::Code("EMBEDDED_UNHELD")];
/// A laid call whose account signed out before it ran (docs/spec/runtime/kernel.yaml, Gated;
/// docs/spec/errors/codes.yaml, Rejected).
const ACCOUNT_ENDED: &[Refused] = &[Refused::Code("EMBEDDED_REJECTED")];
/// A call made in another account's tab, which runs as that account or ends with it.
const ACCOUNT: &[Refused] = &[Refused::Thrown, Refused::Code("EMBEDDED_REJECTED")];
/// A plain value a run writes to a sealed field of a keyed audience.
const PLAIN: &[Refused] = &[Refused::Code("EMBEDDED_INVALID_ARGUMENT")];
const UNSLOTTED: &[Refused] = &[
    Refused::Code("EMBEDDED_UNHELD"),
    Refused::Code("EMBEDDED_STORAGE"),
];
/// A stop judges a waiting mutation again: unheld, or a call only the deployment, no longer
/// configured, answers.
/// A keys call on a device its verified logs do not make a member (docs/spec/sync/keys.yaml,
/// Invited), or offline where they are not yet read.
const UNINVITED: &[Refused] = &[
    Refused::Code("EMBEDDED_INVALID_ARGUMENT"),
    Refused::Code("EMBEDDED_UNHELD"),
];
const STOPPED: &[Refused] = &[
    Refused::Code("EMBEDDED_UNHELD"),
    Refused::Code("EMBEDDED_OFFLINE"),
];

/// Whether a queued push of `path` can go only once its device holds a key: a `spaces:create`,
/// whose root it signs, or a call carrying a sealed value (docs/spec/sync/keys.yaml, Borne).
fn wants_key(path: &str, args: &Value) -> bool {
    path == "spaces:create"
        || matches!(args, Value::Object(args)
            if args.values().any(|value| matches!(value, Value::Bytes(_))))
}

/// Whether a call of `name` waiting for its provider's admission is laid in the outbox: a
/// replicated mutation, never one of the runtime's own (docs/spec/runtime/kernel.yaml, Gated).
fn laid(name: &str) -> bool {
    !name.starts_with("_embedded/") && !name.starts_with("local/")
}

/// Whether the deployment's scheduler runs each job its mutation schedules at once, or lags its
/// commits until the next quiet ([`Act::Lag`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scheduler {
    Prompt,
    Lagged,
}

/// Whether the deployment's `blocks:type` or `rev:dismiss` fails every record untyped
/// ([`Act::Fail`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handler {
    Sound,
    Failed,
    Undismissed,
}

/// Where a page stands in the trash, as the calls that returned left it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bin {
    Out,
    /// A trash returned, and no restore since.
    In,
    /// A restore or a purge returned, which its device ran before the deployment judged it, as
    /// the commits of two devices land in an order this world does not see: the next quiet reads
    /// where the deployment holds it.
    Either,
    /// Deleted for good, by a purge or the trash's expiry, or made in a store a copy replaced before
    /// it landed ([`Rooms::unparted`]).
    Gone,
}

/// A device's second tab: its provider, whether it signed in to another account than its
/// device's, the account its provider read as it opened, and the first of the three watches its
/// view of the page made as its provider.
#[derive(Clone, Copy)]
struct Tab {
    provider: u32,
    other: bool,
    account: Option<&'static str>,
    watches: u32,
}

/// The watches a tab's view of a page makes: the page, its top level of blocks, its space.
const TAB_WATCHES: u32 = 3;

/// A device's view of a page: its `pages:get` watch, its first `pages:blocks` page of the top
/// level (its `spaces:get` and `rev:newest` the two ids after it), and each level of the page's
/// body it reads, as the demo's editor reads a level a page at a time while its last page can
/// load more, the top level first and then the children of each block whose `nested` is set
/// (`demos/notes/lib/editor.ts`): the parent's id as the view lists it, null at the top, beside
/// the level's pages in order.
#[derive(Clone)]
struct View {
    get: u32,
    blocks: u32,
    levels: Vec<(Value, Vec<u32>)>,
    /// The `maximumRowsRead` its pages ask ([`Act::Open`], `split`); Convex's own limit where none.
    rows: Option<f64>,
    /// Each page's cursor and end cursor, null but for a split's halves.
    bounds: BTreeMap<u32, (Value, Value)>,
    /// Each page being split and its two halves, the page listed until both answered, as Convex's
    /// `usePaginatedQuery` keeps a split page until its halves load.
    splits: Vec<(u32, [u32; 2])>,
    /// The keys of the blocks its last release listed.
    listed: BTreeSet<String>,
    /// Its comments, once opened ([`Act::Remark`]).
    thread: Option<Thread>,
}

/// What a page view last answered one of its queries as it went, and where its device stood then
/// (**recreated**).
struct Went {
    at: usize,
    asked: (String, Vec<u8>),
    answer: Value,
    account: Option<&'static str>,
    changes: u64,
    /// The first watch made once it went.
    from: u32,
}

/// The value `answer` returned, none where it failed.
fn valued(answer: &CoreAnswer) -> Option<Value> {
    match answer {
        CoreAnswer::Returned { value } => Value::decode(value).ok(),
        _ => None,
    }
}

/// The rows `answer` lists: a page of a paginated list's, else the answer itself.
fn entries(answer: &Value) -> &[Value] {
    match answer.get("page") {
        Some(Value::Array(rows)) => rows,
        _ => std::slice::from_ref(answer),
    }
}

/// A view's comments: their watch, and the body each comment's last keystroke from it typed.
#[derive(Clone)]
struct Thread {
    watch: u32,
    typed: BTreeMap<String, String>,
}

/// One level of a view, as its device released it: its rows in order, and whether its last page
/// answered that none follow.
struct Level {
    parent: Value,
    rows: Vec<Value>,
    whole: bool,
}

struct Block {
    page: usize,
    key: String,
    /// The text the demo's editor shows of the block on each device, as it last typed it.
    text: [String; DEVICES],
    removed: Removal,
    /// The block it was split from: a removal of that one, landing first, refuses the split.
    from: Option<usize>,
    /// The sample block it stands beneath, whose removal takes it too, as `blocks:remove` deletes
    /// everything beneath what it names, until a call moves it out.
    under: Option<usize>,
    /// The device whose call made it in this history, that call, and what that device met from
    /// the quiet before the call to the quiet after it: what a **lost** block was lost to.
    made: Option<Made>,
    /// A line of a paste: held by every check, picked by no act on a block.
    pasted: bool,
    /// The row as its devices name it: the one its making call returned, or a seeded block's
    /// lineage (docs/spec/storage/ids.md, First).
    row: Option<Value>,
}

/// What a missing block's device keeps of the refusal of the record that made it.
enum Maker {
    /// No refusal of its making record that the device keeps.
    Unkept,
    /// The refused insert, its making no split of a block its device lists.
    Kept,
    /// The refused insert of a split, kept once `from`, the block it split, holds a `rejected`
    /// revision under `mutation` too on page `page`, found by its lineage; `absent`, the id the
    /// deployment's `NOT_FOUND` refusal named; `emptied`, whether its device's store was emptied
    /// since the split.
    Split {
        at: usize,
        page: (usize, Value),
        from: usize,
        mutation: String,
        absent: Option<String>,
        emptied: bool,
    },
}

/// Whether a split's device could hold the deployment's copy of the block it split, which the
/// split's `rejected` revision of that block stands on (docs/spec/mutations/revisions.yaml,
/// Archive).
#[derive(Clone, Copy)]
enum Landed {
    /// The deployment refused the split `NOT_FOUND` naming the block, which the world neither began
    /// with nor removed: it held none.
    Never,
    Maybe,
}

/// The refused splits of one source on one device's page: the source's key and lineage, each
/// mutation whose patch of the source must be kept, whether its device could hold the source's
/// landed copy, and the blocks it made.
struct Patches {
    page: (usize, Value),
    key: String,
    row: String,
    emptied: bool,
    wanted: BTreeMap<String, (Landed, Vec<usize>)>,
}

/// Whether a block was removed (docs/spec/mutations/online.yaml, Offline).
enum Removal {
    Kept,
    /// The device whose call removed it, that call, and what that device met around it, as
    /// `made` records its making.
    Removed(Made),
    /// A remove its device made went with its app before it settled, or answered indeterminate:
    /// durable once it ran, it may land or not. The oracle cannot tell whether it ran: no bench host exposes the store's
    /// outbox, and a view may answer with the deployment's copy (principles.Deterministic), so a
    /// view that lists the block shows nothing and one that dropped it still leaves the deployment
    /// free to refuse the remove (docs/spec/storage/outbox.md, Kept). A block whose making went
    /// with a store a copy replaced ([`Rooms::unparted`]) may land or not too.
    Went,
}

impl Removal {
    const fn made_mut(&mut self) -> Option<&mut Made> {
        match self {
            Self::Removed(made) => Some(made),
            Self::Kept | Self::Went => None,
        }
    }
}

/// A page put back to a savepoint.
struct Revert {
    by: usize,
    page: usize,
    rev: String,
    /// How many blocks the world had made by the first quiet its device reached the deployment at,
    /// none before it: the revert landed by then, so it deletes no block made since.
    landed: Option<usize>,
}

impl Revert {
    /// Whether it deletes block `made`, of the deployment's `saved` blocks.
    fn deletes(&self, (block, made): (usize, &Block), saved: &[serde_json::Value]) -> bool {
        self.page == made.page
            && self.landed.is_none_or(|made_before| block < made_before)
            && !saved.iter().any(|row| {
                row["revId"].as_str() == Some(self.rev.as_str())
                    && row["key"].as_str() == Some(made.key.as_str())
            })
    }
}

struct Made {
    by: usize,
    call: &'static str,
    /// Its device's store was emptied since (docs/spec/mutations/revisions.yaml, Own).
    emptied: bool,
    /// The deployment did not hold it as that store emptied, so its outbox replays it
    /// (docs/spec/storage/outbox.md, Hidden).
    replayed: bool,
    amid: BTreeSet<&'static str>,
    since: Since,
}

/// Where a made block's history stands since its call settled.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Since {
    /// The deployment out of its device's reach throughout: its co-member can have it from their
    /// link alone.
    Unsent,
    /// Its device reached the deployment, and no quiet has passed.
    Sent,
    /// A quiet has passed, closing `amid`.
    Quieted,
}

/// A device's removal from a space by its co-member (**excluded**).
struct Expelled {
    /// The space, by its id as the removed device names it.
    space: Value,
    /// How many blocks the history held as the removal settled: every later one is sealed past it.
    blocks: usize,
}

/// One history's world.
pub(super) struct Rooms {
    world: World,
    space: Value,
    pages: Vec<Page>,
    blocks: Vec<Block>,
    /// Calls that have not settled, in the order they were made.
    pending: Vec<Unsettled>,
    /// Each device's admissions counted as its Signout or Reauth act signed it in again, while
    /// that sign-in is not admitted.
    signing: [Option<(usize, Option<&'static str>)>; DEVICES],
    /// Each retired tab's call its account's signout ended, by device, durable id, path and the
    /// partition of that account: its revision is kept there alone
    /// (docs/spec/mutations/revisions.yaml, Called).
    signed_off: Vec<SignedOff>,
    /// Each backed-up device's `signed_off` entries, dismissed calls and replayed calls as its
    /// backup held them, which a rewind restores with the store.
    signed_backup: BTreeMap<usize, SignedBackup>,
    /// Each device's second tab while it is open.
    tabs: [Option<Tab>; DEVICES],
    /// Every check that failed, its name and what it found.
    failed: Vec<(&'static str, String)>,
    /// Each answer of a view that went which no view since has answered again (**recreated**).
    went: Vec<Went>,
    watches: u32,
    /// The calls this world handed its devices: a quiet runs until a collect hands none.
    calls: u32,
    /// The block keys handed out: a call that has not settled still holds its key.
    keys: usize,
    /// Alice's sample pages not opened yet, each with its blocks as the deployment wrote them.
    samples: Vec<Sample>,
    /// What each device met since the last quiet: offline, a reconnect, a stall, a sign-in
    /// again, a relaunch, a power cut.
    episodes: [BTreeSet<&'static str>; DEVICES],
    /// The spaces each device is seated in (`spaces:seat`), and the views whose `spaces:get`
    /// has not answered yet, each `(device, watch, space)`.
    seated: Vec<(usize, Value)>,
    seating: Vec<(usize, u32, Value)>,
    /// The spaces each device seated itself, rooting their keyring, whose log it has not read
    /// since in reach of the deployment (docs/spec/sync/keys.yaml, Borne).
    unordered: Vec<(usize, Value)>,
    /// The shared space Alice's sample pages are in (`samples:workspace`).
    plain: Value,
    /// Whether each device's store has a backup a rewind restores.
    backed: [bool; DEVICES],
    /// Whether each device's keys load in each account it signed in to, or it is a device that
    /// account's log does not name: one it never rooted, until approved, is new
    /// (docs/spec/sync/keys.yaml, Slot), as its slot is named by its partition.
    locks: BTreeMap<(usize, &'static str), Lock>,
    /// The page call whose commit [`Act::Uncut`] failed so that its frames are not read whole,
    /// until it settles.
    torn: Torn,
    /// Whether each device's host keeps replication started.
    replication: [Replication; DEVICES],
    /// Whether each device's store accepted its provider's identity.
    admissions: [Admission; DEVICES],
    attempts: [Attempt; DEVICES],
    /// Each comment [`Act::React`] reacted to, by the deployment's id: the count the deployment
    /// held before the first, and the reactions called since, each once as it is called, since a
    /// relaunch keeps a call the deployment decides (docs/spec/mutations/online.yaml, Offline) and
    /// [`Self::unrun`] counts those a restart may have ended unrun, less each an open ended laid
    /// naming no account, which never runs (docs/spec/runtime/kernel.yaml, Gated), as
    /// [`Self::visited`] counts.
    reacted: std::collections::BTreeMap<String, (i64, u32)>,
    /// Each page [`Act::Visit`] visited, by its [`Page::id`] whatever id its device named it by:
    /// the visits called, each once as it is called, as [`Self::reacted`] counts.
    visited: std::collections::BTreeMap<String, u32>,
    scheduler: Scheduler,
    handler: Handler,
    /// Each visit's refusal a caller heard, by its device, the page's [`Page::id`] and the code:
    /// the deployment's refusals beyond them reached no caller, so their device keeps each as a
    /// revision of the call (docs/spec/mutations/revisions.yaml, Called).
    heard: std::collections::BTreeMap<(usize, String, String), u32>,
    /// Each reaction and visit a restart may have ended unrun, by the id it counts: one called
    /// behind another call of its device still pending then, which waits unrun behind it, where a
    /// reaction or visit the deployment decides waits apart with nothing behind it
    /// (docs/spec/runtime/kernel.yaml, Loaded, Admitted).
    unrun: std::collections::BTreeMap<String, u32>,
    /// Each reaction and visit a restored copy held waiting, by the id it counts: the copy may run
    /// it once more, under a writer of its own (docs/spec/storage/outbox.md, Twice).
    copied: std::collections::BTreeMap<String, u32>,
    /// Each reaction and visit pending as its device's process went, by the id it was laid under,
    /// kept across later relaunches: one still laid at the end as a gated call bound to an account no live provider
    /// of its device names stands, waiting for that account (docs/spec/runtime/kernel.yaml,
    /// Gated), where one the outbox no longer holds, or holds bound to an account signed in, is
    /// lost unless the deployment refused its forward, laid again under an id of its own
    /// (docs/spec/storage/outbox.md, Parked).
    stood: BTreeMap<String, Stood>,
    /// Each forward a device's core sent, by the id its call was laid under, written as the core
    /// hands it off: a parked call's own id, or a forward's when the call went out directly
    /// (docs/spec/storage/outbox.md, Parked, Forwarded).
    forwards: BTreeMap<String, String>,
    /// Each device's Members sheet: its `members:refused` watch, `members:list` the id after it.
    sheets: [u32; DEVICES],
    /// The role each device's newest change since the last quiet asked for its co-member, who
    /// only it changes: once quiet, a role the deployment holds otherwise is a change it refused,
    /// which its sheet must show (docs/spec/mutations/revisions.yaml, Archive, Own).
    asked: [Option<&'static str>; DEVICES],
    /// The accounts the deployment may hold a viewer of the room, from a demotion asked
    /// ([`Act::Role`]) until a quiet finds it holds another role: the room writes of each device
    /// calling as one may be refused by the app's own check.
    viewers: BTreeSet<&'static str>,
    /// The first comment the deployment holds outside the room and in it, by `room`, with its
    /// reactions, as the count beside it showed at the last step: what a reaction offers.
    comments: [Option<(String, i64)>; 2],
    /// The reactions whose callers heard `EMBEDDED_STORE_ENDED`, by device and comment, until
    /// [`Act::Reissue`] makes them again.
    ended: Vec<(usize, String)>,
    /// The watch of `_embedded/keys:state` each device's app holds, which its locked screen
    /// shows (docs/spec/sync/keys.yaml, Unlocked).
    keyed: [u32; DEVICES],
    /// The watch of `rev:unsaved` each device's app holds, its Not saved list
    /// (docs/spec/mutations/revisions.yaml, Called).
    unsaved: [u32; DEVICES],
    /// Each device's own space to share and whether it is sealed, the links minted and not opened, each `(the device it is
    /// for, its text)`, and the co-member's space each device is in.
    shared: [Option<(Value, bool)>; DEVICES],
    links: Vec<(usize, String)>,
    inside: [Option<Value>; DEVICES],
    /// The space each device last left (`members:remove` of itself).
    quit: [Option<Value>; DEVICES],
    /// The join pages open, each `(device, its invites:get watch, the token)`: the page runs
    /// `spaces:join` once it shows the invite, as every app's Join button does.
    joining: Vec<(usize, u32, Value)>,
    /// The room's page creations whose app went, or whose store ended keeping them, before they
    /// settled (docs/spec/storage/end.md, Sync), which this world never learns the pages of, each
    /// `(device, own)`: its device, and whether that device stood in
    /// its own account's partition then. Each lands once or is refused
    /// (docs/spec/storage/outbox.md, Twice), or, made in another account's partition or one its
    /// device has left since, waits laid for that partition's keys or next session
    /// (docs/spec/runtime/kernel.yaml, Loaded; docs/spec/patterns.yaml, Subject).
    /// Last, how it left: laid naming no account, its token unread, until a token its host
    /// delivers names someone.
    orphaned: Vec<(usize, bool, Option<String>, bool)>,
    /// The calls left laid naming no account whose source still stands, by device, provider and
    /// whether that source is its tab's.
    bindable: BTreeMap<(usize, u32, bool), Vec<Bindable>>,
    /// The person each standing source's last token read named, by device and whether the source
    /// is its tab's: a call made as it binds to them, another read pending or not
    /// (docs/spec/runtime/kernel.yaml, Gated).
    read: BTreeMap<(usize, bool), &'static str>,
    /// The device that made each space, by the id its `spaces:create` answered: no act removes a
    /// space and no app rule refuses its own user's create, so once quiet the deployment holds
    /// each (**lost**, principles.NoLoss).
    spaces: BTreeMap<String, usize>,
    /// Those of [`Self::spaces`] the deployment held when their maker's store was emptied, whose
    /// first Key may never land (docs/spec/sync/keys.yaml, Borne).
    stranded: BTreeSet<String>,
    /// Each page and space a device held or made that an emptying of its store took from it, until
    /// it shows the page again (**opened**).
    taken: BTreeSet<(usize, String)>,
    /// How many of the deployment's decisions an earlier quiet judged pages' bins by.
    binned: usize,
    /// The trashes each page's devices saw return since the last quiet.
    trashed: BTreeMap<usize, usize>,
    /// Pages whose trash waits unsent in a partition its device has left.
    unsent_trashes: BTreeSet<usize>,
    /// Those of [`Self::spaces`] made private, which seal a block's text
    /// (docs/spec/fields/sealed.yaml, Audience).
    private: BTreeSet<String>,
    /// The calls that answered `left`, by device and name and the id its outbox keeps each under
    /// ([`Self::returned`]).
    left_kept: Vec<(usize, String, String)>,
    /// Where each device's sync thread turned slow ([`Act::Slow`]): the pages made until then.
    slowed: [Option<usize>; DEVICES],
    /// The pages made while a disk that then lost frames held them unsynced: each lost with them
    /// or not, as the reopened store read them, which the next quiet reads where the deployment
    /// holds it (principles.NoLoss; docs/spec/storage/end.md, Sync).
    unkept: Vec<usize>,
    /// The calls that left before they settled, each `(device, path)` and how (**called**).
    left: Lefts,
    /// The emptyings each device's store has met (docs/spec/mutations/online.yaml, Crossed).
    emptied: BTreeMap<usize, Emptied>,
    /// The made calls of each device's current core whose throw it refused `EMBEDDED_UNHELD` in
    /// place, crossed, until their answer is judged (docs/spec/mutations/online.yaml, Crossed).
    replaced: BTreeMap<usize, BTreeSet<u32>>,
    /// The durable ids, by device, of crossed calls whose throw a core refused in place that no
    /// stayed call has claimed yet (docs/spec/mutations/online.yaml, Crossed).
    unclaimed: BTreeSet<(usize, String)>,
    /// The sealed calls each device's caller heard indeterminate that stay laid with no caller
    /// left, by device and durable id, each its path and the emptyings its store had met when it
    /// was made: an emptying after that crosses it (docs/spec/mutations/online.yaml, Crossed).
    stayed: BTreeMap<(usize, String), (String, u64)>,
    /// What each device's outbox holds unanswered, by partition.
    outboxes: Outboxes,
    /// The forged inserts that ran ([`Then::Forged`]), each `(device, its block's key)`: once
    /// quiet the deployment holds none, and every member seated in a room beside the device
    /// convicts it.
    forgers: Vec<(usize, String, bool)>,
    /// The foreign spaces a page call named, so the next names another while one is left.
    foreigners: Vec<Value>,
    /// The purges devices ran since the last quiet, each `(device, page)`.
    archived: Vec<(usize, usize)>,
    /// What only each device's store holds, read at the last quiet: the `rejected` revisions of
    /// each page, and each page whose pin it toggled, whether its answer left it pinned (**kept**).
    kept: [BTreeMap<usize, Kept>; DEVICES],
    /// Each page a device kept a `rejected` revision of in a partition it then left, with that
    /// device and partition: it lists the revision again only once back in it.
    refused_left: BTreeSet<(usize, usize, String)>,
    /// Beside each pin, the id its toggle named the page by, its `_id` on that device: a store
    /// emptied unreadable loses the pair that reaches it by the deployment's id
    /// (docs/spec/storage/outbox.md, Kept; docs/spec/storage/ids.md, Reached).
    pins: [BTreeMap<usize, (bool, Value)>; DEVICES],
    /// Each savepoint taken that returned: the device that took it, its page and its `revId`.
    savepoints: Vec<(usize, usize, String)>,
    /// Removals and dismissals of refusals whose device run returned, judged once quiet.
    removals: Vec<Unrefused>,
    /// The deployment's decisions of `rev:remove` and `rev:dismiss` already judged, by mutation.
    unrefuses: BTreeSet<String>,
    /// Each revert made, landed or not.
    reverts: Vec<Revert>,
    /// The keystrokes typing a `z` made since the last quiet, each `(device, block)`, and those
    /// of them made before their device's app closed or while the deployment failed `blocks:type`
    /// ([`Act::Fail`]), with no rewrite of the block since: the outbox sends each again, or the
    /// deployment refuses its stub, so once quiet the deployment's text holds a `z` or the
    /// device's page view shows its refusal (**closed**); one laid while a sign-in was pending
    /// names the account it waits for, judged once its device signs in to it
    /// (docs/spec/runtime/kernel.yaml, Gated).
    typed: Vec<(usize, usize, u64, u64)>,
    closed: Vec<Closed>,
    /// The savepoints and whole values (`blocks:edit`) each page took: one taken after a keystroke
    /// of `closed` stands over its refusal on the page view, since `pages:newest` answers the
    /// page's newest revision across its row and its blocks
    /// (docs/spec/mutations/revisions.yaml, Scope).
    saves: BTreeMap<usize, u64>,
    /// The cell edits each table block took, which pick its next edit's cell, and those that
    /// returned since the last quiet, each `(block, (place, row), column, text)` (**tabled**).
    edits: BTreeMap<usize, usize>,
    celled: Vec<(usize, (usize, String), usize, String)>,
    /// The forged argument rows that ran ([`Then::Pried`]), each its device, its block's key, the
    /// key and text of the block its row named, whether its device was shown that block, and its
    /// form.
    pried: Vec<(usize, String, String, String, bool, Forge)>,
    /// The letters `blocks:edit` has added, which pick the next, and each edit that returned
    /// since the last quiet with no rewrite of its block since, `(device, block, letter)`
    /// (**edited**).
    letters: u32,
    edited: Vec<(usize, usize, char)>,
    /// A split whose call went with its app's close, by the block it splits and the key of the
    /// block it makes: the outbox lands it, carrying what its app typed past the cut (**closed**).
    unanswered_splits: Vec<(usize, String)>,
    /// Each device's Trash screen, while it is open: its `pages:trashed` watch.
    trashes: [Option<u32>; DEVICES],
    /// The mark each block's writes made since the last quiet (**marked**).
    formatted: BTreeMap<usize, Formatted>,
    /// How many of the deployment's refused records an earlier quiet judged (**marked**).
    judged: usize,
    /// The refused records [`Self::caused`] has judged.
    caused: usize,
    /// Whether the deployment has reset its state.
    rotated: bool,
    /// The rows' `_id`s its tables held as it was last reset, which the reset mints again
    /// (docs/spec/sync/reset.md, Ids).
    reminted: BTreeSet<String>,
    /// Each refusal a device removed, by its device and what it names (**called**).
    withdrawn: BTreeSet<(usize, Refusal)>,
    /// Each card a device's app cleared, by the refusal it showed.
    cleared: BTreeMap<(usize, String), Cleared>,
    /// The places each device's cards ever gave its app, a dismissed one's among them.
    places: [BTreeSet<String>; DEVICES],
    /// Each call a device's outbox replayed after its store was emptied, by its device and mutation
    /// id (**called**; docs/spec/storage/outbox.md, Reconcile).
    replayed: BTreeSet<(usize, String)>,
    /// Each block saved as its device showed it, its key and that text: no run of it takes a
    /// letter, the deployment's head among them (**edited**).
    resaved: BTreeSet<(String, String)>,
    /// The accounts each device's calls were bound to, by device and function (**identity**).
    bound: BTreeMap<(usize, String), Bound>,
    /// Each account a device's session ever stood in (**alone**).
    stood_in: BTreeSet<(usize, &'static str)>,
    /// The application mutations the world's setup ran, which no call of the oracle's made.
    setup: usize,
    searches: Searches,
    /// The rows [`Self::disclosed`] has yet to judge, each naming an id no row of the deployment
    /// has carried since it was shown.
    delivered: Vec<Delivered>,
    /// The files the devices attached (**filed**).
    attached: Vec<Attached>,
    /// The space each device was removed from, until it joins one again.
    removed: [Option<Expelled>; DEVICES],
    /// The demo's pack and the directory of the devices' stores, where a launched device opens.
    pack: String,
    dir: PathBuf,
}

impl Rooms {
    #[expect(
        clippy::too_many_lines,
        reason = "one field a piece of the model's state"
    )]
    pub(super) fn open(
        pack: &str,
        program: &str,
        dir: &Path,
        entropy: u64,
    ) -> Result<Self, String> {
        drop(std::fs::remove_dir_all(dir));
        super::super::device::entropy_reset();
        remote::restated::clear();
        remote::ARGUED.with_borrow_mut(Vec::clear);
        let (mut world, space, held) = super::space(pack, program, dir, entropy, None)?;
        let mut second = Peer::new("alice", 3, Driven::apart(pack, &dir.join("alice-second"))?);
        second.boot()?;
        world.peers.push(second);
        world.settle()?;
        let first = super::within(&mut world.socket, "pages", "space", &space)?;
        let pages = vec![Page {
            id: first,
            by: 0,
            space: space.clone(),
            alone: None,
            views: Default::default(),
            title: Default::default(),
            seen: std::array::from_fn(|at| at != SECOND),
            bin: Bin::Out,
            pasted: false,
            titled: Some(0),
            sample: false,
        }];
        let rows = world.socket.rows("blocks")?;
        let mut blocks = Vec::new();
        for key in held {
            let Value::String(key) = key else {
                return Err("a block key that is no string".to_owned());
            };
            let row = rows
                .iter()
                .find(|row| row["key"].as_str() == Some(&key))
                .and_then(lineage)
                .map(|id| Value::String(id.to_owned()));
            blocks.push(Block {
                page: 0,
                key,
                text: Default::default(),
                removed: Removal::Kept,
                from: None,
                under: None,
                made: None,
                pasted: false,
                row,
            });
        }
        let samples = samples(&mut world.socket, &space)?;
        let plain = samples
            .first()
            .map_or(Value::Null, |(page, _)| page.space.clone());
        // Alice's second device, absent, is new.
        let locks = (0..SECOND)
            .filter_map(|at| Some(((at, world.peers.get(at)?.user), Lock::Open)))
            .collect();
        let setup = world.socket.ran()?.len();
        let mut rooms = Self {
            world,
            seated: (0..SECOND).map(|at| (at, space.clone())).collect(),
            space,
            pages,
            blocks,
            samples,
            episodes: Default::default(),
            unordered: Vec::new(),
            seating: Vec::new(),
            plain,
            backed: [false; DEVICES],
            locks,
            torn: Torn::Idle,
            replication: [Replication::Started; DEVICES],
            admissions: [Admission::Admitted(Stands::Account); DEVICES],
            attempts: [Attempt::Answered; DEVICES],
            reacted: std::collections::BTreeMap::new(),
            visited: std::collections::BTreeMap::new(),
            scheduler: Scheduler::Prompt,
            handler: Handler::Sound,
            heard: std::collections::BTreeMap::new(),
            unrun: std::collections::BTreeMap::new(),
            copied: std::collections::BTreeMap::new(),
            stood: BTreeMap::new(),
            forwards: BTreeMap::new(),
            pending: Vec::new(),
            signing: [None; DEVICES],
            signed_off: Vec::new(),
            signed_backup: BTreeMap::new(),
            tabs: [None; DEVICES],
            failed: Vec::new(),
            went: Vec::new(),
            watches: WATCHES,
            calls: 0,
            keys: 0,
            sheets: [0; DEVICES],
            asked: Default::default(),
            viewers: BTreeSet::new(),
            comments: Default::default(),
            ended: Vec::new(),
            keyed: [0; DEVICES],
            unsaved: [0; DEVICES],
            shared: Default::default(),
            links: Vec::new(),
            inside: Default::default(),
            quit: Default::default(),
            joining: Vec::new(),
            orphaned: Vec::new(),
            bindable: BTreeMap::new(),
            read: BTreeMap::new(),
            spaces: BTreeMap::new(),
            stranded: BTreeSet::new(),
            taken: BTreeSet::new(),
            binned: 0,
            trashed: BTreeMap::new(),
            unsent_trashes: BTreeSet::new(),
            private: BTreeSet::new(),
            left_kept: Vec::new(),
            slowed: [None; DEVICES],
            unkept: Vec::new(),
            foreigners: Vec::new(),
            left: BTreeMap::new(),
            emptied: BTreeMap::new(),
            replaced: BTreeMap::new(),
            unclaimed: BTreeSet::new(),
            stayed: BTreeMap::new(),
            outboxes: Outboxes::default(),
            forgers: Vec::new(),
            archived: Vec::new(),
            kept: Default::default(),
            refused_left: BTreeSet::new(),
            pins: Default::default(),
            savepoints: Vec::new(),
            removals: Vec::new(),
            unrefuses: BTreeSet::new(),
            reverts: Vec::new(),
            typed: Vec::new(),
            closed: Vec::new(),
            saves: BTreeMap::new(),
            edits: BTreeMap::new(),
            celled: Vec::new(),
            pried: Vec::new(),
            letters: 0,
            edited: Vec::new(),
            unanswered_splits: Vec::new(),
            trashes: Default::default(),
            formatted: BTreeMap::new(),
            judged: 0,
            caused: 0,
            rotated: false,
            reminted: BTreeSet::new(),
            withdrawn: BTreeSet::new(),
            cleared: BTreeMap::new(),
            places: Default::default(),
            replayed: BTreeSet::new(),
            resaved: BTreeSet::new(),
            bound: BTreeMap::new(),
            stood_in: BTreeSet::new(),
            setup,
            searches: Searches::default(),
            delivered: Vec::new(),
            attached: Vec::new(),
            removed: Default::default(),
            pack: pack.to_owned(),
            dir: dir.to_path_buf(),
        };
        for at in 0..SECOND {
            rooms.view(at, 0, false)?;
            rooms.sheet(at)?;
        }
        for at in 0..DEVICES {
            rooms.keyed(at)?;
        }
        rooms.world.settle()?;
        rooms.screens()?;
        Ok(rooms)
    }

    fn online(&self, at: usize) -> bool {
        self.world.peer(at).is_ok_and(|peer| peer.online)
    }

    /// Device `at`'s host stops replication: once the world settles, every call the device made
    /// has settled but a replicated mutation still waiting, laid in the outbox, which waits on
    /// unanswered as Convex's client keeps a mutation pending offline (**stopped**,
    /// docs/spec/runtime/kernel.yaml, Loaded, Admitted).
    fn stop(&mut self, at: usize) -> Result<(), String> {
        let peer = self.world.peer_mut(at)?;
        // docs/spec/runtime/kernel.yaml, Admitted
        if self.signing[at].map(|signing| signing.0) == Some(peer.driven.identified()) {
            for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                if matches!(pending.excuse, Excuse::Unadmitted) && !laid(&pending.name) {
                    pending
                        .excuse
                        .widen(STOPPED, "docs/spec/runtime/kernel.yaml, Admitted");
                }
            }
        }
        self.admitted();
        let peer = self.world.peer_mut(at)?;
        peer.driven.replicate(false)?;
        if let Some(replication) = self.replication.get_mut(at) {
            *replication = Replication::Asked;
        }
        self.settle()?;
        self.collect()?;
        if let Some(replication) = self.replication.get_mut(at) {
            *replication = Replication::Stopped;
        }
        let unsettled: Vec<_> = (self.pending.iter())
            .filter(|pending| pending.at == at && !laid(&pending.name) && !self.left(pending))
            .map(|pending| {
                let name = &pending.name;
                (
                    "stopped",
                    format!("device {at}'s {name} never settled once its host stopped replication"),
                )
            })
            .collect();
        self.failed.extend(unsettled);
        Ok(())
    }

    /// Whether `pending` is bound to an account its device then left for another, so it waits for
    /// a provider naming it, whatever else its acts allow it, unless a sign-out already decided it
    /// (docs/spec/runtime/kernel.yaml, Gated).
    fn left(&self, pending: &Unsettled) -> bool {
        !matches!(pending.excuse, Excuse::Ran(_) | Excuse::Ended)
            && (pending.bind.account())
                .zip(self.account(pending.at))
                .is_some_and(|(bound, now)| bound != now)
    }

    /// A turn of the world's outside [`Self::settle`] may admit a store, one offline naming the
    /// identity it already holds (docs/spec/runtime/kernel.yaml, Admitted).
    fn admitted(&mut self) {
        for (at, peer) in self.world.peers.iter().enumerate().take(DEVICES) {
            if let Admission::Unadmitted(_, reported) = self.admissions[at]
                && peer.driven.identified() > reported
            {
                self.admissions[at] = Admission::Admitted(if peer.token.is_empty() {
                    Stands::SignedOut
                } else {
                    Stands::Account
                });
            }
        }
    }

    /// Device `at`'s host starts replication again, where it stopped it.
    fn start(&mut self, at: usize) -> Result<(), String> {
        if self.replication.get(at) != Some(&Replication::Stopped) {
            return Ok(());
        }
        let peer = self.world.peer_mut(at)?;
        peer.driven.replicate(true)?;
        if let Some(replication) = self.replication.get_mut(at) {
            *replication = Replication::Started;
        }
        Ok(())
    }

    /// Every device's turn until none asks anything ([`World::settle`]): a store in reach of
    /// the deployment accepts its provider's identity (docs/spec/runtime/kernel.yaml, Admitted).
    fn settle(&mut self) -> Result<(), String> {
        self.world.settle()?;
        for at in 0..DEVICES {
            if self.reached(at) {
                let signed_out = self.world.peer(at).is_ok_and(|peer| peer.token.is_empty());
                self.admissions[at] = Admission::Admitted(if signed_out {
                    Stands::SignedOut
                } else {
                    Stands::Account
                });
                self.unordered.retain(|(device, _)| *device != at);
            }
        }
        Ok(())
    }

    /// Whether device `at` can reach the deployment: its network up and its sockets taken.
    fn reached(&self, at: usize) -> bool {
        self.world.peer(at).is_ok_and(|peer| {
            peer.online
                && !peer.refused
                && (self.attempts[at] == Attempt::Answered || peer.socket.is_some())
        }) && self.replication.get(at) == Some(&Replication::Started)
    }

    /// The deployment refuses device `at`'s sockets, its open one reset, or takes them again. A
    /// refused core waits on Convex's reconnect backoff, a clock this world does not run, so a
    /// network change, which dials at once, stands in for its wake.
    fn refuse(&mut self, at: usize, refused: bool) -> Result<(), String> {
        let peer = self.world.peer_mut(at)?;
        if peer.refused == refused {
            return Ok(());
        }
        peer.refused = refused;
        if refused {
            self.attempts[at] = Attempt::Missed;
            if let Some(socket) = peer.socket.take() {
                peer.driven.drive(vec![CoreInput::Closed {
                    socket,
                    reason: "reset".to_owned(),
                    code: None,
                }])?;
            }
        } else if peer.online {
            peer.driven.drive(vec![
                CoreInput::Network { online: false },
                CoreInput::Network { online: true },
            ])?;
        }
        self.sent(at);
        Ok(())
    }

    /// Device `at` reaches the deployment again where it does: nothing it made is unsent.
    fn sent(&mut self, at: usize) {
        if !self.reached(at) {
            return;
        }
        for made in self
            .blocks
            .iter_mut()
            .flat_map(|block| block.made.iter_mut().chain(block.removed.made_mut()))
            .filter(|made| made.by == at)
        {
            if made.since == Since::Unsent {
                made.since = Since::Sent;
            }
        }
    }

    /// Whether a device removed from a private space opens a block a co-member made in it after
    /// the removal, from its own core's store (**excluded**, docs/spec/sync/keys.yaml, Removed;
    /// docs/spec/sync/peers.yaml, Room).
    fn opened(&mut self) -> Result<(), String> {
        let private: Vec<serde_json::Value> = self
            .world
            .socket
            .rows("spaces")?
            .into_iter()
            .filter(|space| space["kind"] == "private")
            .collect();
        for at in 0..DEVICES {
            let Some((space, blocks)) = self
                .removed
                .get(at)
                .and_then(Option::as_ref)
                .map(|expelled| (expelled.space.clone(), expelled.blocks))
            else {
                continue;
            };
            let named = space.as_str().unwrap_or_default();
            if !private
                .iter()
                .any(|row| row["_id"] == named || row["embedded"]["lineage"] == named)
            {
                continue;
            }
            let after: Vec<(usize, usize, Value)> = self
                .blocks
                .iter()
                .enumerate()
                .skip(blocks)
                .filter(|(_, block)| {
                    self.pages
                        .get(block.page)
                        .is_some_and(|page| page.space == space)
                })
                .filter_map(|(index, block)| {
                    let by = block.made.as_ref()?.by;
                    (by != at).then_some((index, by, block.row.clone()?))
                })
                .collect();
            for (index, by, row) in after {
                let watch = self.watches;
                self.watches += 1;
                let peer = self.world.peer_mut(at)?;
                let provider = peer.provider;
                peer.driven.drive(vec![CoreInput::Watch {
                    watch,
                    provider,
                    request: stood(
                        provider,
                        request(CallKind::Query, "blocks:get", &object(&[("id", row)])),
                    ),
                    hosted: true,
                }])?;
                self.settle()?;
                let answer = self.answer(at, watch).cloned();
                self.world
                    .peer_mut(at)?
                    .driven
                    .drive(vec![CoreInput::Unwatch { watch }])?;
                if let Some(CoreAnswer::Returned { value }) = answer
                    && Value::decode(&value).is_ok_and(|value| value != Value::Null)
                {
                    self.failed.push((
                        "excluded",
                        format!(
                            "device {at}, removed from private space {named}, opens block {index} device {by} made there after its removal"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// What the devices, quiet between themselves with the deployment out of reach, must show:
    /// each block one made unsent, that one and every other lists wherever its view of the block's
    /// page shows the page, and each one removed unsent, none lists there; a co-member is judged
    /// once the maker's own view agrees (**local**, docs/spec/sync/peers.yaml, Room;
    /// principles.Deterministic: offline, the store is the device's whole truth).
    fn local(&mut self) {
        for (block, made) in self.blocks.iter().enumerate() {
            let (by, lists) = match (&made.made, &made.removed) {
                (_, Removal::Removed(removed)) => (removed, false),
                (Some(making), Removal::Kept) if !self.removed(block) => (making, true),
                (_, Removal::Went | Removal::Kept) => continue,
            };
            let page = self.pages.get(made.page);
            if by.since != Since::Unsent
                || page.is_none_or(|page| page.bin != Bin::Out || page.alone.is_some())
            {
                continue;
            }
            let agrees = self.listed(by.by, block).is_some() == lists;
            for at in (0..DEVICES).filter(|at| *at == by.by || agrees) {
                // A device whose keychain refused its slot holds no key, so its core asks no
                // endpoint and no link reaches it (docs/spec/runtime/kernel.yaml, Listened).
                if at != by.by && (self.unslotted(at) || self.unslotted(by.by)) {
                    continue;
                }
                // A room's members are the devices its member accounts' verified logs name, so a
                // device signed in to an account whose log does not name it holds no room and no
                // link brings it a co-member's frame (docs/spec/sync/peers.yaml, Room).
                if at != by.by && (self.lock(at) != Lock::Open || self.lock(by.by) != Lock::Open) {
                    continue;
                }
                let content = |device: usize| {
                    let row = self.listed(device, block)?;
                    Some((row.get("content").cloned(), row.get("table").cloned()))
                };
                if let (Some(theirs), Some(own)) = (content(at), content(by.by))
                    && lists
                    && self.shows(at, made.page)
                    && theirs != own
                {
                    self.failed.push((
                        "local",
                        format!(
                            "device {at} shows the content {theirs:?} of a block device {} made by {} holding {own:?} out of the deployment's reach",
                            by.by, by.call,
                        ),
                    ));
                }
                if self.shows(at, made.page) && self.listed(at, block).is_some() != lists {
                    // A device no link can reach, its host's endpoint closed, is one defect; a
                    // frame lost between two that can link is another.
                    let closed = [at, by.by]
                        .iter()
                        .any(|end| self.world.peer(*end).is_ok_and(|peer| !peer.endpoint));
                    self.failed.push((
                        "local",
                        format!(
                            "device {at} {} a block {} {} by {} amid {} out of the deployment's reach{}",
                            if lists { "does not show" } else { "shows" },
                            if at == by.by {
                                "it".to_owned()
                            } else {
                                format!("device {}", by.by)
                            },
                            if lists { "made" } else { "removed" },
                            by.call,
                            if by.amid.is_empty() {
                                "nothing".to_owned()
                            } else {
                                by.amid.iter().copied().collect::<Vec<_>>().join(", ")
                            },
                            if closed { ", an endpoint closed" } else { "" },
                        ),
                    ));
                }
            }
        }
    }

    /// Starts `name` on device `at` and hands the core nothing more: the call settles now, as a
    /// device run does, or once the turns it waits for are taken. `excused` when the world already
    /// took its target away (a block removed, a page trashed), so the handler's own error is
    /// Convex's answer.
    fn call(
        &mut self,
        at: usize,
        name: &str,
        args: &Value,
        excused: bool,
        then: Then,
    ) -> Result<(), String> {
        let landed = self.world.peer(at)?.driven.landed;
        self.rendered(at, landed, name, args, excused, then)
            .map(drop)
    }

    /// [`Self::call`] from a host that last rendered landing `landed`: a host's call names the
    /// landing it last rendered (docs/spec/fields/base.yaml, Landed). What it returned, when it
    /// settled at once.
    fn rendered(
        &mut self,
        at: usize,
        landed: Option<i64>,
        name: &str,
        args: &Value,
        excused: bool,
        then: Then,
    ) -> Result<Option<Value>, String> {
        self.calls += 1;
        // Made as its device's own account while a tab signed in to another holds the store,
        // a replicated mutation waits for its device's account
        // (docs/spec/runtime/kernel.yaml, Gated, Admitted).
        let waits = (self.ousted(at) && self.own(at) && laid(name))
            .then(|| self.user(at))
            .flatten();
        let stranded = self.stranded(at, name);
        self.world.foreground(at)?;
        let emptied = self.emptied(at)?;
        let peer = self.world.peer_mut(at)?;
        let call = peer.driven.next_call();
        let token = match &peer.tab {
            Some((provider, token)) if *provider == peer.provider => token.clone(),
            _ => peer.token.clone(),
        };
        let provider = peer.provider;
        let tabbed = peer.tab.as_ref().is_some_and(|(of, _)| *of == provider);
        let read = self.read.get(&(at, tabbed)).copied();
        let pending = self.world.unread(at, None);
        let unread = pending && read.is_none();
        let renewed = self.world.renewed(&token);
        let named = self
            .world
            .peers
            .iter()
            .map(|peer| peer.user)
            .find(|user| super::token(user) == renewed);
        let named = read.filter(|_| pending).or(named);
        let bound = self.bound.entry((at, name.to_owned())).or_default();
        if unread {
            bound.unread += 1;
        } else {
            *bound
                .named
                .entry(named.map(|user| format!("session-{user}")))
                .or_default() += 1;
        }
        let peer = self.world.peer_mut(at)?;
        let mut asked = request(CallKind::Mutation, name, args);
        asked.landed = landed;
        let sealed = peer.driven.core.seals(name, &asked.args).then_some(emptied);
        // docs/spec/runtime/kernel.yaml, Gated
        asked.stand = Stand::Provider {
            provider: peer.provider,
        };
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: asked,
        }])?;
        if let Torn::Armed(armed, tear) = self.torn
            && armed == at
        {
            self.torn = Torn::Made(at, call, tear);
        }
        let signing = self.signing[at].map(|signing| signing.0) == Some(peer.driven.identified());
        let signed = match (signing, self.signing[at]) {
            (true, Some((wait, stood))) => Signed::Bound(wait, stood),
            _ => Signed::Admitted,
        };
        let mut excuse = match (excused, signing) {
            (_, true) if self.replication.get(at) != Some(&Replication::Started) => {
                // A taken target's handler error stays Convex's answer once it runs
                // (principles.Convex).
                let mut excuse = if excused { Excuse::Taken } else { Excuse::None };
                excuse.widen(STOPPED, "docs/spec/runtime/kernel.yaml, Admitted");
                excuse
            }
            (true, _) => Excuse::Taken,
            (false, true) => Excuse::Unadmitted,
            (false, false) => Excuse::None,
        };
        if unread && token.is_empty() {
            excuse = Excuse::Ended;
        }
        if let (Some(user), Excuse::None) = (waits, &excuse) {
            excuse = Excuse::Closed(user);
        }
        if stranded && !tabbed {
            excuse.widen(STOPPED, "docs/spec/runtime/kernel.yaml, Admitted");
        }
        let mutation = peer.driven.core.durable_of(call).map(str::to_owned);
        let pending = Unsettled {
            at,
            call,
            name: name.to_owned(),
            excuse,
            then,
            bind: if unread {
                Bind::Unread(provider)
            } else {
                Bind::Made(named)
            },
            tabbed: false,
            signed,
            retired: false,
            unsynced: false,
            mutation,
            sealed,
        };
        if let Some(answer) = peer.driven.settled(call) {
            return self.answered(pending, answer);
        }
        self.pending.push(pending);
        Ok(None)
    }

    /// What a call made with `excuse` must answer ([`Self::expect`]).
    fn excused(
        &self,
        at: usize,
        excuse: Excuse,
        then: &Then,
        saved: &[serde_json::Value],
    ) -> Expect {
        let mut excuse = excuse;
        // A cell edit naming a row's `_id` read before a reset finds no row, so its handler
        // refuses it (docs/spec/sync/reset.md, Ids).
        if let Then::Celled { row: (_, id), .. } = then
            && self.reminted.contains(id)
        {
            excuse.widen(THROWN, "docs/spec/sync/reset.md, Ids");
        }
        match excuse {
            Excuse::Either(allowed) => Expect::Either(allowed),
            Excuse::Taken => self.expect(at, then, true),
            Excuse::Account => Expect::Either(vec![
                (ACCOUNT, "docs/spec/runtime/kernel.yaml, Gated"),
                (UNHELD, "docs/spec/fields/sealed.yaml, Unkeyed"),
            ]),
            Excuse::Ended => Expect::Refuses {
                codes: ACCOUNT_ENDED,
                rule: "docs/spec/runtime/kernel.yaml, Gated",
            },
            Excuse::Closed(co) => {
                let signed = self
                    .world
                    .peer(at)
                    .is_ok_and(|peer| self.world.renewed(&peer.token) == super::token(co))
                    || self.tabs[at].is_some_and(|tab| tab.account == Some(co));
                // Made as `co`, it ran as `co` before the store moved, or ends `signedOut` where no
                // provider names `co`, a second tab's among them; run as `co`, it is unkeyed where
                // the device holds none of its keys (docs/spec/runtime/kernel.yaml, Gated;
                // docs/spec/fields/sealed.yaml, Unkeyed).
                let codes = if signed { ACCOUNT } else { ACCOUNT_ENDED };
                let mut allowed = vec![(codes, "docs/spec/runtime/kernel.yaml, Gated")];
                if signed {
                    allowed.push((UNHELD, "docs/spec/fields/sealed.yaml, Unkeyed"));
                }
                // Cause holds no key: an unslotted device's keyed write is refused when it runs
                // as one made unousted is (docs/spec/runtime/kernel.yaml, Slotted).
                if self.unslotted(at) && then.keyed() {
                    allowed.push((UNSLOTTED, "docs/spec/runtime/kernel.yaml, Slotted"));
                }
                Expect::Either(allowed)
            }
            Excuse::None | Excuse::Unadmitted => self.expect(at, then, self.taken(then, saved)),
            Excuse::Ran(expect) => expect,
        }
    }

    /// A settled call held to what the rules make of it ([`Self::expect`]), made in the world
    /// where it returned: what it returned.
    /// What a call answered but a return or a failure must be: none where its excuse demands
    /// a refusal, and `left` only for a forwarded call its store's move left, which stays in the
    /// outbox for its partition's next session (docs/spec/patterns.yaml, Subject;
    /// docs/spec/runtime/kernel.yaml, Gated). A signout ends only the calls
    /// still waiting as its account, so a call it would end answers `left` where it ran before the
    /// move.
    fn unanswered(
        &mut self,
        (at, name): (usize, &str),
        mutation: Option<&str>,
        answer: &CoreAnswer,
        expect: &Expect,
        then: Then,
    ) -> Result<(), String> {
        let ran = matches!(answer, CoreAnswer::Left)
            && matches!(expect, Expect::Refuses { codes, .. } if *codes == ACCOUNT_ENDED);
        let rule = expect.refuses();
        let refused = if let Some(rule) = rule
            && !ran
        {
            self.failed.push((
                "refused",
                format!("device {at} {name} answered {answer:?} where {rule} refuses it"),
            ));
            true
        } else {
            false
        };
        if matches!(answer, CoreAnswer::Left) {
            if let Then::Reacted { comment: id } | Then::Visited { page: id, .. } = then {
                *self.unrun.entry(id).or_default() += 1;
            } else if !refused {
                self.hand(at)?;
                let kept = match mutation {
                    Some(mutation) => self.kept_left(at, mutation)?,
                    None => None,
                };
                if let Some(filed) = kept {
                    self.left_kept.push((at, name.to_owned(), filed));
                } else {
                    self.failed
                        .push(("left", format!("device {at} {name} answered Left")));
                }
            }
        }
        Ok(())
    }

    /// The id device `at`'s outbox keeps the call made as `mutation` under, where it keeps it in a
    /// partition its store has left (docs/spec/patterns.yaml, Subject).
    fn kept_left(&self, at: usize, mutation: &str) -> Result<Option<String>, String> {
        let filed = self.forwards.get(mutation).map_or(mutation, String::as_str);
        let core = &self.world.peer(at)?.driven.core;
        let queued = core.outbox_call(filed).map_err(|error| error.to_string())?;
        Ok(queued
            .is_some_and(|queued| queued.partition != core.store_partition())
            .then(|| filed.to_owned()))
    }

    /// Marks each attachment of device `at` whose upload still waits as one an emptying that
    /// reads nothing of its store takes (docs/spec/storage/outbox.md, Kept).
    fn unkeep(&mut self, at: usize) -> Result<(), String> {
        let files = self.world.socket.rows("files")?;
        for attached in self.attached.iter_mut().filter(|made| made.by == at) {
            let token = format!("token-{}", attached.key);
            attached.unkept |= !files
                .iter()
                .any(|row| row["token"].as_str() == Some(token.as_str()));
        }
        // A call naming a file the emptying took may name one no upload will map
        // (docs/spec/sync/hosted.yaml, Ids).
        for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
            if let Then::Attached { key, .. } = &pending.then {
                let token = format!("token-{key}");
                if !files
                    .iter()
                    .any(|row| row["token"].as_str() == Some(token.as_str()))
                {
                    pending
                        .excuse
                        .widen(UNMAPPED, "docs/spec/sync/hosted.yaml, Ids");
                }
            }
        }
        Ok(())
    }

    /// The emptyings device `at`'s store has met, counting those its core reopened emptied since
    /// last read, and the throws its core replaced since, each matched to its stayed call
    /// (docs/spec/mutations/online.yaml, Crossed).
    fn emptied(&mut self, at: usize) -> Result<u64, String> {
        let core = &mut self.world.peer_mut(at)?.driven.core;
        let empties = core.empties();
        let replaced = core.replaced();
        self.replayed
            .extend(core.replays().into_iter().map(|mutation| (at, mutation)));
        let met = self.emptied.entry(at).or_default();
        // docs/spec/storage/outbox.md, Crossed: an emptying crosses every call the store still
        // carries, those made since the deployment reset among them.
        let fresh = empties.saturating_sub(met.read);
        met.count += fresh;
        met.read = empties;
        let count = met.count;
        if fresh > 0 {
            for made in self
                .blocks
                .iter_mut()
                .filter_map(|block| block.made.as_mut())
            {
                made.emptied |= made.by == at;
            }
        }
        for (made, durable) in replaced {
            if let Some(made) = made {
                self.replaced.entry(at).or_default().insert(made);
            }
            if let Some(durable) = durable {
                self.claim(at, durable, None, count);
            }
        }
        Ok(count)
    }

    /// A stayed call of device `at` laid under `durable` and a replaced throw of that id, whichever
    /// arrives second: credited as one that may leave refused `EMBEDDED_UNHELD` once an emptying
    /// came after the call was made (docs/spec/mutations/online.yaml, Crossed).
    fn claim(&mut self, at: usize, durable: String, stayed: Option<(String, u64)>, emptied: u64) {
        let key = (at, durable);
        let stayed = match stayed {
            Some(stayed) if self.unclaimed.remove(&key) => stayed,
            Some(stayed) => {
                self.stayed.insert(key, stayed);
                return;
            }
            None => {
                let Some(stayed) = self.stayed.remove(&key) else {
                    self.unclaimed.insert(key);
                    return;
                };
                stayed
            }
        };
        let (name, made) = stayed;
        if emptied > made {
            *self
                .left
                .entry((at, name, Left::Crossed(Some(key.1))))
                .or_default() += 1;
        }
    }

    /// A reaction whose caller heard `EMBEDDED_STORE_ENDED`, which [`Act::Reissue`] makes again.
    fn heard_ended(&mut self, at: usize, then: &Then, ended: bool) {
        if let (Then::Reacted { comment: id }, true) = (then, ended) {
            self.ended.push((at, id.clone()));
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per answer a call's device hears"
    )]
    fn answered(
        &mut self,
        Unsettled {
            at,
            call,
            name,
            excuse,
            then,
            bind,
            tabbed,
            unsynced,
            mutation,
            sealed,
            ..
        }: Unsettled,
        answer: CoreAnswer,
    ) -> Result<Option<Value>, String> {
        let name = name.as_str();
        // An instance a failed sync ended answers the call it held indeterminate and every other
        // it had not answered ended (docs/spec/storage/end.md, Sync), or its reopen carried the
        // call, which settles in that turn as its own rule decides (runtime/kernel.yaml,
        // Reopened): this world does not order the two.
        let mut expect = if !unsynced
            && let Torn::Made(device, made, tear) = self.torn
            && (device, made) == (at, call)
            && let Some(allowed) = tear.allowed()
        {
            self.torn = Torn::Idle;
            Expect::Either(vec![(allowed, "docs/spec/storage/end.md, Sync")])
        } else {
            let saved = self.snapshots()?;
            self.excused(at, excuse, &then, &saved)
        };
        if unsynced {
            expect = expect.ended();
        }
        let emptied = self.emptied(at)?;
        let crossed = sealed.is_some_and(|made| emptied > made)
            && self
                .replaced
                .get_mut(&at)
                .is_some_and(|replaced| replaced.remove(&call));
        if crossed {
            expect = expect.crossed();
        }
        if bind
            .account()
            .is_some_and(|account| self.viewers.contains(account))
            && self.written(&then).as_ref() == Some(&self.space)
        {
            expect = expect.forbidden();
        }
        // A refused insert maps no id, so a call naming the page or block it would have made fails
        // (docs/spec/runtime/kernel.yaml, Mapped).
        let named = match &then {
            Then::Title { page, .. } | Then::Trash { page } => {
                self.pages.get(*page).and_then(|made| made.id.as_str())
            }
            Then::Visited { page, .. } => Some(page.as_str()),
            Then::Edited { block, .. } => self
                .blocks
                .get(*block)
                .and_then(|made| made.row.as_ref()?.as_str()),
            _ => None,
        };
        if let Some(made) = named
            && self.world.socket.rejected()?.iter().any(|record| {
                record["inserts"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row.as_str() == Some(made)))
            })
        {
            expect = expect.unmapped();
        }
        // A keystroke's merged text is its argument where nobody else wrote the block, which the
        // deployment refuses of a call an emptying crossed.
        if matches!(then, Then::Edited { .. })
            || matches!(then, Then::Typed { .. } | Then::Title { .. })
                && sealed.is_some_and(|made| emptied > made)
        {
            expect = expect.rewound();
        }
        let (failure, threw) = match answer {
            CoreAnswer::Returned { value } => {
                let rule = expect.refuses();
                if let Some(rule) = rule {
                    self.failed.push((
                        "refused",
                        format!("device {at} {name} returned where {rule} refuses it"),
                    ));
                    return Ok(None);
                }
                let Ok(value) = Value::decode(&value) else {
                    return Ok(None);
                };
                // The device's run returns before the deployment decides the call, so it is
                // judged once quiet (docs/spec/mutations/revisions.yaml, Refused).
                if let Then::Asked { rev, asked } = then {
                    let seat = u64::from(self.world.peer(at)?.session);
                    self.removals.push(Unrefused {
                        at,
                        seat,
                        rev,
                        emptied,
                        rewound: false,
                        asked,
                    });
                    return Ok(Some(value));
                }
                self.made(at, then, value.clone())?;
                return Ok(Some(value));
            }
            CoreAnswer::Threw { failure } => (failure, true),
            CoreAnswer::Failed { failure } => (failure, false),
            answer => {
                self.unanswered((at, name), mutation.as_deref(), &answer, &expect, then)?;
                return Ok(None);
            }
        };
        let thrown = failure
            .data
            .as_ref()
            .and_then(|data| data.get("code")?.as_str());
        let code = failure.code.as_deref().or(thrown);
        // A refused reaction or visit counts nothing at the deployment, but one an ending store
        // answered indeterminate stays laid and may run yet; `EMBEDDED_STORE_ENDED` answers only a
        // call nothing kept (docs/spec/mutations/online.yaml, Offline; docs/spec/errors/codes.yaml,
        // Store). One a stop finds laid waits unanswered (docs/spec/runtime/kernel.yaml,
        // Admitted), so an offline answer is a refusal and its later run a twice.
        let ended = code == Some("EMBEDDED_STORE_ENDED");
        let laid = !ended
            && ENDED
                .iter()
                .any(|e| matches!(*e, Refused::Code(e) if code == Some(e)))
            && self.own(at);
        // docs/spec/mutations/online.yaml, Crossed
        if laid && let Some(made) = sealed {
            let mutation = mutation.clone().or_else(|| {
                self.world
                    .peer(at)
                    .ok()
                    .and_then(|peer| peer.driven.core.durable_of(call).map(str::to_owned))
            });
            if let Some(durable) = mutation {
                self.claim(at, durable, Some((name.to_owned(), made)), emptied);
            }
        }
        self.heard_ended(at, &then, ended);
        // docs/spec/errors/codes.yaml, Store: a remove heard indeterminate may have committed.
        if let Then::Remove { block } = then
            && !ended
            && ENDED
                .iter()
                .any(|e| matches!(*e, Refused::Code(e) if code == Some(e)))
            && let Some(made) = self.blocks.get_mut(block)
            && matches!(made.removed, Removal::Kept)
        {
            made.removed = Removal::Went;
        }
        if let Then::Reacted { comment: ref id } | Then::Visited { page: ref id, .. } = then
            && laid
        {
            *self.unrun.entry(id.clone()).or_default() += 1;
        } else if let Then::Page { ref space, .. } = then
            && laid
            && unsynced
        {
            let orphan = (*space == self.space).then(|| {
                self.orphaned
                    .push((at, true, mutation.clone(), matches!(bind, Bind::Unread(_))));
                self.orphaned.len() - 1
            });
            self.leave(at, name, (bind, tabbed), mutation, orphan);
        } else if laid && (unsynced || matches!(then, Then::Edited { .. })) {
            // Its caller heard it indeterminate and it stays laid, so its device may refuse it
            // with no caller left to hear (docs/spec/mutations/revisions.yaml, Called); a whole
            // value so carried is refused (docs/spec/fields/base.yaml, Restart).
            self.leave(at, name, (bind, tabbed), mutation, None);
        } else if let Then::Reacted { comment: ref id } = then
            && let Some((_, made)) = self.reacted.get_mut(id)
        {
            *made = made.saturating_sub(1);
        } else if let Then::Visited {
            page: ref id,
            counted,
        } = then
            && let Some(made) = self.visited.get_mut(id)
        {
            if counted {
                *made = made.saturating_sub(1);
            }
            *self
                .heard
                .entry((at, id.clone(), code.unwrap_or_default().to_owned()))
                .or_default() += 1;
        }
        let allowed = match expect {
            Expect::Returns => Vec::new(),
            Expect::Refuses { codes, rule } => vec![(codes, rule)],
            Expect::Either(allowed) | Expect::RefusesAny(allowed) => allowed,
        };
        if !allowed
            .iter()
            .flat_map(|(codes, _)| codes.iter())
            .any(|admitted| match *admitted {
                Refused::Code(admitted) => code == Some(admitted),
                Refused::Thrown => threw && failure.code.is_none(),
                Refused::Data(admitted) => {
                    threw
                        && failure.code.is_none()
                        && failure
                            .data
                            .as_ref()
                            .and_then(|data| data.get("code"))
                            .and_then(Value::as_str)
                            == Some(admitted)
                }
            })
        {
            let rules: Vec<&str> = allowed.iter().map(|(_, rule)| *rule).collect();
            let admits = if rules.is_empty() {
                String::new()
            } else {
                format!("\nnot what {} admits", rules.join("; "))
            };
            self.failed.push((
                "written",
                format!(
                    "device {at} {name}: {} {}{admits}",
                    failure.code.unwrap_or_default(),
                    failure.message
                ),
            ));
        }
        Ok(None)
    }

    /// Whether the world took a settling call's target away after the call was made: a call that
    /// waited sees a removal made after it, which its handler's error answers as Convex's does, as
    /// one made after a revert that drops its block does ([`Self::reverted`]).
    fn taken(&self, then: &Then, saved: &[serde_json::Value]) -> bool {
        match *then {
            Then::Typed { block, .. }
            | Then::Edited { block, .. }
            | Then::Marked { block, .. }
            | Then::Remove { block }
            | Then::Dragged { block }
            | Then::Block {
                from: Some((block, _)),
                ..
            } => {
                self.away(block)
                    || (self.blocks.get(block))
                        .is_some_and(|made| self.reverted((block, made), saved))
            }
            Then::Block { page, .. }
            | Then::Pried { page, .. }
            | Then::Title { page, .. }
            | Then::Trash { page }
            | Then::Attached { page, .. } => self.trashed(page),
            _ => false,
        }
    }

    /// The blocks the deployment's savepoints keep, none read while no page was reverted.
    fn snapshots(&mut self) -> Result<Vec<serde_json::Value>, String> {
        if self.reverts.is_empty() {
            return Ok(Vec::new());
        }
        self.world.socket.rows("savedBlocks")
    }

    /// Whether a revert of block `made`'s page, not known to have landed before the block was made,
    /// names a savepoint that did not keep it, of the deployment's `saved` blocks: it deletes the
    /// block, whenever the block's making landed before it (docs/spec/mutations/revisions.yaml, Restore).
    fn reverted(&self, made: (usize, &Block), saved: &[serde_json::Value]) -> bool {
        self.reverts
            .iter()
            .any(|revert| revert.deletes(made, saved))
    }

    /// Whether a revert its device's outbox holds unanswered deletes block `made`: until the
    /// deployment decides it, a release may show the block gone while the deployment holds it.
    fn reverting(&self, made: usize, saved: &[serde_json::Value]) -> Result<bool, String> {
        let Some(block) = self.blocks.get(made) else {
            return Ok(false);
        };
        for revert in &self.reverts {
            if !revert.deletes((made, block), saved) {
                continue;
            }
            let (by, rev) = (revert.by, revert.rev.as_str());
            let mut held = false;
            self.world
                .peer(by)?
                .driven
                .core
                .outbox_calls(&mut |call| {
                    held |= !call.answered
                        && call.path == "rev:restore"
                        && call.args.get("revId").and_then(Value::as_str) == Some(rev);
                })
                .map_err(|error| format!("device {by}'s outbox does not read: {error}"))?;
            if held {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether device `at` made space `id` and it is stranded ([`Self::stranded`]).
    fn lost(&self, at: usize, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.stranded.contains(id) && self.spaces.get(id) == Some(&at))
    }

    /// Strands the spaces device `at` made that the deployment holds, as its store is about to
    /// empty.
    fn strand(&mut self, at: usize) -> Result<(), String> {
        for row in self.world.socket.rows("spaces")? {
            for id in [&row["_id"], &row["embedded"]["lineage"]] {
                if let Some(id) = id.as_str()
                    && self.spaces.get(id) == Some(&at)
                {
                    self.stranded.insert(id.to_owned());
                }
            }
        }
        Ok(())
    }

    /// What the rules make of device `at`'s call settling now, its target taken away since it was
    /// made when `taken`.
    #[expect(clippy::too_many_lines, reason = "one arm per answer a call admits")]
    fn expect(&self, at: usize, then: &Then, taken: bool) -> Expect {
        let written = self.written(then);
        match *then {
            Then::Foreign => Expect::Refuses {
                codes: UNHELD,
                rule: "docs/spec/fields/sealed.yaml, Looked",
            },
            // The deployment's authorization refuses a removed member's write; a device that has
            // not heard of its removal runs it first, and keeps the refusal as its revision.
            Then::Intruded => Expect::Either(vec![(
                &[Refused::Thrown, Refused::Code("EMBEDDED_UNHELD")],
                "docs/spec/sync/keys.yaml, Sender",
            )]),
            // A store whose host stopped replication before it accepted its provider's identity
            // has no deployment to accept it, and refuses every call as offline work.
            _ if matches!(self.admissions[at], Admission::Unadmitted(..))
                && self.replication[at] != Replication::Started =>
            {
                Expect::Refuses {
                    codes: STOPPED,
                    rule: "docs/spec/runtime/kernel.yaml, Admitted",
                }
            }
            // A stop pauses the deployment, which alone decides a reaction or visit: a stopped
            // device answers none of its own until the next start.
            Then::Reacted { .. } | Then::Visited { .. }
                if self.replication[at] == Replication::Stopped =>
            {
                Expect::Refuses {
                    codes: &[],
                    rule: "docs/spec/mutations/online.yaml, Offline",
                }
            }
            // A stopped device is out of the deployment's reach: a sealed write it cannot key yet
            // refuses rather than waiting, its plaintext never handed to the deployment.
            _ if self.replication[at] == Replication::Stopped && then.signs() => {
                Expect::Either(vec![(UNHELD, "docs/spec/fields/sealed.yaml, Unkeyed")])
            }
            // A sealed write naming a space whose row no view of the device loaded waits on the
            // lookup of its hosted id, refused once the device is unreachable.
            _ if then.signs()
                && !self.reached(at)
                && written
                    .as_ref()
                    .is_some_and(|space| !self.seated.contains(&(at, space.clone()))) =>
            {
                Expect::Either(vec![(
                    UNHELD,
                    "docs/spec/fields/sealed.yaml, Looked, Unkeyed",
                )])
            }
            Then::Space | Then::Left if !self.own(at) => Expect::Refuses {
                codes: UNHELD,
                rule: "docs/spec/sync/keys.yaml, Forwarded",
            },
            // The handler runs before its sealed arguments seal at the commit, so the
            // application's own refusal of a caller it does not admit comes first.
            _ if written.is_some() && then.signs() && !self.own(at) => Expect::Refuses {
                codes: SIGNED_OUT,
                rule: "docs/spec/fields/sealed.yaml, Call; docs/spec/sync/keys.yaml, Unlocked",
            },
            // A store emptied since it made the space lost its first Key, and unread also the id
            // it made the row under (docs/spec/sync/keys.yaml, Borne; storage/ids.md, Reset).
            Then::Invited { ref space } if !self.own(at) || self.lost(at, space.as_str()) => {
                Expect::Either(vec![(UNINVITED, "docs/spec/sync/keys.yaml, Invited")])
            }
            // A call made after an in-place sign-in runs as the account it admits, whose access
            // is the application's to decide.
            _ if !self.own(at) => Expect::Either(vec![(
                THROWN,
                "docs/spec/runtime/kernel.yaml, Admitted; principles.Reach",
            )]),
            // A device whose host refused its slot holds no key to sign a field with until it
            // opens again; the refusal names the keys or the slot's own failure.
            _ if self.unslotted(at) && then.keyed() => Expect::slotted(taken),
            // A keyed space the deployment's code inserted is rooted by the device's own seat,
            // whose order it has not read before the deployment went out of reach: a sealed write
            // into it waits on that log, refused once the device is unreachable. A keyless one is
            // held from its signing, across a relaunch too (docs/spec/sync/keys.yaml, Ordered).
            _ if then.signs()
                && !self.reached(at)
                && written.as_ref().is_some_and(|space| {
                    !self.keyless(space) && self.unordered.contains(&(at, space.clone()))
                }) =>
            {
                Expect::Either(vec![(UNHELD, "docs/spec/fields/sealed.yaml, Unkeyed")])
            }
            // An approval unlocks its device once the deployment takes it, which may be before the
            // approving device's call returns.
            Then::Seated
                if self.lock(at) == Lock::New
                    && !self.pending.iter().any(
                        |pending| matches!(pending.then, Then::Approved { at: of } if of == at),
                    ) =>
            {
                Expect::Refuses {
                    codes: UNHELD,
                    rule: "docs/spec/sync/keys.yaml, Loaded",
                }
            }
            // A rewound device's core holds its account key until it reads the log that dropped it.
            Then::Seated if self.lock(at) != Lock::Open => {
                Expect::Either(vec![(UNHELD, "docs/spec/sync/keys.yaml, Loaded")])
            }
            // A rewound device whose keychain dropped no key since is the device its log names,
            // and unlocks once it reads that log, which may be before the world is quiet.
            _ if written.is_some()
                && then.signs()
                && matches!(self.lock(at), Lock::Rewound { rolled }
                    if self.world.peer(at).is_ok_and(|peer| peer.rolled == rolled)) =>
            {
                Expect::Either(vec![(UNHELD, "docs/spec/sync/keys.yaml, Unlocked")])
            }
            // A locked device trusts no account until its own secret's proof arrives, so it
            // writes into no audience, a keyless one included, whose root it cannot tell from
            // one the deployment forged (docs/spec/fields/sealed.yaml, Rooted).
            _ if self.lock(at) != Lock::Open && written.is_some() && then.signs() => {
                Expect::Refuses {
                    codes: UNHELD,
                    rule: if written.is_some_and(|space| self.keyless(&space)) {
                        "docs/spec/sync/keys.yaml, Trusted"
                    } else {
                        "docs/spec/fields/sealed.yaml, Unkeyed"
                    },
                }
            }
            Then::Invited { .. } | Then::Unlocked | Then::Approved { .. } if !self.reached(at) => {
                Expect::Refuses {
                    codes: UNHELD,
                    rule: "docs/spec/sync/keys.yaml, Invited",
                }
            }
            // A reset left the device no row of the space, so its run threw and the deployment's
            // would insert a membership no device's record names.
            Then::Seated if self.rotated => {
                Expect::Either(vec![(UNHELD_HEAD, "docs/spec/sync/keys.yaml, Forwarded")])
            }
            _ if self.stopping(at) => {
                Expect::Either(vec![(STOPPED, "docs/spec/runtime/kernel.yaml, Loaded")])
            }
            // Saving a sample page with no key runs at the deployment, which copies the plain
            // text it seeded into the keyed space, and refuses that unless a member sealed it.
            Then::Saved { page }
                if self.unslotted(at) && self.pages.get(page).is_some_and(|made| made.sample) =>
            {
                Expect::Either(vec![(PLAIN, "docs/spec/fields/sealed.yaml, Redacted")])
            }
            // A write into a space the device left is refused as a non-member's, by the
            // application's throw, or `EMBEDDED_UNHELD` where its forward finds the device holds
            // no keyring of it (docs/spec/mutations/online.yaml, Barrier).
            _ if written
                .as_ref()
                .is_some_and(|space| self.has_quit(at, space)) =>
            {
                Expect::Either(vec![(THROWN, "docs/spec/mutations/online.yaml, Barrier")])
            }
            _ if taken => Expect::Either(vec![(THROWN, "principles.Convex")]),
            _ => Expect::Returns,
        }
    }

    /// Device `at` visits `page`, counted by its [`Page::id`] whatever id the device names it by.
    fn visit(&mut self, act: &Act, at: usize, page: usize) -> Result<(), String> {
        let (Some(named @ Value::String(_)), Some(Value::String(id))) = (
            self.named(at, page),
            self.pages.get(page).map(|made| made.id.clone()),
        ) else {
            self.untaken(act, "its device names no such page");
            return Ok(());
        };
        *self.visited.entry(id.clone()).or_default() += 1;
        // A visit landing after a purge is the handler's own NOT_FOUND, as Convex's.
        self.call(
            at,
            "pages:visit",
            &object(&[("page", named)]),
            true,
            Then::Visited {
                page: id,
                counted: true,
            },
        )
    }

    /// `act`, offered, not taken, as its arm found nothing to run on (**taken**): the world offered
    /// what it could not do, so the history the replay reports is not the one it ran.
    /// The calls device `at` made unread whose token no delivery named anyone, of its tab's
    /// source where `tab` and of its own where `own`: no admission can bind them once that source
    /// goes (docs/spec/runtime/kernel.yaml, Gated).
    fn unbindable(&self, at: usize, (tab, own): (bool, bool)) -> BTreeSet<u32> {
        self.pending
            .iter()
            // docs/spec/runtime/kernel.yaml, Gated
            .filter(|pending| {
                pending.at == at
                    && matches!(pending.bind, Bind::Unread(_))
                    && if pending.tabbed { tab } else { own }
            })
            .map(|pending| pending.call)
            .collect()
    }

    /// A source of device `at`'s, its tab's where `tab` and its own where `own`, installed again,
    /// cleared or gone: the tokens its host delivered before bind their calls, and each call
    /// still unread on it can no longer be bound (docs/spec/runtime/kernel.yaml, Gated). The
    /// calls it unbinds.
    fn resourced(&mut self, at: usize, (tab, own): (bool, bool)) -> BTreeSet<u32> {
        self.delivered();
        self.read
            .retain(|&(device, tabbed), _| device != at || if tabbed { !tab } else { !own });
        let unbound = self.unbindable(at, (tab, own));
        let gone: Vec<_> = self
            .bindable
            .range((at, 0, false)..=(at, u32::MAX, true))
            .map(|(key, _)| *key)
            .filter(|(_, _, tabbed)| if *tabbed { tab } else { own })
            .collect();
        for key in gone {
            for Bindable { name, .. } in self.bindable.remove(&key).unwrap_or_default() {
                let bound = self.bound.entry((at, name)).or_default();
                bound.unread = bound.unread.saturating_sub(1);
            }
        }
        for pending in self
            .pending
            .iter_mut()
            .filter(|pending| pending.at == at && unbound.contains(&pending.call))
        {
            pending.bind = Bind::Made(None);
            let bound = self.bound.entry((at, pending.name.clone())).or_default();
            bound.unread = bound.unread.saturating_sub(1);
        }
        unbound
    }

    /// Ends device `at`'s unread calls of the sources `resourced` names `signedOut`, each kept
    /// as a `rejected` revision (docs/spec/runtime/kernel.yaml, Gated; **called**). The calls it
    /// ends.
    fn end_unread(&mut self, at: usize, sources: (bool, bool)) -> BTreeSet<u32> {
        let ended = self.resourced(at, sources);
        for pending in self
            .pending
            .iter_mut()
            .filter(|pending| pending.at == at && ended.contains(&pending.call))
        {
            pending.excuse = Excuse::Ended;
            *self
                .left
                .entry((
                    at,
                    pending.name.clone(),
                    Left::Unread(pending.mutation.clone()),
                ))
                .or_default() += 1;
            if let Then::Visited { page, counted } = &mut pending.then
                && let Some(made) = self.visited.get_mut(page)
            {
                *counted = false;
                *made = made.saturating_sub(1);
            }
        }
        ended
    }

    /// Binds each call a device made unread, pending or orphaned, to the account a token its host
    /// delivered for that call's provider named, as the deployment's admission of that token does; a token naming no
    /// one leaves them waiting (docs/spec/runtime/kernel.yaml, Gated; **identity**).
    fn delivered(&mut self) {
        for at in 0..self.world.peers.len() {
            let Some(peer) = self.world.peers.get_mut(at) else {
                continue;
            };
            for (provider, token) in std::mem::take(&mut peer.answered) {
                let renewed = self.world.renewed(&token);
                let tabbed =
                    self.world.peers.get(at).is_some_and(|peer| {
                        peer.tab.as_ref().is_some_and(|(of, _)| *of == provider)
                    });
                let Some(named) = self
                    .world
                    .peers
                    .iter()
                    .map(|peer| peer.user)
                    .find(|user| super::token(user) == renewed)
                else {
                    self.read.remove(&(at, tabbed));
                    continue;
                };
                self.read.insert((at, tabbed), named);
                for pending in self
                    .pending
                    .iter_mut()
                    .filter(|pending| pending.at == at && pending.bind == Bind::Unread(provider))
                {
                    pending.bind = Bind::Delivered(named);
                    let bound = self.bound.entry((at, pending.name.clone())).or_default();
                    bound.unread = bound.unread.saturating_sub(1);
                    *bound
                        .named
                        .entry(Some(format!("session-{named}")))
                        .or_default() += 1;
                }
                let bound: Vec<Bindable> = [false, true]
                    .into_iter()
                    .filter_map(|tabbed| self.bindable.remove(&(at, provider, tabbed)))
                    .flatten()
                    .collect();
                for Bindable {
                    name,
                    mutation,
                    orphan,
                } in bound
                {
                    let unread = (at, name.clone(), Left::Unread(mutation));
                    if let Some(count) = self.left.get_mut(&unread) {
                        *count = count.saturating_sub(1);
                        if *count == 0 {
                            self.left.remove(&unread);
                        }
                    }
                    *self.left.entry((at, name.clone(), Left::Went)).or_default() += 1;
                    if let Some(orphan) = orphan.and_then(|at| self.orphaned.get_mut(at)) {
                        orphan.3 = false;
                    }
                    let tally = self.bound.entry((at, name)).or_default();
                    tally.unread = tally.unread.saturating_sub(1);
                    *tally
                        .named
                        .entry(Some(format!("session-{named}")))
                        .or_default() += 1;
                }
            }
        }
    }

    /// Counts device `at`'s call of `name`, bound `bind` of its tab's source where `tabbed`, laid
    /// under `mutation`, as one that left; laid naming no account, a token its provider's host
    /// delivers binds it until its source goes (docs/spec/runtime/kernel.yaml, Gated).
    fn leave(
        &mut self,
        at: usize,
        name: &str,
        (bind, tabbed): (Bind, bool),
        mutation: Option<String>,
        orphan: Option<usize>,
    ) {
        let how = match bind {
            Bind::Unread(provider) => {
                self.bindable
                    .entry((at, provider, tabbed))
                    .or_default()
                    .push(Bindable {
                        name: name.to_owned(),
                        mutation: mutation.clone(),
                        orphan,
                    });
                Left::Unread(mutation)
            }
            _ => Left::Went,
        };
        *self.left.entry((at, name.to_owned(), how)).or_default() += 1;
    }

    fn untaken(&mut self, act: &Act, why: &str) {
        self.failed
            .push(("taken", format!("{act:?} was offered and not taken: {why}")));
    }

    /// The space a page or block write lands in.
    fn written(&self, then: &Then) -> Option<Value> {
        let page = match *then {
            Then::Page { ref space, .. } => return Some(space.clone()),
            Then::Title { page, .. }
            | Then::Trash { page }
            | Then::Restore { page }
            | Then::Purge { page }
            | Then::Block { page, .. }
            | Then::Forged { page, .. }
            | Then::Pried { page, .. }
            | Then::Attached { page, .. }
            | Then::Saved { page }
            | Then::Reverted { page } => page,
            Then::Typed { block, .. }
            | Then::Edited { block, .. }
            | Then::Marked { block, .. }
            | Then::Remove { block }
            | Then::Dragged { block }
            | Then::Celled { block, .. } => self.blocks.get(block)?.page,
            Then::Asked {
                asked: Asked::Removed { ref row, .. },
                ..
            } => (0..self.pages.len()).find(|page| {
                (0..DEVICES)
                    .any(|at| self.named(at, *page).as_ref().and_then(Value::as_str) == Some(row))
            })?,
            _ => return None,
        };
        Some(self.place(page))
    }

    /// Whether `space` is a keyless audience: the room, the samples' space, or a device's own
    /// space shared plain (docs/spec/fields/sealed.yaml, Audience).
    fn keyless(&self, space: &Value) -> bool {
        *space == self.space
            || *space == self.plain
            || self
                .shared
                .iter()
                .flatten()
                .any(|(shared, sealed)| shared == space && !sealed)
    }

    /// The calls that settled since the last step.
    fn collect(&mut self) -> Result<(), String> {
        self.delivered();
        self.admitted();
        // A marker write its host refused ended the instance as a failed sync does, answering the
        // calls it held ended (docs/spec/storage/end.md, Sync).
        for at in 0..DEVICES {
            let Some(peer) = self.world.peers.get_mut(at) else {
                continue;
            };
            if std::mem::take(&mut peer.failed).is_empty() {
                continue;
            }
            for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                pending.unsynced = true;
            }
            self.met(at, "unsynced");
        }
        for (at, peer) in self.world.peers.iter().enumerate().take(DEVICES) {
            if peer.socket.is_some() {
                self.attempts[at] = Attempt::Answered;
            }
        }
        for page in 0..self.pages.len() {
            for at in 0..DEVICES {
                if self.shows(at, page) {
                    self.pages[page].seen[at] = true;
                    for row in [&self.pages[page].id, &self.pages[page].space] {
                        if let Some(row) = row.as_str() {
                            self.taken.remove(&(at, row.to_owned()));
                        }
                    }
                }
            }
        }
        self.seat()?;
        self.join()?;
        self.load()?;
        self.screens()?;
        for pending in std::mem::take(&mut self.pending) {
            let settled = self
                .world
                .peers
                .get_mut(pending.at)
                .and_then(|peer| peer.driven.settled(pending.call));
            match settled {
                Some(answer) => {
                    self.answered(pending, answer)?;
                }
                None => self.pending.push(pending),
            }
        }
        Ok(())
    }

    /// The comments the deployment holds now ([`Self::comments`]).
    fn screens(&mut self) -> Result<(), String> {
        let space = self.space.clone();
        let rows = self.world.socket.rows("comments")?;
        self.comments = [false, true].map(|room| {
            rows.iter()
                .find(|row| (row["space"].as_str() == space.as_str()) == room)
                .and_then(|row| Some((row["_id"].as_str()?.to_owned(), row["reactions"].as_i64()?)))
        });
        Ok(())
    }

    /// Device `at`'s app's standing watches opened: its keys' state ([`Self::keyed`]) and its
    /// Not saved list ([`Self::unsaved`]).
    fn keyed(&mut self, at: usize) -> Result<(), String> {
        let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
        let keyed = self.stand(at, "_embedded/keys:state", &object(&[]))?;
        let unsaved = self.stand(at, "rev:unsaved", &object(&[("paginationOpts", opts)]))?;
        if let (Some(held), Some(listed)) = (self.keyed.get_mut(at), self.unsaved.get_mut(at)) {
            (*held, *listed) = (keyed, unsaved);
        }
        Ok(())
    }

    /// Device `at`'s second tab's view of `page` opened as its `provider`, as a second tab of the
    /// demo renders the page it opened: the first of its [`TAB_WATCHES`] watches.
    fn tabbed(&mut self, at: usize, page: usize, provider: u32) -> Result<u32, String> {
        let Some(id) = self.pages.get(page).map(|page| page.id.clone()) else {
            return Ok(self.watches);
        };
        let space = self.place(page);
        let first = self.watches;
        self.watches += TAB_WATCHES;
        let requests = [
            request(CallKind::Query, "pages:get", &object(&[("id", id.clone())])),
            blocked(&id, &Value::Null, (&Value::Null, &Value::Null), None),
            request(CallKind::Query, "spaces:get", &object(&[("id", space)])),
        ];
        let peer = self.world.peer_mut(at)?;
        peer.driven.drive(
            (first..)
                .zip(requests)
                .map(|(watch, asked)| CoreInput::Watch {
                    watch,
                    provider,
                    request: stood(provider, asked),
                    hosted: true,
                })
                .collect(),
        )?;
        Ok(first)
    }

    /// A watch of `name` on device `at` opened: its subscriber.
    fn stand(&mut self, at: usize, name: &str, args: &Value) -> Result<u32, String> {
        let watch = self.watches;
        self.watches += 1;
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: stood(provider, request(CallKind::Query, name, args)),
            hosted: true,
        }])?;
        Ok(watch)
    }

    /// The `field` device `at`'s locked screen shows, a request or a recovery code, once its keys'
    /// state answered one.
    fn screen(&self, at: usize, field: &str) -> Option<Value> {
        let Some(CoreAnswer::Returned { value }) = self.answer(at, *self.keyed.get(at)?) else {
            return None;
        };
        Value::decode(value)
            .ok()?
            .get(field)
            .filter(|value| matches!(value, Value::String(_)))
            .cloned()
    }

    /// `page`'s comments opened from device `at`'s view of it: their first page.
    fn thread(&mut self, at: usize, page: usize) -> Result<(), String> {
        let Some(id) = self.named(at, page) else {
            return Ok(());
        };
        let watch = self.watches;
        self.watches += 1;
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: stood(
                provider,
                request(
                    CallKind::Query,
                    "comments:list",
                    &object(&[
                        ("page", id),
                        (
                            "paginationOpts",
                            object(&[
                                ("numItems", Value::Float64(COMMENTS)),
                                ("cursor", Value::Null),
                            ]),
                        ),
                    ]),
                ),
            ),
            hosted: true,
        }])?;
        if let Some(view) = self.pages[page].views[at].as_mut() {
            view.thread = Some(Thread {
                watch,
                typed: BTreeMap::new(),
            });
        }
        Ok(())
    }

    /// The comments watch `watch` of device `at` lists, each its id, author and body, empty where
    /// it holds none.
    fn comments(&self, at: usize, watch: u32) -> Vec<(String, String, String)> {
        let Some(CoreAnswer::Returned { value }) = self.answer(at, watch) else {
            return Vec::new();
        };
        let Ok(listed) = Value::decode(value) else {
            return Vec::new();
        };
        let Some(Value::Array(rows)) = listed.get("page") else {
            return Vec::new();
        };
        rows.iter()
            .filter_map(|row| {
                let text = |field: &str| match row.get(field) {
                    Some(Value::String(text)) => Some(text.clone()),
                    _ => None,
                };
                Some((
                    text("_id")?,
                    text("author")?,
                    text("body").unwrap_or_default(),
                ))
            })
            .collect()
    }

    /// The first comment of device `at`'s account its comments watch `watch` lists, which its
    /// box lets it type into, by id with its body: none where it stands in another account.
    fn remarkable(&self, at: usize, watch: u32) -> Option<(String, String)> {
        let user = self.user(at)?;
        if !self.own(at) {
            return None;
        }
        self.comments(at, watch)
            .into_iter()
            .find(|(_, author, _)| author == user)
            .map(|(id, _, body)| (id, body))
    }

    /// What device `at`'s call made, once it returned `value`.
    #[expect(clippy::too_many_lines, reason = "one arm per kind of call's success")]
    fn made(&mut self, at: usize, then: Then, value: Value) -> Result<(), String> {
        match then {
            Then::Page { view, space, alone } => {
                let mut seen = [false; DEVICES];
                if let Some(made) = seen.get_mut(at) {
                    *made = true;
                }
                self.pages.push(Page {
                    id: value,
                    by: at,
                    space,
                    alone,
                    views: Default::default(),
                    title: Default::default(),
                    seen,
                    bin: Bin::Out,
                    pasted: false,
                    titled: Some(0),
                    sample: false,
                });
                if view {
                    self.view(at, self.pages.len() - 1, false)?;
                }
            }
            Then::Space => {
                if let Some(id) = value.as_str() {
                    self.spaces.insert(id.to_owned(), at);
                    self.private.insert(id.to_owned());
                }
                if self.pages.len() < PAGES {
                    self.call(
                        at,
                        "pages:create",
                        &object(&[
                            ("space", value.clone()),
                            ("parent", Value::Null),
                            ("after", Value::Null),
                            ("title", Value::String(String::new())),
                        ]),
                        false,
                        Then::Page {
                            view: true,
                            space: value,
                            alone: Some(at),
                        },
                    )?;
                }
            }
            Then::Title { page, typed } => {
                let trashed = self.trashed(page);
                if let Some(made) = self.pages.get_mut(page) {
                    made.titled = made.titled.filter(|_| !trashed).map(|titled| titled + 1);
                    if let Some(title) = made.title.get_mut(at) {
                        *title = typed;
                    }
                }
            }
            Then::Trash { page } => {
                *self.trashed.entry(page).or_default() += 1;
                if let Some(made) = self.pages.get_mut(page)
                    && made.bin == Bin::Out
                {
                    made.bin = Bin::In;
                }
            }
            // docs/spec/mutations/revisions.yaml, Patch: a savepoint taken out of the trash
            // clears `trashedAt`.
            Then::Restore { page } | Then::Reverted { page } => {
                if let Some(made) = self.pages.get_mut(page)
                    && made.bin != Bin::Gone
                {
                    made.bin = Bin::Either;
                }
            }
            Then::Purge { page } => {
                if let Some(made) = self.pages.get_mut(page)
                    && made.bin != Bin::Gone
                {
                    made.bin = Bin::Either;
                }
                self.archived.push((at, page));
            }
            Then::Block {
                page,
                key,
                text: shown,
                from,
                pasted,
            } => {
                let mut text: [String; DEVICES] = Default::default();
                if let Some(text) = text.get_mut(at) {
                    *text = shown;
                }
                let from = from.map(|(block, head)| {
                    if let Some(text) = self.blocks.get_mut(block).and_then(|b| b.text.get_mut(at))
                    {
                        *text = head;
                    }
                    block
                });
                // A split's new block stands beside the one it splits.
                let under = from.and_then(|from| self.blocks.get(from)?.under);
                self.blocks.push(Block {
                    under,
                    page,
                    key,
                    text,
                    removed: Removal::Kept,
                    made: Some(Made {
                        by: at,
                        emptied: false,
                        replayed: false,
                        call: if from.is_some() {
                            "blocks:split"
                        } else {
                            "blocks:insert"
                        },
                        amid: self.episodes.get(at).cloned().unwrap_or_default(),
                        since: if self.reached(at) {
                            Since::Sent
                        } else {
                            Since::Unsent
                        },
                    }),
                    from,
                    pasted,
                    row: Some(value),
                });
            }
            Then::Marked { block, base, paint } => {
                let formatted = match self.formatted.remove(&block) {
                    None => Formatted::Painted {
                        by: at,
                        base,
                        paint,
                    },
                    Some(Formatted::Painted {
                        by,
                        base: before,
                        paint: first,
                    }) if by != at
                        && before == base
                        && first != Paint::Cleared
                        && paint != Paint::Cleared =>
                    {
                        Formatted::Merged {
                            base,
                            paints: [first, paint],
                        }
                    }
                    Some(_) => Formatted::Contested,
                };
                self.formatted.insert(block, formatted);
            }
            Then::Celled {
                block,
                row,
                column,
                text,
            } => self.celled.push((block, row, column, text)),
            Then::Pried {
                key,
                named,
                shown,
                forge,
                ..
            } => {
                if let Some((of, text)) = named {
                    self.pried.push((at, key, of, text, shown, forge));
                }
            }
            Then::Edited {
                block,
                letter,
                over,
            } => {
                // Only a save that returned replaces them: one refused leaves them owed.
                for pending in &mut self.pending {
                    if pending.at == at
                        && let Then::Edited {
                            block: of, letter, ..
                        } = &mut pending.then
                        && *of == block
                        && letter.is_some_and(|letter| over.contains(&letter))
                    {
                        *letter = None;
                    }
                }
                self.edited.retain(|&(device, of, letter)| {
                    device != at || of != block || !over.contains(&letter)
                });
                if self.formatted.contains_key(&block) {
                    self.formatted.insert(block, Formatted::Contested);
                }
                self.edited.extend(letter.map(|letter| (at, block, letter)));
            }
            Then::Typed {
                block,
                typed,
                saved,
            } => {
                if self.formatted.contains_key(&block) {
                    self.formatted.insert(block, Formatted::Contested);
                }
                if typed.contains('z') {
                    match self.handler {
                        Handler::Sound | Handler::Undismissed => {
                            self.typed.push((at, block, Ledger::edit(&typed), saved));
                        }
                        Handler::Failed => {
                            self.closed
                                .push((at, block, None, Ledger::edit(&typed), saved));
                        }
                    }
                }
                if let Some(text) = self.blocks.get_mut(block).and_then(|b| b.text.get_mut(at)) {
                    *text = typed;
                }
            }
            Then::Remove { block } => {
                let removed = Made {
                    by: at,
                    emptied: false,
                    replayed: false,
                    call: "blocks:remove",
                    amid: self.episodes.get(at).cloned().unwrap_or_default(),
                    since: if self.reached(at) {
                        Since::Sent
                    } else {
                        Since::Unsent
                    },
                };
                if let Some(made) = self.blocks.get_mut(block) {
                    made.removed = Removal::Removed(removed);
                }
            }
            Then::Attached { page, key, bytes } => {
                self.attached.push(Attached {
                    by: at,
                    page,
                    key,
                    bytes,
                    unkept: false,
                });
            }
            Then::Saved { page } => {
                if let Some(Value::String(rev)) = value.get("revId") {
                    self.savepoints.push((at, page, rev.clone()));
                }
            }
            Then::Pinned { page, id } => {
                if let (Some(pins), Value::Boolean(pinned)) = (self.pins.get_mut(at), value) {
                    pins.insert(page, (pinned, id));
                }
            }
            Then::Role { role } => {
                if let Some(asked) = self.asked.get_mut(at) {
                    *asked = Some(role);
                }
            }
            Then::Upload { page, key, bytes } => {
                let token = format!("token-{key}");
                let peer = self.world.peer_mut(at)?;
                let posted = match value {
                    Value::String(url) => peer.driven.uploaded(&url, &bytes, "text/plain"),
                    other => Err(format!("files:generateUploadUrl answered {other:?}")),
                };
                let (file, Some(id)) = (posted, self.named(at, page)) else {
                    return Ok(());
                };
                let file = match file {
                    Ok(file) => file,
                    // The URL was answered before a second tab's account took the session, and
                    // the move spends it (docs/spec/files/storage.yaml, Url).
                    Err(error)
                        if self.ousted(at)
                            && error
                                .ends_with("Embedded upload URL is expired or already used.") =>
                    {
                        return Ok(());
                    }
                    Err(error) => {
                        self.failed.push((
                            "written",
                            format!("device {at} could not upload attachment {token}: {error}"),
                        ));
                        return Ok(());
                    }
                };
                self.call(
                    at,
                    "blocks:image",
                    &object(&[
                        ("space", self.place(page)),
                        ("page", id),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("key", Value::String(key.clone())),
                        ("token", Value::String(token)),
                        ("file", Value::String(file)),
                        ("type", Value::String("file".to_owned())),
                        ("props", object(&[])),
                    ]),
                    self.trashed(page),
                    Then::Attached { page, key, bytes },
                )?;
            }
            Then::Shared { sealed } => {
                if let Some(id) = value.as_str() {
                    self.spaces.insert(id.to_owned(), at);
                    if sealed {
                        self.private.insert(id.to_owned());
                    }
                }
                if let Some(shared) = self.shared.get_mut(at) {
                    *shared = Some((value.clone(), sealed));
                }
                self.invite(at, value)?;
            }
            Then::Invited { space } => {
                let (Some(token), Some(link)) = (value.get("token"), value.get("link")) else {
                    return Ok(());
                };
                let Some((_, text)) = link.as_str().and_then(|link| link.split_once('#')) else {
                    return Ok(());
                };
                let link = text.to_owned();
                self.call(
                    at,
                    "invites:create",
                    &object(&[
                        ("space", space),
                        ("token", token.clone()),
                        ("role", Value::String("editor".to_owned())),
                    ]),
                    false,
                    Then::Offered { link },
                )?;
            }
            Then::Offered { link } => self.links.push((self.co(at), link)),
            Then::Recovered => *self.lock_mut(at) = Lock::Open,
            Then::Approved { at } => *self.lock_mut(at) = Lock::Open,
            Then::Unlocked => {
                // A link the device opens joins it whatever it left before (docs/spec/sync/keys.yaml,
                // Invited, Unlock).
                let Some(token) = value.get("token").cloned() else {
                    self.failed.push((
                        "joined",
                        format!(
                            "device {at} opened an invite link and keys:unlock answered {value:?}"
                        ),
                    ));
                    return Ok(());
                };
                let watch = self.watches;
                self.watches += 1;
                let peer = self.world.peer_mut(at)?;
                let provider = peer.provider;
                peer.driven.drive(vec![CoreInput::Watch {
                    watch,
                    provider,
                    request: stood(
                        provider,
                        request(
                            CallKind::Query,
                            "invites:get",
                            &object(&[("token", token.clone())]),
                        ),
                    ),
                    hosted: true,
                }])?;
                self.joining.push((at, watch, token));
            }
            Then::Joined => {
                // The app opens the space it joined, as every app's Join does: its `spaces:get`,
                // which seats the device, and its Members sheet.
                let watch = self.watches;
                self.watches += 2;
                let peer = self.world.peer_mut(at)?;
                let provider = peer.provider;
                peer.driven.drive(vec![
                    CoreInput::Watch {
                        watch,
                        provider,
                        request: stood(
                            provider,
                            request(
                                CallKind::Query,
                                "spaces:get",
                                &object(&[("id", value.clone())]),
                            ),
                        ),
                        hosted: true,
                    },
                    CoreInput::Watch {
                        watch: watch + 1,
                        provider,
                        request: stood(
                            provider,
                            request(
                                CallKind::Query,
                                "members:list",
                                &super::paginated(&[("space", value.clone())]),
                            ),
                        ),
                        hosted: true,
                    },
                ])?;
                self.seating.push((at, watch, value.clone()));
                if let Some(removed) = self.removed.get_mut(at) {
                    *removed = None;
                }
                if let Some(inside) = self.inside.get_mut(at) {
                    *inside = Some(value);
                }
            }
            Then::Left => {
                if let (Some(inside), Some(quit)) = (self.inside.get_mut(at), self.quit.get_mut(at))
                {
                    *quit = inside.take();
                }
            }
            Then::Expelled { at: removed, space } => {
                if let Some(inside) = self.inside.get_mut(removed) {
                    *inside = None;
                }
                let blocks = self.blocks.len();
                if let Some(expelled) = self.removed.get_mut(removed) {
                    *expelled = Some(Expelled { space, blocks });
                }
            }
            Then::Remarked {
                page,
                comment,
                body,
            } => {
                if let Some(thread) = self
                    .pages
                    .get_mut(page)
                    .and_then(|made| made.views.get_mut(at))
                    .and_then(Option::as_mut)
                    .and_then(|view| view.thread.as_mut())
                {
                    thread.typed.insert(comment, body);
                }
            }
            Then::Asked { .. }
            | Then::Intruded
            | Then::Seated
            | Then::Commented
            | Then::Reacted { .. }
            | Then::Visited { .. } => {}
            // `blocks:move` to the top level takes the block out from under its parent.
            Then::Dragged { block } => {
                if let Some(made) = self.blocks.get_mut(block) {
                    made.under = None;
                }
            }
            Then::Forged { key, held, .. } => {
                self.forgers.push((at, key, held));
            }
            Then::Foreign => self.failed.push((
                "foreign",
                format!("device {at} made a page in a space it is no member of"),
            )),
        }
        Ok(())
    }

    /// The demo's page view of `page` on device `at`: its space, the page, its top level of
    /// blocks and its newest revision, as `paired.rs`'s `watch` opens the first three; the view keeps
    /// the first two watches' ids, and the other two follow them.
    fn view(&mut self, at: usize, page: usize, split: bool) -> Result<(), String> {
        let Some(id) = self.pages.get(page).map(|page| page.id.clone()) else {
            return Ok(());
        };
        let space = self.place(page);
        let (get, blocks) = (self.watches, self.watches + 1);
        self.watches += 4;
        let rows = split.then_some(SPLIT_ROWS);
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        peer.driven.drive(vec![
            CoreInput::Watch {
                watch: get,
                provider,
                request: stood(
                    provider,
                    request(CallKind::Query, "pages:get", &object(&[("id", id.clone())])),
                ),
                hosted: true,
            },
            CoreInput::Watch {
                watch: blocks,
                provider,
                request: stood(
                    provider,
                    blocked(&id, &Value::Null, (&Value::Null, &Value::Null), rows),
                ),
                hosted: true,
            },
            CoreInput::Watch {
                watch: blocks + 1,
                provider,
                request: stood(
                    provider,
                    request(CallKind::Query, "spaces:get", &object(&[("id", space)])),
                ),
                hosted: true,
            },
            CoreInput::Watch {
                watch: blocks + 2,
                provider,
                request: stood(
                    provider,
                    request(CallKind::Query, "rev:newest", &object(&[("id", id)])),
                ),
                hosted: true,
            },
        ])?;
        if let Some(view) = self
            .pages
            .get_mut(page)
            .and_then(|page| page.views.get_mut(at))
        {
            *view = Some(View {
                get,
                blocks,
                levels: vec![(Value::Null, vec![blocks])],
                rows,
                bounds: BTreeMap::from([(blocks, (Value::Null, Value::Null))]),
                splits: Vec::new(),
                listed: BTreeSet::new(),
                thread: None,
            });
        }
        let space = self.place(page);
        if !self.seated.contains(&(at, space.clone())) {
            self.seating.push((at, blocks + 1, space));
        }
        self.recreated()
    }

    /// Keeps what device `at`'s view of `page` last answered, as the view goes, its device having
    /// taken `changes` inputs that change what it holds (**recreated**).
    fn went_view(&mut self, at: usize, page: usize, changes: u64) {
        let Some(view) = (self.pages.get(page)).and_then(|made| made.views.get(at)?.as_ref())
        else {
            return;
        };
        let Some(peer) = self.world.peers.get(at) else {
            return;
        };
        let account = self.account(at);
        let levels = view
            .levels
            .iter()
            .flat_map(|(_, pages)| pages.iter().copied());
        let went: Vec<Went> = [view.get, view.blocks + 1, view.blocks + 2]
            .into_iter()
            .chain(levels)
            .filter_map(|watch| {
                let (_, name, args) = peer.driven.watched.get(&watch)?;
                Some(Went {
                    at,
                    asked: (name.clone(), args.clone()),
                    answer: valued(self.answer(at, watch)?)?,
                    account,
                    changes,
                    from: self.watches,
                })
            })
            .collect();
        for went in went {
            (self.went).retain(|held| held.at != at || held.asked != went.asked);
            self.went.push(went);
        }
    }

    /// The first answer published to a watch its device's app made for `went`'s query since it
    /// went, in the account it was answered in.
    fn answered_again(&self, went: &Went) -> Option<Value> {
        if self.account(went.at) != went.account {
            return None;
        }
        let peer = self.world.peers.get(went.at)?;
        let made: Vec<u32> = (peer.driven.watched.range(went.from..))
            .filter(|(_, (made, name, args))| {
                *made == Some(peer.provider) && *name == went.asked.0 && *args == went.asked.1
            })
            .map(|(watch, _)| *watch)
            .collect();
        if made.is_empty() {
            return None;
        }
        (peer.driven.published.iter().flatten())
            .filter(|publication| {
                publication
                    .subscribers
                    .iter()
                    .any(|watch| made.contains(watch))
            })
            .find_map(|publication| publication.answer.as_ref())
            .and_then(valued)
    }

    /// Judges each query a view that went had answered, once it is answered again
    /// (**recreated**; docs/spec/queries.yaml, Shown).
    fn recreated(&mut self) -> Result<(), String> {
        for went in std::mem::take(&mut self.went) {
            let Some(now) = self.answered_again(&went) else {
                self.went.push(went);
                continue;
            };
            if let Some(found) = self.forgot(&went, &now)? {
                self.failed.push(("recreated", found));
            }
        }
        Ok(())
    }

    /// What `now`, a view's answer to a query made again, forgot of `went`'s.
    fn forgot(&self, went: &Went, now: &Value) -> Result<Option<String>, String> {
        let peer = self.world.peer(went.at)?;
        let (was, is) = (entries(&went.answer), entries(now));
        let (at, name) = (went.at, &went.asked.0);
        if peer.driven.changes == went.changes {
            return Ok((was != is).then(|| {
                format!(
                    "device {at}'s view made again answers {name} other than before with no transition and no mutation between\n  was {was:?}\n  answers {is:?}"
                )
            }));
        }
        // A row of a later page is not the first answer's to list.
        if now.get("isDone") == Some(&Value::Boolean(false)) {
            return Ok(None);
        }
        let mut written = BTreeSet::new();
        peer.driven
            .core
            .outbox_calls(&mut |call| {
                if !call.answered {
                    written.extend(call.inserts.into_iter().map(|(_, id)| id));
                }
            })
            .map_err(|error| error.to_string())?;
        let id = |row: &Value| row.get("_id").and_then(Value::as_str).map(str::to_owned);
        let listed: BTreeSet<String> = is.iter().filter_map(id).collect();
        Ok(was
            .iter()
            .find(|row| {
                id(row).is_some_and(|id| written.contains(&id) && !listed.contains(&id))
                    && !self.leaving(row)
            })
            .map(|row| {
                format!(
                    "device {at}'s view made again answers {name} without a row its unsettled mutation inserted\n  {row:?}\n  answers {is:?}"
                )
            }))
    }

    /// Whether `row` is a block the world takes from its level: removed, its page trashed, or a
    /// removal or a move of it unanswered.
    fn leaving(&self, row: &Value) -> bool {
        let key = row.get("key").and_then(Value::as_str);
        key.and_then(|key| self.blocks.iter().position(|made| made.key == key))
            .is_some_and(|block| {
                self.away(block)
                    || self.pending.iter().any(|pending| {
                        matches!(pending.then, Then::Remove { block: taken } | Then::Dragged { block: taken } if taken == block)
                    })
            })
    }

    /// An invite link to `space`, device `at`'s own, minted for the co-member.
    fn invite(&mut self, at: usize, space: Value) -> Result<(), String> {
        self.call(
            at,
            "_embedded/keys:invite",
            &object(&[
                ("audience", space.clone()),
                ("url", Value::String(super::URL.to_owned())),
            ]),
            false,
            Then::Invited { space },
        )
    }

    /// Whether device `at` has a call of the invite, join or leave it made in flight.
    fn inviting(&self, at: usize) -> bool {
        self.pending.iter().any(|pending| {
            pending.at == at
                && matches!(
                    pending.then,
                    Then::Shared { .. }
                        | Then::Invited { .. }
                        | Then::Offered { .. }
                        | Then::Unlocked
                        | Then::Joined
                        | Then::Left
                        | Then::Expelled { .. }
                )
                || matches!(pending.then, Then::Expelled { at: removed, .. } if removed == at)
        }) || self.joining.iter().any(|(device, ..)| *device == at)
    }

    /// Device `at`'s Members sheet of the room, held throughout: its list and its
    /// `members:refused` card.
    fn sheet(&mut self, at: usize) -> Result<(), String> {
        let watch = self.watches;
        self.watches += 2;
        if let Some(sheet) = self.sheets.get_mut(at) {
            *sheet = watch;
        }
        let at_space = [("space", self.space.clone())];
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        peer.driven.drive(vec![
            CoreInput::Watch {
                watch,
                provider,
                request: stood(
                    provider,
                    request(CallKind::Query, "members:refused", &object(&at_space)),
                ),
                hosted: true,
            },
            CoreInput::Watch {
                watch: watch + 1,
                provider,
                request: stood(
                    provider,
                    request(
                        CallKind::Query,
                        "members:list",
                        &super::paginated(&at_space),
                    ),
                ),
                hosted: true,
            },
        ])
    }

    /// docs/spec/mutations/revisions.yaml, Own: a card opens its page's screen, whose watches
    /// hold the rows its refusals' access check reads, which an emptied store keeps no page of
    /// until then.
    fn screened(&mut self, at: usize, place: &Value) -> Result<(), String> {
        let emptied = self.emptied.get(&at).is_some_and(|met| met.count > 0);
        let unscreened = (0..self.pages.len()).find(|&page| {
            emptied
                && self.named(at, page).as_ref() == Some(place)
                && self.pages[page].views[at].is_none()
        });
        if let Some(page) = unscreened {
            self.view(at, page, false)?;
            self.settle()?;
            self.collect()?;
        }
        Ok(())
    }

    /// Each device's Not saved list, read to its end once, with the refusals its partition keeps;
    /// `None` for a device whose list does not load.
    fn unsaved_read(&mut self) -> Result<Vec<Option<Unsaved>>, String> {
        let mut lists = Vec::with_capacity(DEVICES);
        for at in 0..DEVICES {
            let mut list = Unsaved {
                first: Value::Null,
                open: None,
                cards: Vec::new(),
                listed: Vec::new(),
                rows: BTreeSet::new(),
                calls: Vec::new(),
                kept: Vec::new(),
            };
            let mut cursor = Value::Null;
            let read = loop {
                let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", cursor)]);
                let Some(page) = self.world.loaded(
                    at,
                    CallKind::Query,
                    "rev:unsaved",
                    &object(&[("paginationOpts", opts)]),
                )?
                else {
                    break None;
                };
                if let Some(Value::Array(cards)) = page.get("page") {
                    list.cards.extend(cards.iter().cloned());
                }
                let next = match (page.get("isDone"), page.get("continueCursor")) {
                    (Some(Value::Boolean(false)), Some(next)) => Some(next.clone()),
                    _ => None,
                };
                if list.first == Value::Null {
                    (list.first, list.open) = (page, self.unsaved_open(at));
                }
                match next {
                    Some(next) => cursor = next,
                    None => break Some(list),
                }
            };
            let read = match read {
                Some(mut list) => {
                    list.kept = self
                        .world
                        .peer(at)?
                        .driven
                        .core
                        .refused_all()
                        .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?;
                    let text = |revision: &Value, field: &str| {
                        Some(revision.get(field)?.as_str()?.to_owned())
                    };
                    self.places[at]
                        .extend(list.cards.iter().filter_map(|card| text(card, "place")));
                    for place in self.places[at].clone() {
                        let place = Value::String(place);
                        let page = self.world.loaded(
                            at,
                            CallKind::Query,
                            "rev:page",
                            &object(&[("place", place.clone())]),
                        )?;
                        if page == Some(Value::Null) {
                            // No page its reader can read: its card is all the app shows.
                            let created = |kept: &Value| match kept.get("createdAt") {
                                Some(Value::Float64(at)) => *at,
                                _ => f64::NAN,
                            };
                            let mut placed: Vec<&Value> = (list.kept.iter())
                                .filter(|kept| place.as_str() == Some(&place_of(kept)))
                                .collect();
                            placed.sort_by(|kept, other| {
                                (created(other).total_cmp(&created(kept)))
                                    .then_with(|| text(other, "revId").cmp(&text(kept, "revId")))
                            });
                            list.listed.extend(placed.into_iter().cloned());
                            continue;
                        }
                        self.screened(at, &place)?;
                        // docs/spec/storage/ids.md, Unnamed
                        let read: BTreeSet<String> = (list.listed.iter())
                            .filter_map(|row| text(row, "revId"))
                            .collect();
                        self.history(at, ("rev:refused", &[("id", place)]), &mut |revision| {
                            if text(revision, "revId").is_none_or(|rev| !read.contains(&rev)) {
                                list.listed.push(revision.clone());
                            }
                            false
                        })?;
                    }
                    list.rows = (list.listed.iter())
                        .filter_map(|row| Some((text(row, "table")?, text(row, "rowId")?)))
                        .collect();
                    list.calls = (list.listed.iter())
                        .filter(|revision| call_of(revision).is_some())
                        .cloned()
                        .collect();
                    Some(list)
                }
                None => None,
            };
            lists.push(read);
        }
        Ok(lists)
    }

    /// Device `at`'s cards are its notices: one at each place where it keeps a refusal, showing the
    /// newest there, and none its app dismissed, across an emptying too, unless a refusal was
    /// written there since; and its app lists every refusal it keeps, newest first a place
    /// (**called**; docs/spec/mutations/revisions.yaml, Refused).
    fn noticed(&mut self, at: usize, list: &Unsaved) {
        let created = |revision: &Value| match revision.get("createdAt") {
            Some(Value::Float64(at)) => *at,
            _ => f64::NAN,
        };
        let named = |revision: &Value, field: &str| {
            (revision.get(field).and_then(Value::as_str))
                .unwrap_or_default()
                .to_owned()
        };
        let mut kept: BTreeMap<String, Vec<(f64, String)>> = BTreeMap::new();
        for revision in &list.kept {
            kept.entry(place_of(revision))
                .or_default()
                .push((created(revision), named(revision, "revId")));
        }
        for (place, (_, rev)) in (kept.iter())
            .flat_map(|(place, refusals)| refusals.iter().map(move |refusal| (place, refusal)))
        {
            if self.withdrew(at, &Refusal::Revision(rev.clone())) {
                self.failed.push((
                    "called",
                    format!(
                        "device {at} keeps a refusal whose removal the deployment applied\n  {rev} at {place}"
                    ),
                ));
            }
        }
        for refusals in kept.values_mut() {
            refusals.sort_by(|(at, rev), (on, other)| on.total_cmp(at).then(other.cmp(rev)));
        }
        let mut listed: BTreeMap<String, Vec<(f64, String)>> = BTreeMap::new();
        for revision in &list.listed {
            listed
                .entry(place_of(revision))
                .or_default()
                .push((created(revision), named(revision, "revId")));
        }
        if listed != kept {
            self.failed.push((
                "called",
                format!(
                    "device {at}'s app lists other refusals at the places its cards named than its device keeps, newest first\n  lists {listed:?}\n  keeps {kept:?}"
                ),
            ));
        }
        let mut shown = BTreeMap::new();
        for card in &list.cards {
            let (rev, place) = (named(card, "revId"), named(card, "place"));
            if shown.insert(place.clone(), rev.clone()).is_some() {
                self.failed.push((
                    "called",
                    format!("device {at}'s Not saved list shows a place twice\n  {rev} at {place}"),
                ));
            }
        }
        let emptied = self.emptied.get(&at).map_or(0, |met| met.count);
        for (place, refusals) in &kept {
            let Some((_, newest)) = refusals.first() else {
                continue;
            };
            let waits = self.removals.iter().find_map(|asked| match &asked.asked {
                Asked::Dismissed { beneath } if asked.at == at && asked.rev == *newest => {
                    Some(Cleared {
                        crossed: asked.rewound || emptied > asked.emptied,
                        beneath: beneath.clone(),
                    })
                }
                _ => None,
            });
            let cleared = waits.or_else(|| self.cleared.get(&(at, newest.clone())).cloned());
            let stands = match cleared {
                Some(Cleared { crossed: true, .. }) => None,
                Some(Cleared { beneath, .. }) => {
                    Some(refusals.iter().any(|(_, rev)| !beneath.contains(rev)))
                }
                None => Some(true),
            };
            let card = shown.remove(place);
            if card.as_ref().is_some_and(|rev| rev != newest)
                || stands.is_some_and(|stands| stands != card.is_some())
            {
                self.failed.push((
                    "called",
                    format!(
                        "device {at}'s Not saved list shows {card:?} at {place}, where its newest refusal is {newest} and its card {}",
                        if stands == Some(false) { "was dismissed" } else { "stands" }
                    ),
                ));
            }
        }
        for (place, rev) in shown {
            self.failed.push((
                "called",
                format!(
                    "device {at}'s Not saved list shows a refusal its device does not keep\n  {rev} at {place}"
                ),
            ));
        }
    }

    /// Whether device `at`'s app removed `refusal`: the deployment accepted it, or its call still
    /// waits in the outbox, the refusal gone by the device's own run.
    fn withdrew(&self, at: usize, refusal: &Refusal) -> bool {
        self.withdrawn.contains(&(at, refusal.clone()))
            || self.removals.iter().any(|waits| {
                waits.at == at
                    && match (&waits.asked, refusal) {
                        (Asked::Removed { row, .. }, Refusal::Row(of)) => row == of,
                        (Asked::Removed { mutation, .. }, Refusal::Call(of)) => mutation == of,
                        (Asked::Dismissed { .. }, _) | (_, Refusal::Revision(_)) => false,
                    }
            })
    }

    /// Whether device `at` kept the refusal of `table`'s row `id`: its Not saved list `lists` it,
    /// or its app removed it there (docs/spec/mutations/revisions.yaml, Refused, Kept).
    fn refused_kept(&self, lists: &[Option<Unsaved>], at: usize, table: &str, id: &Value) -> bool {
        id.as_str().is_some_and(|id| {
            self.withdrew(at, &Refusal::Row(id.to_owned()))
                || lists
                    .get(at)
                    .and_then(Option::as_ref)
                    .is_some_and(|list| list.rows.contains(&(table.to_owned(), id.to_owned())))
        })
    }

    /// At a settled quiet each removal or dismissal of a refusal has one outcome, read from the
    /// deployment's answers to its device's seat and from its device's outbox: applied, its refusal
    /// gone or its card cleared; refused, its whole run undone so its device holds the refusal
    /// again and its card may show it; or still in its device's outbox, judged at a later quiet. Any
    /// other, but one a rewound store lost, and any refusal no device's call claims, fails (**kept**;
    /// docs/spec/mutations/revisions.yaml, Refused, Kept; principles.NoLoss).
    fn unrefused(&mut self) -> Result<(), String> {
        let decided = self.world.socket.decided()?;
        for removal in std::mem::take(&mut self.removals) {
            let Unrefused {
                at, seat, ref rev, ..
            } = removal;
            let path = removal.asked.path();
            let claimed = decided.iter().find(|record| {
                record["path"].as_str() == Some(path)
                    && record["seat"].as_u64() == Some(seat)
                    && record["args"]["revId"].as_str() == Some(rev.as_str())
                    && record["mutation"]
                        .as_str()
                        .is_some_and(|id| !self.unrefuses.contains(id))
            });
            let Some(record) = claimed else {
                let mut held = false;
                self.world
                    .peer(at)?
                    .driven
                    .core
                    .outbox_calls(&mut |call| {
                        held |= !call.answered
                            && call.path == path
                            && call.args.get("revId").and_then(Value::as_str) == Some(rev.as_str());
                    })
                    .map_err(|error| format!("device {at}'s outbox does not read: {error}"))?;
                if held {
                    self.removals.push(removal);
                } else if !removal.rewound {
                    self.failed.push((
                        "kept",
                        format!(
                            "device {at}'s {path} of a refusal is neither decided by the deployment nor held in its outbox once the world is quiet\n  {rev}"
                        ),
                    ));
                }
                continue;
            };
            if let Some(id) = record["mutation"].as_str() {
                self.unrefuses.insert(id.to_owned());
            }
            if !matches!(record["outcome"].as_str(), Some("merge" | "head" | "none")) {
                let held = self
                    .world
                    .peer(at)?
                    .driven
                    .core
                    .refused_all()
                    .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?
                    .iter()
                    .any(|revision| {
                        revision.get("revId").and_then(Value::as_str) == Some(rev.as_str())
                    });
                // docs/spec/mutations/revisions.yaml, Refused
                self.cleared.remove(&(at, rev.clone()));
                if !held {
                    self.failed.push((
                        "kept",
                        format!(
                            "device {at}'s {path} of a refusal was refused, and its device no longer holds the refusal\n  {rev}"
                        ),
                    ));
                }
                continue;
            }
            let crossed = removal.rewound || self.emptied(at)? > removal.emptied;
            let Unrefused { rev, asked, .. } = removal;
            match asked {
                Asked::Dismissed { beneath } => {
                    self.cleared.insert((at, rev), Cleared { crossed, beneath });
                }
                Asked::Removed { row, mutation } => {
                    for kept in self.kept[at].values_mut() {
                        kept.rows.remove(&rev);
                    }
                    self.withdrawn.insert((at, Refusal::Row(row)));
                    if !crossed {
                        self.withdrawn.insert((at, Refusal::Revision(rev)));
                    }
                    self.withdrawn.insert((at, Refusal::Call(mutation)));
                }
            }
        }
        for record in &decided {
            if let (Some(id), Some(path @ ("rev:remove" | "rev:dismiss")), Some(outcome)) = (
                record["mutation"].as_str(),
                record["path"].as_str(),
                record["outcome"].as_str(),
            ) && !matches!(outcome, "merge" | "head" | "none")
                && self.unrefuses.insert(id.to_owned())
            {
                self.failed.push((
                    "kept",
                    format!(
                        "the deployment refused a {path} of a refusal that no device's call claims\n  {record}"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The newest refusal of a page row device `at` keeps: its row, its revision and its call.
    fn unrefusable(&self, at: usize) -> Result<Option<(String, String, String)>, String> {
        let kept = self
            .world
            .peer(at)?
            .driven
            .core
            .refused_all()
            .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?;
        let text = |revision: &Value, field: &str| {
            revision
                .get(field)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let created = |revision: &Value| match revision.get("createdAt") {
            Some(Value::Float64(at)) => *at,
            _ => f64::NEG_INFINITY,
        };
        let Some(removed) = kept
            .iter()
            .filter(|revision| {
                text(revision, "subject").as_deref() == Some("row")
                    && text(revision, "table").as_deref() == Some("pages")
            })
            .max_by(|left, right| {
                created(left)
                    .total_cmp(&created(right))
                    .then_with(|| text(left, "revId").cmp(&text(right, "revId")))
            })
        else {
            return Ok(None);
        };
        let (Some(row), Some(rev), Some(mutation)) = (
            text(removed, "rowId"),
            text(removed, "revId"),
            text(removed, "mutationId"),
        ) else {
            return Ok(None);
        };
        Ok(Some((row, rev, mutation)))
    }

    /// The first page device `at`'s open Not saved list shows now: `None` while it shows no answer.
    fn unsaved_open(&self, at: usize) -> Option<Value> {
        match self.answer(at, self.unsaved[at]) {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        }
    }

    /// The refusals device `at`'s "Not saved" list shows now, each its revision's id and its place:
    /// `None` while it shows no answer.
    fn unsaved_shown(&self, at: usize) -> Option<Vec<(String, String)>> {
        let watch = *self.unsaved.get(at)?;
        let (rows, _) = self.answered_page(at, watch, usize::MAX)?;
        Some(
            rows.iter()
                .map(|row| {
                    let text = |field: &str| {
                        row.get(field)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    (text("revId"), text("place"))
                })
                .collect(),
        )
    }

    /// Device `at`'s Trash screen opened, or closed where `open` is false: the room's trashed
    /// pages, held while it is open.
    fn trashes(&mut self, at: usize, open: bool) -> Result<(), String> {
        let watch = self.watches;
        self.watches += 1;
        let space = self.space.clone();
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        let shown = self.trashes.get_mut(at).ok_or("no such device")?;
        let mut inputs: Vec<CoreInput<'static>> = shown
            .take()
            .map(|watch| CoreInput::Unwatch { watch })
            .into_iter()
            .collect();
        if open {
            inputs.push(CoreInput::Watch {
                watch,
                provider,
                request: stood(
                    provider,
                    request(
                        CallKind::Query,
                        "pages:trashed",
                        &super::paginated(&[("space", space)]),
                    ),
                ),
                hosted: true,
            });
            *shown = Some(watch);
        }
        peer.driven.drive(inputs)
    }

    /// Device `at`'s search palette asking `query` of the room's pages, its last search unwatched.
    fn search(&mut self, at: usize, query: String, ranked: Ranked) -> Result<(), String> {
        let watch = self.watches;
        self.watches += 1;
        let space = self.space.clone();
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        let shown = self.searches.palettes.get_mut(at).ok_or("no such device")?;
        let mut inputs: Vec<CoreInput<'static>> = shown
            .take()
            .map(|palette| CoreInput::Unwatch {
                watch: palette.watch,
            })
            .into_iter()
            .collect();
        inputs.push(CoreInput::Watch {
            watch,
            provider,
            request: stood(
                provider,
                request(
                    CallKind::Query,
                    "pages:search",
                    &super::paginated(&[("space", space), ("query", Value::String(query.clone()))]),
                ),
            ),
            hosted: true,
        });
        *shown = Some(Palette {
            watch,
            query,
            ranked,
        });
        peer.driven.drive(inputs)
    }

    /// The member row device `at`'s Members sheet lists for device `of`, by the id `at` names it,
    /// and its role.
    fn listed_member(&self, at: usize, of: usize) -> Option<(Value, String)> {
        let user = self.world.peers.get(of)?.user;
        let Some(CoreAnswer::Returned { value }) = self.answer(at, self.sheets.get(at)? + 1) else {
            return None;
        };
        let list = Value::decode(value).ok()?;
        let row = list
            .get("page")?
            .as_array()?
            .iter()
            .find(|row| row.get("user").and_then(Value::as_str) == Some(user))?;
        Some((
            row.get("_id")?.clone(),
            row.get("role")?.as_str()?.to_owned(),
        ))
    }

    /// Whether device `at`'s Members sheet lists it an owner of the room, as the sheet offers a
    /// role change only then: its own run then applies the change, so a refusal is a revision
    /// it keeps.
    fn owner(&self, at: usize) -> bool {
        self.listed_member(at, at)
            .is_some_and(|(_, role)| role == "owner")
    }

    /// Carol's first launch: her fresh device signs in, and in that same turn, before its keys load,
    /// creates a space; once the world settles the create returned and the deployment holds her
    /// membership (**launched**, docs/spec/sync/keys.yaml, Added). Her device then stays in the
    /// world, taking its turns, with no step of its own.
    fn launch(&mut self) -> Result<(), String> {
        let mut carol = Peer::new(
            "carol",
            4,
            Driven::apart(&self.pack, &self.dir.join("carol"))?,
        );
        carol.boot()?;
        let call = carol.driven.next_call();
        // Made after `setAuth`, the call waits for the identity it admits
        // (docs/spec/runtime/client.yaml, Signed).
        carol.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand: Stand::Provider {
                    provider: carol.provider,
                },
                ..request(
                    CallKind::Mutation,
                    "spaces:create",
                    &object(&[
                        ("kind", Value::String("private".to_owned())),
                        ("name", Value::String("Carol's".to_owned())),
                    ]),
                )
            },
        }])?;
        self.world.peers.push(carol);
        // A held job, such as a reset's slice, keeps the world from settling
        // (docs/spec/sync/reset.md, Slices).
        let lagged = self.scheduler == Scheduler::Lagged;
        if lagged {
            self.world.socket.release()?;
        }
        let settled = self.world.settle();
        if lagged {
            self.world.socket.hold()?;
        }
        let answer = self
            .world
            .peers
            .get_mut(DEVICES)
            .and_then(|carol| carol.driven.settled(call));
        let held = self
            .world
            .socket
            .rows("members")?
            .iter()
            .any(|row| row["user"] == "carol");
        if !(settled.is_ok() && matches!(answer, Some(CoreAnswer::Returned { .. })) && held) {
            self.failed.push((
                "launched",
                format!(
                    "carol created a space in the turn her fresh device signed in: {}; the deployment holds her membership {held}\n  {}",
                    match &answer {
                        Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
                        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                            format!("{} {}", failure.code.as_deref().unwrap_or_default(), failure.message)
                        }
                        _ => "never settled".to_owned(),
                    },
                    settled.err().unwrap_or_default(),
                ),
            ));
        }
        Ok(())
    }

    /// The co-member row device `at` taps Remove on in its Share sheet of `space`, as the app
    /// offers it only there: the sheet's `members:list` watched and the world settled, so the
    /// device holds the row its run deletes (docs/spec/queries.yaml, Disclosed;
    /// docs/spec/sync/keys.yaml, Added). None while the sheet lists no such row, as a sheet still
    /// loading offers no Remove.
    fn sheeted(
        &mut self,
        at: usize,
        of: usize,
        space: &Value,
        named: bool,
    ) -> Result<Option<Value>, String> {
        let watch = self.watches;
        self.watches += 1;
        let user = self.world.peer(of)?.user;
        let (name, args) = if named {
            let users = Value::Array(vec![Value::String(user.to_owned())]);
            (
                "members:named",
                object(&[("space", space.clone()), ("users", users)]),
            )
        } else {
            (
                "members:list",
                super::paginated(&[("space", space.clone())]),
            )
        };
        let peer = self.world.peer_mut(at)?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: stood(provider, request(CallKind::Query, name, &args)),
            hosted: true,
        }])?;
        self.settle()?;
        let Some(CoreAnswer::Returned { value }) = self.answer(at, watch) else {
            return Ok(None);
        };
        Ok(Value::decode(value).ok().and_then(|list| {
            if named { Some(&list) } else { list.get("page") }?
                .as_array()?
                .iter()
                .find(|row| row.get("user").and_then(Value::as_str) == Some(user))?
                .get("_id")
                .cloned()
        }))
    }

    /// The deployment's `members` row of device `at` in `space`.
    /// A device names a space by the lineage it files the row under, the deployment's rows by its
    /// hosted id (docs/spec/storage/ids.md, First).
    fn membership(&mut self, at: usize, space: &Value) -> Result<Option<Value>, String> {
        let user = self.world.peer(at)?.user;
        let named = super::json(space);
        let space = self
            .world
            .socket
            .rows("spaces")?
            .into_iter()
            .find(|row| {
                Some(&row["_id"]) == named.as_ref()
                    || Some(&row["embedded"]["lineage"]) == named.as_ref()
            })
            .map(|row| row["_id"].clone());
        Ok(self
            .world
            .socket
            .rows("members")?
            .into_iter()
            .find(|row| Some(&row["space"]) == space.as_ref() && row["user"].as_str() == Some(user))
            .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned()))))
    }

    /// A private space the deployment holds that device `at`'s user is no member of, by its
    /// hosted id.
    fn foreign(&mut self, at: usize) -> Result<Option<Value>, String> {
        let spaces = self.world.socket.rows("spaces")?;
        let mut first = None;
        for row in spaces {
            if row["kind"].as_str() != Some("private") {
                continue;
            }
            let Some(id) = row["_id"].as_str().map(|id| Value::String(id.to_owned())) else {
                continue;
            };
            if self.membership(at, &id)?.is_some() {
                continue;
            }
            if !self.foreigners.contains(&id) {
                self.foreigners.push(id.clone());
                return Ok(Some(id));
            }
            first.get_or_insert(id);
        }
        Ok(first)
    }

    /// Each join page whose `invites:get` shows its invite runs `spaces:join`.
    fn join(&mut self) -> Result<(), String> {
        for (at, watch, token) in std::mem::take(&mut self.joining) {
            // The link page closes once its device signs in to another account: the join it
            // would make is that account's (docs/spec/principles.yaml, Convex).
            if !self.own(at) {
                continue;
            }
            let shown = match self.answer(at, watch) {
                Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                _ => None,
            };
            match shown {
                Some(invite) if invite != Value::Null => self.call(
                    at,
                    "spaces:join",
                    &object(&[("token", token)]),
                    false,
                    Then::Joined,
                )?,
                _ => self.joining.push((at, watch, token)),
            }
        }
        Ok(())
    }

    /// The demo's seat (`spaces.ts`, `seat`): each view whose `spaces:get` answered its device
    /// unseated calls `spaces:seat` once, as the apps do as a space opens; a locked device calls it
    /// too, which the apps skip, so the core's refusal runs.
    fn seat(&mut self) -> Result<(), String> {
        for (at, watch, space) in std::mem::take(&mut self.seating) {
            let seated = match self.answer(at, watch) {
                Some(CoreAnswer::Returned { value }) => match Value::decode(value) {
                    Ok(Value::Object(fields)) => fields.get("seated").cloned(),
                    _ => None,
                },
                _ => None,
            };
            match seated {
                None => self.seating.push((at, watch, space)),
                Some(seated) => {
                    if self.seated.contains(&(at, space.clone())) {
                        continue;
                    }
                    self.seated.push((at, space.clone()));
                    if seated == Value::Boolean(false) {
                        self.unordered.push((at, space.clone()));
                        self.call(
                            at,
                            "spaces:seat",
                            &object(&[("space", space)]),
                            false,
                            Then::Seated,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    fn unview(&mut self, at: usize, page: usize) -> Result<(), String> {
        let changes = self.world.peer(at)?.driven.changes;
        self.went_view(at, page, changes);
        let Some(view) = self
            .pages
            .get_mut(page)
            .and_then(|page| page.views.get_mut(at))
        else {
            return Ok(());
        };
        let Some(View {
            get,
            blocks,
            levels,
            splits,
            ..
        }) = view.take()
        else {
            return Ok(());
        };
        let peer = self.world.peer_mut(at)?;
        peer.driven.drive(
            [get, blocks + 1, blocks + 2]
                .into_iter()
                .chain(levels.into_iter().flat_map(|(_, pages)| pages))
                .chain(splits.into_iter().flat_map(|(_, halves)| halves))
                .map(|watch| CoreInput::Unwatch { watch })
                .collect(),
        )
    }

    /// Each level of a view whose last page answered that more follow loads the next, from the
    /// cursor it answered, as the demo's editor calls `loadMore` while the list can load more, and
    /// each block a level lists with `nested` set has its children read, as the editor reads them.
    fn load(&mut self) -> Result<(), String> {
        for page in 0..self.pages.len() {
            for at in 0..DEVICES {
                self.split(at, page)?;
                let Some(view) = self.pages[page].views[at].as_ref() else {
                    continue;
                };
                let rows = view.rows;
                let mut asks: Vec<(Option<usize>, Value, Value)> = Vec::new();
                for (level, (_, pages)) in view.levels.iter().enumerate() {
                    for (index, watch) in pages.iter().enumerate() {
                        let Some((rows, next)) = self.answered_page(at, *watch, usize::MAX) else {
                            continue;
                        };
                        if index + 1 == pages.len()
                            && let Some(cursor) = next
                        {
                            asks.push((Some(level), view.levels[level].0.clone(), cursor));
                        }
                        for row in rows {
                            let Value::Object(row) = row else {
                                continue;
                            };
                            let Some(id) = row.get("_id") else {
                                continue;
                            };
                            if row.get("nested") == Some(&Value::Boolean(true))
                                && !view.levels.iter().any(|(parent, _)| parent == id)
                                && !asks.iter().any(|(_, parent, _)| parent == id)
                            {
                                asks.push((None, id.clone(), Value::Null));
                            }
                        }
                    }
                }
                let id = self.pages[page].id.clone();
                for (level, parent, cursor) in asks {
                    let watch = self.watches;
                    self.watches += 1;
                    let peer = self.world.peer_mut(at)?;
                    let provider = peer.provider;
                    peer.driven.drive(vec![CoreInput::Watch {
                        watch,
                        provider,
                        request: stood(
                            provider,
                            blocked(&id, &parent, (&cursor, &Value::Null), rows),
                        ),
                        hosted: true,
                    }])?;
                    let Some(view) = self.pages[page].views[at].as_mut() else {
                        continue;
                    };
                    view.bounds.insert(watch, (cursor, Value::Null));
                    match level.and_then(|level| view.levels.get_mut(level)) {
                        Some((_, pages)) => pages.push(watch),
                        None => view.levels.push((parent, vec![watch])),
                    }
                }
            }
        }
        Ok(())
    }

    /// Device `at`'s view of `page`, where it reads at most [`SPLIT_ROWS`] rows a page, splits each
    /// page whose answer recommends or requires a split into two halves, from its cursor to the
    /// split cursor and from there to its continue cursor, and lists the halves in its place once
    /// both answered, as Convex's `usePaginatedQuery` does.
    fn split(&mut self, at: usize, page: usize) -> Result<(), String> {
        let Some(view) = self.pages[page].views[at].as_ref() else {
            return Ok(());
        };
        let Some(rows) = view.rows else {
            return Ok(());
        };
        let split: Vec<(u32, [u32; 2])> = view
            .splits
            .iter()
            .filter(|(_, halves)| {
                halves
                    .iter()
                    .all(|half| self.answered_page(at, *half, usize::MAX).is_some())
            })
            .copied()
            .collect();
        let mut asked = Vec::new();
        for (parent, pages) in &view.levels {
            for watch in pages {
                if view.splits.iter().any(|(splitting, _)| splitting == watch) {
                    continue;
                }
                let (Some((at_split, end)), Some((cursor, _))) =
                    (self.recommended(at, *watch), view.bounds.get(watch))
                else {
                    continue;
                };
                asked.push((parent.clone(), *watch, cursor.clone(), at_split, end));
            }
        }
        let id = self.pages[page].id.clone();
        let mut inputs: Vec<CoreInput<'static>> = split
            .iter()
            .map(|(watch, _)| CoreInput::Unwatch { watch: *watch })
            .collect();
        let Some(view) = self.pages[page].views[at].as_mut() else {
            return Ok(());
        };
        for (watch, halves) in split {
            for (_, pages) in &mut view.levels {
                if let Some(index) = pages.iter().position(|listed| *listed == watch) {
                    pages.splice(index..=index, halves);
                }
            }
            view.bounds.remove(&watch);
            view.splits.retain(|(splitting, _)| *splitting != watch);
        }
        let peer = self.world.peer_mut(at)?;
        for (parent, watch, cursor, at_split, end) in asked {
            let halves = [self.watches, self.watches + 1];
            self.watches += 2;
            for (half, bounds) in halves
                .into_iter()
                .zip([(cursor, at_split.clone()), (at_split, end)])
            {
                inputs.push(CoreInput::Watch {
                    watch: half,
                    provider: peer.provider,
                    request: stood(
                        peer.provider,
                        blocked(&id, &parent, (&bounds.0, &bounds.1), Some(rows)),
                    ),
                    hosted: true,
                });
                view.bounds.insert(half, bounds);
            }
            view.splits.push((watch, halves));
        }
        if inputs.is_empty() {
            return Ok(());
        }
        peer.driven.drive(inputs)
    }

    /// The split cursor and continue cursor of the page device `at` watches as `watch`, where its
    /// last answer recommends or requires a split.
    fn recommended(&self, at: usize, watch: u32) -> Option<(Value, Value)> {
        let CoreAnswer::Returned { value } = self.answer(at, watch)? else {
            return None;
        };
        let Ok(Value::Object(mut answered)) = Value::decode(value) else {
            return None;
        };
        let splits = matches!(
            answered.get("pageStatus"),
            Some(Value::String(status)) if status == "SplitRecommended" || status == "SplitRequired"
        );
        match (
            answered.remove("splitCursor"),
            answered.remove("continueCursor"),
        ) {
            (Some(split @ Value::String(_)), Some(end @ Value::String(_))) if splits => {
                Some((split, end))
            }
            _ => None,
        }
    }

    /// The rows a `pages:blocks` page device `at` watches as `watch` listed once its first `upto`
    /// publications went out, and the cursor its next page loads from while more follow: `None`
    /// while it returned no page.
    fn answered_page(
        &self,
        at: usize,
        watch: u32,
        upto: usize,
    ) -> Option<(Vec<Value>, Option<Value>)> {
        let CoreAnswer::Returned { value } = self.released(at, watch, upto)? else {
            return None;
        };
        let Ok(Value::Object(mut answered)) = Value::decode(value) else {
            return None;
        };
        let Some(Value::Array(rows)) = answered.remove("page") else {
            return None;
        };
        let next = match answered.remove("isDone") {
            Some(Value::Boolean(false)) => answered.remove("continueCursor"),
            _ => None,
        };
        Some((rows, next))
    }

    /// The last answer device `at`'s core published to subscriber `watch`.
    fn answer(&self, at: usize, watch: u32) -> Option<&CoreAnswer> {
        self.released(at, watch, usize::MAX)
    }

    /// [`Self::answer`] as device `at`'s core had released it once its first `upto` publications
    /// went out: what its clients showed at the end of that turn.
    fn released(&self, at: usize, watch: u32, upto: usize) -> Option<&CoreAnswer> {
        let published = self.world.peers.get(at)?.driven.published.as_ref()?;
        published
            .get(..upto.min(published.len()))?
            .iter()
            .rev()
            .find(|publication| publication.subscribers.contains(&watch))?
            .answer
            .as_ref()
    }

    /// The calls device `at`'s outbox holds.
    fn laid(&self, at: usize) -> Result<BTreeSet<String>, String> {
        let mut ids = BTreeSet::new();
        self.world
            .peer(at)?
            .driven
            .core
            .outbox_calls(&mut |call| {
                ids.insert(call.id);
            })
            .map_err(|error| error.to_string())?;
        Ok(ids)
    }

    /// [`Act::Uncut`]'s keystroke into `block`: a whole frame's success never reaches device `at`
    /// while its view shows the text before it, loading allowed (docs/spec/storage/end.md, Watches;
    /// docs/spec/queries.yaml, Together).
    fn uncut_typed(&mut self, at: usize, tear: Tear, block: usize) -> Result<(), String> {
        let peer = self.world.peer_mut(at)?;
        let kept = peer.driven.settles.replace(Vec::new());
        self.act(&Act::Type { at, block })?;
        let peer = self.world.peer_mut(at)?;
        let call = peer.driven.last_call();
        let settled = std::mem::replace(&mut peer.driven.settles, kept)
            .unwrap_or_default()
            .into_iter()
            .find(|settled| settled.call == call);
        if let (Some(settled), Tear::Whole) = (settled, tear)
            && let Some(page) = self.blocks.get(block).map(|made| made.page)
            && let Some((key, typed)) = self.typed(at, block)
            && self
                .pages
                .get(page)
                .and_then(|made| made.views.get(at)?.as_ref())
                .is_some()
        {
            let stale = self.paged(at, page, settled.published).is_some_and(|rows| {
                rows.iter()
                    .find_map(|row| keyed(row, &key))
                    .is_none_or(|row| {
                        row.get("text").and_then(Value::as_str) != Some(typed.as_str())
                    })
            });
            if stale {
                self.failed.push((
                    "landed",
                    format!(
                        "device {at}'s keystroke a failed cut held across its reopen answered while its view showed the text before it (docs/spec/storage/end.md, Watches)"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Device `at` relaunched where an [`Act::Uncut`]'s failed sync left its store ended.
    fn uncut_end(&mut self, at: usize) -> Result<(), String> {
        if self.world.peer(at).is_ok_and(|peer| peer.driven.ended) {
            self.act(&Act::Relaunch { at })?;
        }
        Ok(())
    }

    /// What device `at`'s view of `page` last answered to `pages:get`.
    fn shown(&self, at: usize, page: usize) -> Option<Value> {
        let view = self.pages.get(page)?.views.get(at)?.as_ref()?;
        match self.answer(at, view.get)? {
            CoreAnswer::Returned { value } => Value::decode(value).ok(),
            _ => None,
        }
    }

    /// The blocks device `at`'s view of `page` lists, every level and every page it loaded in
    /// order: `None` until its first page answered.
    fn paged(&self, at: usize, page: usize, upto: usize) -> Option<Vec<Value>> {
        self.answered_page(
            at,
            self.pages.get(page)?.views.get(at)?.as_ref()?.blocks,
            upto,
        )?;
        Some(
            self.levels(at, page, upto)?
                .into_iter()
                .flat_map(|level| level.rows)
                .collect(),
        )
    }

    /// Each level device `at`'s view of `page` reads, as its core had released them after its
    /// first `upto` publications: a level still loading a page lists the prefix it loaded
    /// (docs/spec/queries.yaml, Paged), and is whole once every page answered and
    /// the last answered that none follow.
    fn levels(&self, at: usize, page: usize, upto: usize) -> Option<Vec<Level>> {
        let view = self.pages.get(page)?.views.get(at)?.as_ref()?;
        let mut levels = Vec::with_capacity(view.levels.len());
        for (parent, pages) in &view.levels {
            let (mut rows, mut answered, mut done) = (Vec::new(), true, false);
            for watch in pages {
                let page = self.answered_page(at, *watch, upto);
                answered &= page.is_some();
                done = page.as_ref().is_some_and(|(_, next)| next.is_none());
                rows.extend(page.map_or_default(|(rows, _)| rows));
            }
            let whole = answered && done;
            levels.push(Level {
                parent: parent.clone(),
                rows,
                whole,
            });
        }
        Some(levels)
    }

    /// Whether device `at`'s store stands in the account its second tab signed in to, another
    /// than its device's: a replicated mutation its device's provider makes waits for that
    /// account (docs/spec/runtime/kernel.yaml, Gated).
    fn ousted(&self, at: usize) -> bool {
        self.tabs[at].is_some_and(|tab| tab.other)
    }

    /// Whether device `at`'s call of `name` is refused: its second tab's account holds the store,
    /// no deployment can accept its own, and nothing lays the call
    /// (docs/spec/runtime/kernel.yaml, Admitted).
    fn stranded(&self, at: usize, name: &str) -> bool {
        self.ousted(at)
            && self.own(at)
            && !laid(name)
            && self.replication.get(at) != Some(&Replication::Started)
    }

    /// Whether device `at`'s own views load as the stated limit: its second tab, signed in to
    /// another account, holds the session, and its own client says so (`paused` `account`), never
    /// on the tab alone (docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml,
    /// Paused).
    fn turned(&self, at: usize) -> bool {
        self.ousted(at)
            && self
                .world
                .peer(at)
                .is_ok_and(|peer| peer.driven.accounts.get(&peer.provider) == Some(&true))
    }

    /// The reactions to or visits of `id` still waiting for a provider naming their account
    /// (docs/spec/runtime/kernel.yaml, Gated).
    fn waiting(&self, id: &str) -> u32 {
        let waits = self.pending.iter().filter(|pending| {
            matches!(pending.excuse, Excuse::Account | Excuse::Closed(_))
                && matches!(&pending.then, Then::Reacted { comment: of } | Then::Visited { page: of, .. } if of == id)
        });
        u32::try_from(waits.count()).unwrap_or(u32::MAX)
    }

    /// A leave or an expel device `at`'s outbox holds as its process goes lands though no caller
    /// hears it (docs/spec/storage/outbox.md, Live).
    fn departing(&mut self, at: usize) {
        if !self.queued(at, &|path, _| path == "members:remove") {
            return;
        }
        let blocks = self.blocks.len();
        for pending in self.pending.iter().filter(|pending| pending.at == at) {
            match &pending.then {
                Then::Left => {
                    if let (Some(inside), Some(quit)) =
                        (self.inside.get_mut(at), self.quit.get_mut(at))
                    {
                        *quit = inside.take();
                    }
                }
                Then::Expelled { at: removed, space } => {
                    if let Some(inside) = self.inside.get_mut(*removed) {
                        *inside = None;
                    }
                    if let Some(expelled) = self.removed.get_mut(*removed) {
                        let space = space.clone();
                        *expelled = Some(Expelled { space, blocks });
                    }
                }
                _ => {}
            }
        }
    }

    /// Takes the forwards device `at`'s core handed off since it was last asked into
    /// [`Self::forwards`], before that core goes (docs/spec/storage/outbox.md, Parked).
    fn hand(&mut self, at: usize) -> Result<(), String> {
        let handed = self.world.peer_mut(at)?.driven.core.handed();
        self.forwards.extend(handed);
        Ok(())
    }

    /// The reactions or visits that stand at the end, by the id they count: each pending as its
    /// device's process went ([`Self::stood`]) or still unanswered, whose exact laid call is still
    /// in its device's outbox, gated and waiting (docs/spec/runtime/kernel.yaml, Gated) for an
    /// account no live provider of that device names, or one its store does not stand in while a
    /// second tab's account holds the session ([`Self::turned`]; kernel.yaml, Admitted), or whose
    /// own forward the deployment refused (docs/spec/mutations/revisions.yaml, Called) or is
    /// still filed under a partition its store has left, not yet run by the deployment
    /// (docs/spec/patterns.yaml, Subject), or that waits behind a root its device
    /// cannot finish ([`Self::trailing`]). [`Self::waiting`]'s calls are not counted again.
    fn standing(&mut self) -> Result<BTreeMap<String, u32>, String> {
        for at in 0..DEVICES {
            self.hand(at)?;
        }
        let refused: BTreeSet<String> = self
            .world
            .socket
            .refused()?
            .iter()
            .filter_map(|forward| forward["mutation"].as_str().map(str::to_owned))
            .collect();
        let ran = self.world.socket.forwarded()?;
        let mut trailing = [false; DEVICES];
        for (at, trails) in trailing.iter_mut().enumerate() {
            *trails = self.trailing(at)?;
        }
        let mut standing = BTreeMap::new();
        let unanswered = self.pending.iter().filter_map(|pending| {
            let (Then::Reacted { comment: of } | Then::Visited { page: of, .. }) = &pending.then
            else {
                return None;
            };
            let laid = pending.mutation.as_ref()?;
            let excused = matches!(pending.excuse, Excuse::Account | Excuse::Closed(_));
            (!excused && !self.stood.contains_key(laid)).then_some((laid, pending.at, of))
        });
        let stood = self.stood.iter();
        let stood = stood.map(|(laid, stood)| (laid, stood.at, &stood.of));
        for (laid, at, of) in stood.chain(unanswered) {
            let stands = (self.turned(at).then(|| self.tabs[at]?.account))
                .flatten()
                .map(|user| format!("session-{user}"));
            let held = if let Some(forward) = self.forwards.get(laid) {
                refused.contains(forward)
                    || self.kept_left(at, laid)?.is_some() && !ran.iter().any(|ran| ran == forward)
            } else {
                let core = &self.world.peer(at)?.driven.core;
                let laid = core.outbox_call(laid).map_err(|error| error.to_string())?;
                matches!(laid, Some(storage::outbox::Queued { gated: Some(Some(account)), .. })
                    if !core.named_accounts().contains(&account)
                        || stands.is_some_and(|stands| account.1 != stands))
            };
            if held
                || trailing.get(at).copied().unwrap_or(false) && {
                    let core = &self.world.peer(at)?.driven.core;
                    let filed = self
                        .forwards
                        .get(laid)
                        .map_or(laid.as_str(), String::as_str);
                    core.outbox_call(filed)
                        .map_err(|error| error.to_string())?
                        .is_some()
                }
            {
                *standing.entry(of.clone()).or_default() += 1;
            }
        }
        Ok(standing)
    }

    /// Whether device `at`'s view of `page` shows the page.
    fn shows(&self, at: usize, page: usize) -> bool {
        matches!(
            self.shown(at, page),
            Some(Value::Object(ref shown)) if shown.get("page").is_some_and(|page| *page != Value::Null)
        )
    }

    /// The block `key` as device `at`'s view of its page lists it.
    fn listed(&self, at: usize, block: usize) -> Option<Object> {
        let made = self.blocks.get(block)?;
        let rows = self.paged(at, made.page, usize::MAX)?;
        rows.iter().find_map(|row| keyed(row, &made.key)).cloned()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one world: each action is its own arm"
    )]
    fn act(&mut self, act: &Act) -> Result<(), String> {
        self.delivered();
        let space = self.space.clone();
        let met = match *act {
            Act::Network { at, online: false } => Some((at, "offline")),
            Act::Reconnect { at } => Some((at, "reconnect")),
            Act::Stall { at } => Some((at, "stall")),
            Act::Reauth { at, .. } => Some((at, "reauth")),
            Act::Relaunch { at } | Act::Unread { at, .. } | Act::Reshut { at, .. } => {
                Some((at, "relaunch"))
            }
            Act::Unslot { at } => Some((at, "unslotted")),
            Act::Empty { at } => Some((at, "emptied")),
            Act::Corrupt { at } | Act::Rot { at, .. } => Some((at, "corrupt")),
            Act::Unsync { at } | Act::Unflush { at, .. } | Act::Uncut { at, .. } => {
                Some((at, "unsynced"))
            }
            Act::Expire { at } => Some((at, "expired")),
            Act::Signout { at, .. } => Some((at, "signout")),
            Act::Backup { at } => Some((at, "backup")),
            Act::Rewind { at, .. } => Some((at, "rewound")),
            Act::Crash { at } => Some((at, "crash")),
            Act::Refuse { at, refused: true } => Some((at, "refused")),
            Act::Withhold { at, .. } | Act::Late { at } => Some((at, "withheld")),
            Act::Stop { at } => Some((at, "stopped")),
            _ => None,
        };
        if let Some((at, event)) = met {
            // Each of these may change what the device holds with no input counted.
            if !matches!(
                event,
                "offline" | "reconnect" | "stall" | "reauth" | "withheld" | "stopped" | "relaunch"
            ) {
                self.went.retain(|went| went.at != at);
            }
            if matches!(event, "emptied" | "corrupt") {
                self.strand(at)?;
                let made = (self.spaces.iter())
                    .filter(|(_, by)| **by == at)
                    .map(|(space, _)| space.as_str());
                let listed = (self.pages.iter())
                    .flat_map(|page| [page.id.as_str(), page.space.as_str()])
                    .flatten();
                self.taken
                    .extend(made.chain(listed).map(|row| (at, row.to_owned())));
            }
            self.met(at, event);
            // A sign-in moves the token on the open socket, which loses no answer.
            if !matches!(event, "withheld" | "reauth" | "expired")
                && let Some(peer) = self.world.peers.get_mut(at)
            {
                peer.withheld.clear();
            }
        }
        if let Act::Retype { block, .. }
        | Act::Clear { block, .. }
        | Act::Break { block, .. }
        | Act::Split { block, .. }
        | Act::Remove { block, .. } = *act
        {
            self.typed.retain(|(_, typed, ..)| *typed != block);
            self.edited.retain(|(_, edited, _)| *edited != block);
            self.closed.retain(|(_, closed, ..)| *closed != block);
            self.outboxes.drop_block(block);
        }
        match *act {
            Act::Page {
                at,
                into: Placed::Foreign,
            } => {
                let Some(space) = self.foreign(at)? else {
                    self.untaken(act, "no foreign space to name");
                    return Ok(());
                };
                self.call(
                    at,
                    "pages:create",
                    &object(&[
                        ("space", space),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("title", Value::String(String::new())),
                    ]),
                    false,
                    Then::Foreign,
                )?;
            }
            Act::Page {
                at,
                into: Placed::Foreigners,
            } => {
                let (Some(space), Some(other)) = (self.foreign(at)?, self.foreign(at)?) else {
                    self.untaken(act, "no foreign space to name");
                    return Ok(());
                };
                let parent = self
                    .world
                    .socket
                    .rows("pages")?
                    .into_iter()
                    .find(|page| page["space"].as_str() == other.as_str())
                    .and_then(|page| page["_id"].as_str().map(|id| Value::String(id.to_owned())));
                let Some(parent) = parent.filter(|_| space != other) else {
                    self.untaken(act, "no page of a second foreign space to name");
                    return Ok(());
                };
                if let Value::String(id) = &parent {
                    self.world.socket.unlook(&[id])?;
                }
                self.call(
                    at,
                    "pages:create",
                    &object(&[
                        ("space", space),
                        ("parent", parent),
                        ("after", Value::Null),
                        ("title", Value::String(String::new())),
                    ]),
                    false,
                    Then::Foreign,
                )?;
            }
            Act::Page {
                at,
                into: Placed::Joined,
            } => {
                let Some(joined) = self.inside.get(at).cloned().flatten() else {
                    self.untaken(act, "its device is in no space it joined");
                    return Ok(());
                };
                self.call(
                    at,
                    "pages:create",
                    &object(&[
                        ("space", joined.clone()),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("title", Value::String(String::new())),
                    ]),
                    false,
                    Then::Page {
                        view: true,
                        space: joined,
                        alone: None,
                    },
                )?;
            }
            Act::Page {
                at,
                into: Placed::Room,
            }
            | Act::Draft { at } => {
                self.call(
                    at,
                    "pages:create",
                    &object(&[
                        ("space", space.clone()),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("title", Value::String(String::new())),
                    ]),
                    false,
                    Then::Page {
                        view: matches!(act, Act::Page { .. }),
                        space,
                        alone: None,
                    },
                )?;
            }
            Act::Comment { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                let landed = self.world.peer(at)?.driven.landed;
                let excused = self.trashed(page);
                let Some(comment) = self.rendered(
                    at,
                    landed,
                    "comments:create",
                    &object(&[
                        ("space", self.place(page)),
                        ("page", id),
                        ("body", Value::String("c".to_owned())),
                    ]),
                    excused,
                    Then::Commented,
                )?
                else {
                    // The box types on once its create returned.
                    return Ok(());
                };
                for typed in 2..=1 + BURST {
                    self.rendered(
                        at,
                        landed,
                        "comments:edit",
                        &object(&[
                            ("id", comment.clone()),
                            ("body", Value::String("c".repeat(typed))),
                        ]),
                        excused,
                        Then::Commented,
                    )?;
                }
            }
            Act::Remark { at, page } => {
                let thread = self.pages[page].views[at]
                    .as_ref()
                    .and_then(|view| view.thread.as_ref())
                    .map(|thread| thread.watch);
                let Some(watch) = thread else {
                    self.thread(at, page)?;
                    return Ok(());
                };
                let Some((comment, body)) = self.remarkable(at, watch) else {
                    self.untaken(act, "its comments list none of its account");
                    return Ok(());
                };
                let body = format!("{body}c");
                self.call(
                    at,
                    "comments:edit",
                    &object(&[
                        ("id", Value::String(comment.clone())),
                        ("body", Value::String(body.clone())),
                    ]),
                    self.trashed(page),
                    Then::Remarked {
                        page,
                        comment,
                        body,
                    },
                )?;
            }
            Act::Sample { at } => {
                let Some((page, blocks)) = self.samples.pop() else {
                    self.untaken(act, "no sample left");
                    return Ok(());
                };
                let made = self.pages.len();
                self.pages.push(page);
                let first = self.blocks.len();
                let held = self.world.socket.rows("blocks")?;
                let parent = |key: &str| {
                    let row = held.iter().find(|row| row["key"] == key)?;
                    let above = held.iter().find(|above| above["_id"] == row["parent"])?;
                    let above = above["key"].as_str()?;
                    Some(first + blocks.iter().position(|(key, ..)| key == above)?)
                };
                let under: Vec<Option<usize>> =
                    blocks.iter().map(|(key, ..)| parent(key)).collect();
                for ((key, text, row), under) in blocks.into_iter().zip(under) {
                    self.blocks.push(Block {
                        under,
                        page: made,
                        key,
                        text: std::array::from_fn(|_| text.clone()),
                        removed: Removal::Kept,
                        from: None,
                        made: None,
                        pasted: false,
                        row: Some(row),
                    });
                }
                self.view(at, made, false)?;
            }
            Act::Space { at } => {
                self.call(
                    at,
                    "spaces:create",
                    &object(&[
                        ("kind", Value::String("private".to_owned())),
                        ("name", Value::String(format!("Own {at}"))),
                    ]),
                    false,
                    Then::Space,
                )?;
                // The demo's host sends each frame as its core asks for it, and its screen
                // watches the new space at once.
                self.serve(at)?;
            }
            Act::Role { at, viewer } => {
                // The sheet offers the co-member the role they do not hold, to an owner alone.
                let Some((id, held)) = self
                    .listed_member(at, self.co(at))
                    .filter(|_| self.owner(at))
                else {
                    self.untaken(act, "its sheet offers no role change");
                    return Ok(());
                };
                let role = match (held.as_str(), viewer) {
                    ("editor", true) => "viewer",
                    ("editor", false) => "owner",
                    (_, false) => "editor",
                    (_, true) => {
                        self.untaken(act, "its sheet lists the co-member no editor");
                        return Ok(());
                    }
                };
                if let (true, Some(account)) = (role == "viewer", self.user(self.co(at))) {
                    self.viewers.insert(account);
                }
                self.call(
                    at,
                    "members:update",
                    &object(&[("id", id), ("role", Value::String(role.to_owned()))]),
                    false,
                    Then::Role { role },
                )?;
            }
            Act::Invite { at, sealed } => match self.shared.get(at).cloned().flatten() {
                Some((space, _)) => self.invite(at, space)?,
                None => self.call(
                    at,
                    "spaces:create",
                    &object(&[
                        (
                            "kind",
                            Value::String(if sealed { "private" } else { "shared" }.to_owned()),
                        ),
                        ("name", Value::String(format!("Shared {at}"))),
                    ]),
                    false,
                    Then::Shared { sealed },
                )?,
            },
            Act::Join { at } => {
                let Some(index) = self.links.iter().rposition(|(to, _)| *to == at) else {
                    self.untaken(act, "no invite link reached its device");
                    return Ok(());
                };
                let (_, link) = self.links.remove(index);
                self.call(
                    at,
                    "_embedded/keys:unlock",
                    &object(&[("value", Value::String(link))]),
                    false,
                    Then::Unlocked,
                )?;
            }
            Act::Leave { at } => {
                let Some(joined) = self.inside.get(at).cloned().flatten() else {
                    self.untaken(act, "its device joined no space");
                    return Ok(());
                };
                let Some(id) = self.membership(at, &joined)? else {
                    self.untaken(act, "its device holds no membership row");
                    return Ok(());
                };
                self.call(
                    at,
                    "members:remove",
                    &object(&[("id", id)]),
                    false,
                    Then::Left,
                )?;
            }
            Act::Expel { at, named } => {
                // The co-member is inside the space `at` shared, the only one it is sent links to.
                let other = self.co(at);
                let Some(space) = self.inside.get(other).cloned().flatten() else {
                    self.untaken(act, "its co-member joined no space");
                    return Ok(());
                };
                let Some(id) = self.sheeted(at, other, &space, named)? else {
                    self.untaken(act, "its sheet lists no co-member");
                    return Ok(());
                };
                self.call(
                    at,
                    "members:remove",
                    &object(&[("id", id)]),
                    false,
                    Then::Expelled { at: other, space },
                )?;
            }
            Act::Intrude { at } => {
                let Some(space) = self
                    .removed
                    .get(at)
                    .and_then(Option::as_ref)
                    .map(|expelled| expelled.space.clone())
                else {
                    self.untaken(act, "its device was removed from no space");
                    return Ok(());
                };
                self.call(
                    at,
                    "pages:create",
                    &object(&[
                        ("space", space),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("title", Value::String(String::new())),
                    ]),
                    false,
                    Then::Intruded,
                )?;
            }
            Act::Open { at, page, split } => self.view(at, page, split)?,
            Act::Close { at, page } => self.unview(at, page)?,
            Act::Title { at, page } => {
                let Some((id, base)) = self.named(at, page).and_then(|id| {
                    let base = self.pages.get(page)?.title.get(at)?.clone();
                    Some((id, base))
                }) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                let typed = format!("{base}t");
                self.call(
                    at,
                    "pages:editTitle",
                    &object(&[
                        ("space", self.place(page)),
                        ("id", id),
                        ("title", Value::String(typed.clone())),
                        ("base", Value::String(base)),
                    ]),
                    self.trashed(page),
                    Then::Title { page, typed },
                )?;
            }
            Act::Trash { at, page } => {
                let Some(id) = self
                    .named(at, page)
                    .filter(|_| self.pages.get(page).is_some_and(|made| made.seen[at]))
                else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                let excused = self.trashed(page);
                self.call(
                    at,
                    "pages:trash",
                    &object(&[("id", id)]),
                    excused,
                    Then::Trash { page },
                )?;
            }
            Act::Restore { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                self.call(
                    at,
                    "pages:restore",
                    &object(&[("id", id)]),
                    true,
                    Then::Restore { page },
                )?;
            }
            Act::Purge { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                self.call(
                    at,
                    "pages:purge",
                    &object(&[("id", id)]),
                    true,
                    Then::Purge { page },
                )?;
            }
            Act::Elapse => self.world.socket.elapse()?,
            Act::Rotate => {
                for row in self.world.socket.rows("blocks")? {
                    let ids = row["table"].as_array().into_iter().flatten();
                    self.reminted
                        .extend(ids.filter_map(|row| row["_id"].as_str().map(str::to_owned)));
                }
                self.world.socket.rotate()?;
                self.rotated = true;
                for made in self
                    .blocks
                    .iter_mut()
                    .flat_map(|block| block.made.iter_mut().chain(block.removed.made_mut()))
                {
                    made.emptied = true;
                }
            }
            Act::Fail { dismissal: true } => {
                self.world.socket.fail(Some("rev:dismiss"))?;
                self.handler = Handler::Undismissed;
            }
            Act::Fail { dismissal: false } => {
                self.world.socket.fail(Some(TYPED))?;
                self.handler = Handler::Failed;
                for pending in &self.pending {
                    if let Then::Typed {
                        block,
                        typed,
                        saved,
                    } = &pending.then
                        && typed.contains('z')
                    {
                        self.closed.push((
                            pending.at,
                            *block,
                            pending.signed.waits(),
                            Ledger::edit(typed),
                            *saved,
                        ));
                    }
                }
                self.closed.extend(
                    std::mem::take(&mut self.typed)
                        .into_iter()
                        .map(|(at, block, typed, saved)| (at, block, None, typed, saved)),
                );
            }
            Act::Mend => {
                self.world.socket.fail(None)?;
                self.handler = Handler::Sound;
            }
            Act::Lag => {
                self.world.socket.hold()?;
                self.scheduler = Scheduler::Lagged;
            }
            Act::Launch => self.launch()?,
            Act::Unmark { at } => {
                let peer = self.world.peer_mut(at)?;
                peer.unmarked += 1;
            }
            Act::Stop { at } => self.stop(at)?,
            Act::Start { at } => self.start(at)?,
            Act::Trashes { at, open } => self.trashes(at, open)?,
            Act::Hold { at, held } => self.world.hold_uploads(at, held)?,
            Act::Dismiss { at } => {
                let Some((rev, place)) = self
                    .unsaved_shown(at)
                    .and_then(|shown| shown.into_iter().next())
                else {
                    self.untaken(act, "its Not saved list shows no refusal");
                    return Ok(());
                };
                let beneath = self
                    .world
                    .peer(at)?
                    .driven
                    .core
                    .refused_all()
                    .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?
                    .iter()
                    .filter(|revision| place_of(revision) == place)
                    .filter_map(|revision| Some(revision.get("revId")?.as_str()?.to_owned()))
                    .collect();
                self.places[at].insert(place);
                self.call(
                    at,
                    "rev:dismiss",
                    &object(&[("revId", Value::String(rev.clone()))]),
                    false,
                    Then::Asked {
                        rev: rev.clone(),
                        asked: Asked::Dismissed { beneath },
                    },
                )?;
                // A device's own write reads back at once, online and offline
                // (docs/spec/patterns.yaml, Settled), and a dismiss held behind a waiting
                // call has not run yet (docs/spec/runtime/kernel.yaml, Loaded).
                let held = self.pending.iter().any(|pending| {
                    pending.at == at
                        && matches!(&pending.then, Then::Asked { rev: asked, .. } if *asked == rev)
                });
                if !held
                    && self
                        .unsaved_shown(at)
                        .is_none_or(|shown| shown.iter().any(|(id, _)| *id == rev))
                {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at}'s Not saved list still shows the refusal it dismissed\n  revision {rev}"
                        ),
                    ));
                }
            }
            Act::Unrefuse { at } => {
                let Some((row, rev, mutation)) = self.unrefusable(at)? else {
                    self.untaken(act, "its device keeps no refusal of a page row");
                    return Ok(());
                };
                self.call(
                    at,
                    "rev:remove",
                    &object(&[
                        ("id", Value::String(row.clone())),
                        ("revId", Value::String(rev.clone())),
                    ]),
                    false,
                    Then::Asked {
                        rev,
                        asked: Asked::Removed { row, mutation },
                    },
                )?;
            }
            Act::Search { at, page } => {
                let Some(query) = self
                    .pages
                    .get(page)
                    .and_then(|made| made.title.get(at))
                    .filter(|title| !title.is_empty())
                    .cloned()
                else {
                    self.untaken(act, "its device knows no title of the page");
                    return Ok(());
                };
                let ranked = self.ranker(at)?;
                self.search(at, query, ranked)?;
            }
            Act::Impersonate { at } => {
                let seat = self.world.peer(at)?.session;
                let other = self.world.peer(1 - at)?.user;
                self.world
                    .socket
                    .impersonate(seat, &format!("session-{other}"))?;
            }
            Act::Remint { at } => {
                let peer = self.world.peer_mut(at)?;
                peer.driven.core.remint();
            }
            Act::Block {
                at,
                page,
                forged,
                sealed,
                miswritten,
            } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                if forged {
                    let Value::String(of) = &id else {
                        return Ok(());
                    };
                    let mut smuggled = [0x5a; 16];
                    smuggled[..8].copy_from_slice(
                        &u64::try_from(self.keys).unwrap_or_default().to_be_bytes(),
                    );
                    let peer = self.world.peer_mut(at)?;
                    if sealed {
                        peer.driven.core.smuggle(smuggled);
                    } else {
                        peer.driven.core.forge(of);
                    }
                    let key = self.key();
                    self.call(
                        at,
                        "blocks:insert",
                        &self.paragraph(page, id, &key, String::new()),
                        self.trashed(page),
                        Then::Forged {
                            page,
                            key,
                            held: false,
                        },
                    )?;
                    return Ok(());
                }
                if miswritten {
                    let peer = self.world.peer_mut(at)?;
                    peer.driven.core.miswrite();
                }
                let key = self.key();
                self.call(
                    at,
                    "blocks:insert",
                    &self.paragraph(page, id, &key, String::new()),
                    self.trashed(page),
                    if miswritten {
                        Then::Forged {
                            page,
                            key,
                            held: true,
                        }
                    } else {
                        Then::Block {
                            page,
                            key,
                            text: String::new(),
                            from: None,
                            pasted: false,
                        }
                    },
                )?;
            }
            Act::Tab {
                at,
                page,
                visit,
                other,
            } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                let co = self.world.peer(self.co(at))?.user;
                let account = if other { Some(co) } else { self.account(at) };
                let token = other.then(|| super::token(co));
                let peer = self.world.peer_mut(at)?;
                let arrive = peer.driven.next_call();
                peer.driven.drive(vec![CoreInput::Arrive {
                    call: arrive,
                    hosted: true,
                }])?;
                // docs/spec/storage/durability.md, Marker: the arrival's answer goes out once the
                // marker write its device's core asked before it is done, which its host performs.
                let answer = loop {
                    let peer = self.world.peer_mut(at)?;
                    if let Some(answer) = peer.driven.settled(arrive) {
                        break Some(answer);
                    }
                    if !self.serve(at)? {
                        break None;
                    }
                };
                let Some(CoreAnswer::Provider { provider }) = answer else {
                    return Err(format!("device {at}: arrive numbered no provider"));
                };
                let peer = self.world.peer_mut(at)?;
                signin(&mut peer.driven, provider, Vec::new(), true)?;
                if let Some(token) = token {
                    peer.tab = Some((provider, token));
                }
                let first = std::mem::replace(&mut peer.provider, provider);
                let before = self.pending.len();
                let key = self.key();
                let made = if visit {
                    self.visit(act, at, page)
                } else {
                    self.call(
                        at,
                        "blocks:insert",
                        &self.paragraph(page, id, &key, String::new()),
                        self.trashed(page),
                        Then::Block {
                            page,
                            key,
                            text: String::new(),
                            from: None,
                            pasted: false,
                        },
                    )
                };
                self.world.peer_mut(at)?.provider = first;
                made?;
                if let Some(pending) = self.pending.get_mut(before) {
                    if other {
                        pending.excuse = Excuse::Account;
                    }
                    pending.tabbed = true;
                }
                let watches = self.tabbed(at, page, provider)?;
                self.tabs[at] = Some(Tab {
                    provider,
                    other,
                    account,
                    watches,
                });
            }
            Act::Again { at, page } => {
                let Some(Tab {
                    provider, other, ..
                }) = self.tabs[at]
                else {
                    self.untaken(act, "its device has no second tab open");
                    return Ok(());
                };
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                let first = std::mem::replace(&mut self.world.peer_mut(at)?.provider, provider);
                let before = self.pending.len();
                let key = self.key();
                let made = self.call(
                    at,
                    "blocks:insert",
                    &object(&[
                        ("space", self.place(page)),
                        ("page", id),
                        ("parent", Value::Null),
                        ("after", Value::Null),
                        ("key", Value::String(key.clone())),
                        ("type", Value::String("paragraph".to_owned())),
                        ("props", object(&[])),
                        ("text", Value::String(String::new())),
                    ]),
                    self.trashed(page),
                    Then::Block {
                        page,
                        key,
                        text: String::new(),
                        from: None,
                        pasted: false,
                    },
                );
                self.world.peer_mut(at)?.provider = first;
                made?;
                if let Some(pending) = self.pending.get_mut(before) {
                    if other {
                        pending.excuse = Excuse::Account;
                    }
                    pending.tabbed = true;
                }
            }
            Act::Retire { at, late } => {
                let Some(Tab {
                    provider,
                    other,
                    watches,
                    ..
                }) = self.tabs[at].take()
                else {
                    self.untaken(act, "its device has no second tab open");
                    return Ok(());
                };
                // A retire before the tab's token named anyone ends each call it made unread
                // `signedOut`, kept as a revision with its tab gone; each other keeps the account
                // it was made as (docs/spec/runtime/kernel.yaml, Gated).
                let unnamed = self.end_unread(at, (true, false));
                let co = self.world.peer(self.co(at))?.user;
                for pending in self
                    .pending
                    .iter_mut()
                    .filter(|pending| pending.at == at && pending.tabbed)
                {
                    pending.tabbed = false;
                    if unnamed.contains(&pending.call) {
                        continue;
                    }
                    pending.excuse = if other {
                        Excuse::Closed(co)
                    } else {
                        pending.retired = true;
                        Excuse::Either(vec![(ACCOUNT, "docs/spec/runtime/kernel.yaml, Gated")])
                    };
                }
                let peer = self.world.peer_mut(at)?;
                peer.tab = None;
                if late {
                    peer.unanswered.get_or_insert_with(Vec::new);
                }
                let mut closed: Vec<CoreInput> = (watches..watches + TAB_WATCHES)
                    .map(|watch| CoreInput::Unwatch { watch })
                    .collect();
                closed.push(CoreInput::Retire { provider });
                peer.driven.drive(closed)?;
            }
            Act::Paste { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                if let Some(made) = self.pages.get_mut(page) {
                    made.pasted = true;
                }
                for line in 0..PASTED {
                    let key = self.key();
                    self.call(
                        at,
                        "blocks:insert",
                        &self.paragraph(page, id.clone(), &key, format!("line {line}")),
                        self.trashed(page),
                        Then::Block {
                            page,
                            key,
                            text: format!("line {line}"),
                            from: None,
                            pasted: true,
                        },
                    )?;
                }
            }
            Act::Type { at, block } | Act::Retype { at, block } | Act::Clear { at, block } => {
                let Some((key, base)) = self.typed(at, block) else {
                    self.untaken(act, "its device shows no such block");
                    return Ok(());
                };
                let typed = match act {
                    Act::Type { .. } if block % 2 == 1 => format!("{base}{}", "z".repeat(POURED)),
                    Act::Type { .. } => format!("{base}z"),
                    Act::Retype { .. } if base.starts_with('y') => "z".to_owned(),
                    Act::Retype { .. } => "y".to_owned(),
                    _ => String::new(),
                };
                let excused = self.away(block);
                self.call(
                    at,
                    TYPED,
                    &object(&[
                        (
                            "space",
                            self.place(self.blocks.get(block).map_or(0, |made| made.page)),
                        ),
                        ("block", Value::String(key)),
                        ("text", Value::String(typed.clone())),
                        ("base", Value::String(base)),
                    ]),
                    excused,
                    Then::Typed {
                        block,
                        typed,
                        saved: self.saved(block),
                    },
                )?;
            }
            Act::Cell { at, block } => {
                let Some((key, rows)) = self.table(at, block) else {
                    self.untaken(act, "its device shows no table in that block");
                    return Ok(());
                };
                let edit = *self.edits.entry(block).or_default();
                let place = edit % rows.len().max(1);
                let Some((row, cells)) = rows.get(place) else {
                    self.untaken(act, "its table holds no row");
                    return Ok(());
                };
                let column = edit % cells.len().max(1);
                let text = format!("{at}.{edit}");
                *self.edits.entry(block).or_default() += 1;
                let excused = self.away(block);
                self.call(
                    at,
                    "blocks:cell",
                    &object(&[
                        (
                            "space",
                            self.place(self.blocks.get(block).map_or(0, |made| made.page)),
                        ),
                        ("block", Value::String(key)),
                        ("row", Value::String(row.clone())),
                        #[expect(
                            clippy::cast_precision_loss,
                            reason = "a column is a small index"
                        )]
                        ("column", Value::Float64(column as f64)),
                        ("text", Value::String(text.clone())),
                    ]),
                    excused,
                    Then::Celled {
                        block,
                        row: (place, row.clone()),
                        column,
                        text,
                    },
                )?;
            }
            Act::Pry {
                at,
                page,
                shown,
                forge,
            } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                if self.sealing(page) {
                    self.untaken(
                        act,
                        "its page's space seals the text the forge is marked in",
                    );
                    return Ok(());
                }
                let named = if shown {
                    (0..self.blocks.len()).find_map(|of| {
                        let (key, text) = self
                            .shown_text(at, of)
                            .filter(|(_, text)| !text.is_empty())?;
                        let Some(Value::String(row)) = &self.blocks.get(of)?.row else {
                            return None;
                        };
                        Some((key, row.clone(), text))
                    })
                } else {
                    let held = self.world.socket.rows("blocks")?;
                    (0..self.blocks.len())
                        .filter(|&of| self.pryable(at, of))
                        .find_map(|of| {
                            let key = &self.blocks.get(of)?.key;
                            let row = held.iter().find(|row| row["key"].as_str() == Some(key))?;
                            let text = row["text"].as_str().filter(|text| !text.is_empty())?;
                            Some((
                                key.clone(),
                                row["_id"].as_str()?.to_owned(),
                                text.to_owned(),
                            ))
                        })
                };
                if shown && named.is_none() {
                    self.untaken(act, "its device names no block of some text it lists");
                    return Ok(());
                }
                let key = self.key();
                let marked = format!("pry {key}");
                if let Some((_, id, _)) = &named {
                    remote::ARGUED.with_borrow_mut(|argued| {
                        argued.push(remote::Argued {
                            marked: marked.clone(),
                            table: "blocks".to_owned(),
                            row_id: id.clone(),
                            field: "text".to_owned(),
                            argument: "text".to_owned(),
                            form: match forge {
                                Forge::Held => remote::Forged::Held,
                                Forge::Astray => remote::Forged::Astray,
                            },
                        });
                    });
                }
                self.call(
                    at,
                    "blocks:insert",
                    &self.paragraph(page, id, &key, marked),
                    self.trashed(page),
                    Then::Pried {
                        page,
                        key,
                        named: named.map(|(of, _, text)| (of, text)),
                        shown,
                        forge,
                    },
                )?;
            }
            Act::Edit { at, block, same } => {
                let (Some((key, base)), Some(listed)) =
                    (self.shown_text(at, block), self.listed(at, block))
                else {
                    self.untaken(act, "its device shows no such block");
                    return Ok(());
                };
                let marks = match listed.get("content") {
                    Some(Value::Object(content)) => content.get("marks").cloned(),
                    _ => None,
                };
                let letter = if same {
                    None
                } else {
                    self.letters += 1;
                    char::from_u32(0x100 + (self.letters - 1) % 0x80)
                };
                if let Some(made) = self.blocks.get(block) {
                    *self.saves.entry(made.page).or_default() += 1;
                }
                if same {
                    self.resaved.insert((key.clone(), base.clone()));
                }
                // docs/spec/mutations/online.yaml, Woken: an edit still waiting on the deployment is
                // not on screen, and a whole value made meanwhile replaces it, as Convex's would.
                let over = self
                    .pending
                    .iter()
                    .filter(|pending| pending.at == at)
                    .filter_map(|pending| match pending.then {
                        Then::Edited {
                            block: of, letter, ..
                        } if of == block => letter.filter(|&letter| !base.contains(letter)),
                        _ => None,
                    })
                    .collect();
                let excused = self.away(block);
                self.call(
                    at,
                    "blocks:edit",
                    &object(&[
                        (
                            "space",
                            self.place(self.blocks.get(block).map_or(0, |made| made.page)),
                        ),
                        ("block", Value::String(key)),
                        (
                            "content",
                            object(&[
                                ("text", Value::String(base.chars().chain(letter).collect())),
                                ("marks", marks.unwrap_or_else(|| Value::Array(Vec::new()))),
                            ]),
                        ),
                    ]),
                    excused,
                    Then::Edited {
                        block,
                        letter,
                        over,
                    },
                )?;
            }
            Act::Mark { at, block, paint } => {
                let Some((key, base)) = self.shown_text(at, block) else {
                    self.untaken(act, "its device shows no such block");
                    return Ok(());
                };
                let length = u32::try_from(base.encode_utf16().count()).unwrap_or(u32::MAX);
                let shown = base.clone();
                let (range, bold) = paint.range(length);
                let value = if bold {
                    Value::Boolean(true)
                } else {
                    Value::Null
                };
                let excused = self.away(block);
                self.call(
                    at,
                    "blocks:mark",
                    &object(&[
                        (
                            "space",
                            self.place(self.blocks.get(block).map_or(0, |made| made.page)),
                        ),
                        ("block", Value::String(key)),
                        ("from", Value::Float64(f64::from(range.start))),
                        ("to", Value::Float64(f64::from(range.end))),
                        ("key", Value::String("bold".to_owned())),
                        ("value", value),
                        ("base", Value::String(base)),
                    ]),
                    excused,
                    Then::Marked {
                        block,
                        base: shown,
                        paint,
                    },
                )?;
            }
            Act::Split { at, block } | Act::Break { at, block } => {
                let Some((key, base)) = self.typed(at, block) else {
                    self.untaken(act, "its device shows no such block");
                    return Ok(());
                };
                let page = self.blocks.get(block).map_or(0, |made| made.page);
                let split = self.key();
                // Enter at the end, or before the last character: the new block seeded with it.
                let cut = match act {
                    Act::Break { .. } => base.char_indices().last().map_or(0, |(at, _)| at),
                    _ => base.len(),
                };
                let (head, tail) = (base[..cut].to_owned(), base[cut..].to_owned());
                let end = u32::try_from(head.encode_utf16().count()).unwrap_or(u32::MAX);
                let excused = self.away(block);
                self.call(
                    at,
                    "blocks:split",
                    &object(&[
                        ("space", self.place(page)),
                        ("block", Value::String(key)),
                        ("key", Value::String(split.clone())),
                        ("at", Value::Float64(f64::from(end))),
                        ("type", Value::String("paragraph".to_owned())),
                        ("props", object(&[])),
                        ("base", Value::String(base)),
                    ]),
                    excused,
                    Then::Block {
                        page,
                        key: split,
                        text: tail,
                        from: Some((block, head)),
                        pasted: false,
                    },
                )?;
            }
            Act::Drag { at, block } => {
                let Some((key, page)) = self
                    .blocks
                    .get(block)
                    .map(|made| (made.key.clone(), made.page))
                else {
                    return Ok(());
                };
                // The top level alone, whose blocks `parent: null` may follow.
                let listed: Vec<String> = self
                    .levels(at, page, usize::MAX)
                    .unwrap_or_default()
                    .iter()
                    .filter(|level| level.parent == Value::Null)
                    .flat_map(|level| &level.rows)
                    .filter_map(|row| Some(row.get("key")?.as_str()?.to_owned()))
                    .collect();
                let after = match listed.split_first() {
                    Some((first, rest)) if *first == key => rest
                        .last()
                        .map_or(Value::Null, |last| Value::String(last.clone())),
                    _ => Value::Null,
                };
                let removing = |gone: Option<usize>| {
                    gone.is_some_and(|gone| {
                        self.away(gone)
                            || self.pending.iter().any(|pending| {
                                matches!(pending.then, Then::Remove { block } if block == gone)
                            })
                    })
                };
                let anchor = match &after {
                    Value::String(after) => self.blocks.iter().position(|made| made.key == *after),
                    _ => None,
                };
                let excused = removing(Some(block)) || removing(anchor);
                self.call(
                    at,
                    "blocks:move",
                    &object(&[
                        ("block", Value::String(key)),
                        ("parent", Value::Null),
                        ("after", after),
                    ]),
                    excused,
                    Then::Dragged { block },
                )?;
            }
            Act::Remove { at, block } => {
                let Some(key) = self.blocks.get(block).map(|made| made.key.clone()) else {
                    self.untaken(act, "no such block");
                    return Ok(());
                };
                let excused = self.away(block);
                self.call(
                    at,
                    "blocks:remove",
                    &object(&[("blocks", Value::Array(vec![Value::String(key)]))]),
                    excused,
                    Then::Remove { block },
                )?;
            }
            Act::Network { at, online } => {
                let peer = self.world.peer_mut(at)?;
                peer.online = online;
                peer.driven.drive(vec![CoreInput::Network { online }])?;
                self.sent(at);
            }
            Act::Reconnect { at } => {
                let peer = self.world.peer_mut(at)?;
                peer.driven.drive(vec![
                    CoreInput::Network { online: false },
                    CoreInput::Network { online: true },
                ])?;
            }
            Act::Stall { at } => {
                let peer = self.world.peer(at)?;
                self.world.socket.stalled.insert(peer.session);
            }
            Act::Resign { at } => {
                let Some(Tab { provider, .. }) = self.tabs[at] else {
                    self.untaken(act, "its device has no second tab open");
                    return Ok(());
                };
                // A source installed again before its token named anyone ends each call it made
                // unread `signedOut` (docs/spec/runtime/kernel.yaml, Gated).
                self.end_unread(at, (true, false));
                let account = self.account(at);
                if let Some(tab) = self.tabs[at].as_mut().filter(|tab| !tab.other) {
                    tab.account = account;
                }
                let peer = self.world.peer_mut(at)?;
                signin(&mut peer.driven, provider, Vec::new(), true)?;
            }
            Act::Reauth { at, other, refused } => {
                let user = self.world.peer(if other { self.co(at) } else { at })?.user;
                let token = if refused {
                    String::new()
                } else {
                    super::token(user)
                };
                // A source installed again before its token named anyone ends each call it made
                // unread `signedOut` (docs/spec/runtime/kernel.yaml, Gated).
                let ended = self.end_unread(at, (false, true));
                let held = &self.world.peer(at)?.token;
                let moved = self.world.renewed(held) != token;
                let own = self.own(at);
                let reading = self.world.unread(at, None);
                for Unsettled { excuse, .. } in self
                    .pending
                    .iter_mut()
                    .filter(|pending| pending.at == at && !ended.contains(&pending.call))
                {
                    match excuse {
                        _ if refused => {
                            excuse.widen(ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated");
                        }
                        Excuse::Ended if reading => *excuse = Excuse::Unadmitted,
                        _ => {}
                    }
                }
                // A call an emptying carried as the account the device leaves is bound to it until
                // the store admits it again, and waits for it; one awaiting a sign-in settles as
                // the admission that ends that wait, this one included (docs/spec/runtime/kernel.yaml,
                // Gated; docs/spec/sync/reset.md, Carried).
                let unadmitted = matches!(self.admissions[at], Admission::Unadmitted(..));
                let signing = self.signing[at].map(|signing| signing.0)
                    == Some(self.world.peer(at)?.driven.identified());
                let named = self
                    .world
                    .peers
                    .iter()
                    .map(|peer| peer.user)
                    .find(|user| super::token(user) == self.world.renewed(held));
                let was = named.map(|user| format!("session-{user}"));
                // Only this device's calls the wait this admission ends made, each still waiting and
                // bound to no account yet, are bound to it: one made once its provider's token was
                // read is bound to the account that token named and stays so (docs/spec/runtime/
                // kernel.yaml, Gated).
                let wait = self.signing[at];
                for pending in self.pending.iter().filter(|pending| {
                    signing
                        && pending.at == at
                        && matches!(pending.bind, Bind::Unread(_))
                        && !matches!(pending.excuse, Excuse::Ended)
                        && matches!(pending.signed, Signed::Bound(made, stood) if wait == Some((made, stood)))
                }) {
                    let bound = self.bound.entry((at, pending.name.clone())).or_default();
                    bound.unread = bound.unread.saturating_sub(1);
                    *bound
                        .named
                        .entry(Some(format!("session-{user}")))
                        .or_default() += 1;
                }
                // A call laid while a sign-in was pending is bound to the account the admission
                // that ended that wait named, which no later sign-in renames
                // (docs/spec/runtime/kernel.yaml, Gated).
                for pending in self.pending.iter_mut().filter(|pending| {
                    !signing
                        && pending.at == at
                        && !matches!(pending.bind, Bind::Made(_))
                        && matches!(pending.signed, Signed::Bound(..))
                }) {
                    let named = if let Bind::Delivered(of) = pending.bind {
                        Some(of)
                    } else {
                        let bound = self.bound.entry((at, pending.name.clone())).or_default();
                        bound.unread = bound.unread.saturating_sub(1);
                        *bound.named.entry(was.clone()).or_default() += 1;
                        named
                    };
                    pending.bind = Bind::Made(named);
                    if let Some(named) = named
                        && named != user
                    {
                        pending.excuse = Excuse::Closed(named);
                    }
                }
                if let (true, Some(left)) = (moved, self.account(at)) {
                    for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                        // A laid call made as the account the store stood in keeps it: it ran as
                        // that account before the move and answers its verdict, or waits for a
                        // provider naming it and ends `signedOut` where none does
                        // (docs/spec/runtime/kernel.yaml, Gated).
                        let made = !(matches!(pending.bind, Bind::Unread(_))
                            || signing && matches!(pending.signed, Signed::Bound(..)));
                        if (unadmitted || made)
                            && matches!(pending.excuse, Excuse::None)
                            && laid(&pending.name)
                        {
                            pending.excuse = Excuse::Closed(left);
                        }
                    }
                }
                let stood = self.signing[at].map_or_else(|| self.account(at), |signing| signing.1);
                if moved {
                    self.leave_refused(at)?;
                }
                let peer = self.world.peer_mut(at)?;
                peer.token = token;
                let before = peer.driven.identified();
                signin(&mut peer.driven, peer.provider, Vec::new(), true)?;
                // docs/spec/runtime/kernel.yaml, Gated
                self.signing[at] = (peer.driven.identified() == before).then_some((before, stood));
                // A sign-in to another account stands in that account's partition, whose local
                // rows and revisions are its own; one to the account already signed in moves none.
                if moved {
                    self.forget(at);
                    // A role it asked and has not pushed stays queued in the partition it left
                    // (docs/spec/patterns.yaml, Subject).
                    self.asked[at] = None;
                    self.admissions[at] =
                        Admission::Unadmitted(self.admissions[at].stands(), before);
                    // A call made as the account the store left settles as the one it stands in,
                    // which holds none of the first's keys, or offline once a stop precedes that
                    // account's admission; one bound to the account it left waits for it.
                    for Unsettled { excuse, then, .. } in
                        self.pending.iter_mut().filter(|pending| {
                            own && pending.at == at && !matches!(pending.excuse, Excuse::Closed(_))
                        })
                    {
                        match then {
                            Then::Invited { .. } => {
                                excuse.widen(UNINVITED, "docs/spec/sync/keys.yaml, Invited");
                            }
                            _ => excuse.widen(STOPPED, "docs/spec/runtime/kernel.yaml, Admitted"),
                        }
                    }
                }
            }
            Act::Expire { at } => {
                let token = &self.world.peer(at)?.token;
                let Some(user) = self
                    .world
                    .peers
                    .iter()
                    .map(|peer| peer.user)
                    .find(|user| super::token(user) == *token)
                else {
                    return Ok(());
                };
                // A source installed again before its token named anyone ends each call it made
                // unread `signedOut` (docs/spec/runtime/kernel.yaml, Gated).
                self.end_unread(at, (false, true));
                let peer = self.world.peer_mut(at)?;
                peer.token = super::expired(user);
                signin(&mut peer.driven, peer.provider, Vec::new(), true)?;
            }
            Act::Signout { at, answered } => {
                // docs/spec/runtime/kernel.yaml, Gated
                let identified = self.world.peer(at)?.driven.identified();
                self.admissions[at] =
                    Admission::Unadmitted(self.admissions[at].stands(), identified);
                let superseded = self.signing[at].map(|signing| signing.0) == Some(identified);
                let stood = self.signing[at].map_or_else(|| self.account(at), |signing| signing.1);
                let unread = self.world.unread(at, None);
                // A tab of the device's own account reads the token the signout empties.
                let tab = self.tabs[at]
                    .is_some_and(|tab| !tab.other && self.world.unread(at, Some(tab.provider)));
                // Read already, a tab naming the account signing out names it on, so the signout
                // ends no call waiting as it, which runs on the tab unless the tab reads the
                // emptied token too (docs/spec/runtime/kernel.yaml, Gated).
                let shared = self.tabs[at].is_some_and(|tab| {
                    tab.account.is_some()
                        && tab.account == stood
                        && tab.account == self.account(at)
                        && !self.world.unread(at, Some(tab.provider))
                });
                // A call whose run ended before the move, only its answer held, answers its run's
                // verdict, whatever the signout ends (docs/spec/runtime/kernel.yaml, Gated,
                // Released).
                let held = self.world.peer(at)?.driven.core.held_answers();
                let saved = self.snapshots()?;
                self.hand(at)?;
                let forwarded = self.world.socket.forwarded()?;
                let mut ran: BTreeMap<u32, Expect> = self
                    .pending
                    .iter()
                    .filter(|pending| pending.at == at && held.contains(&pending.call))
                    .map(|pending| {
                        (
                            pending.call,
                            self.excused(at, pending.excuse.clone(), &pending.then, &saved),
                        )
                    })
                    .collect();
                for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                    if let Some(expect) = ran.remove(&pending.call) {
                        pending.excuse = Excuse::Ran(expect);
                    }
                }
                for Unsettled {
                    name,
                    excuse,
                    then,
                    bind,
                    mutation,
                    ..
                } in self
                    .pending
                    .iter_mut()
                    .filter(|pending| pending.at == at && !held.contains(&pending.call))
                {
                    // Its forward run by the deployment already, only the answer on the wire:
                    // the signout may hear that run's verdict (docs/spec/runtime/kernel.yaml,
                    // Gated).
                    let answering = mutation
                        .as_ref()
                        .and_then(|laid| self.forwards.get(laid))
                        .is_some_and(|forward| forwarded.contains(forward));
                    let laid_unread = matches!(bind, Bind::Unread(_));
                    let unnamed = (unread || tab) && laid_unread;
                    // A laid call named as the account signing out ends with it, no other live
                    // provider naming it (docs/spec/runtime/kernel.yaml, Gated).
                    let device = matches!(
                        then,
                        Then::Invited { .. }
                            | Then::Unlocked
                            | Then::Approved { .. }
                            | Then::Recovered
                    );
                    let named = !laid_unread && laid(name) && !device;
                    if named && !shared && !answering && matches!(excuse, Excuse::None) {
                        *excuse = Excuse::Ended;
                        continue;
                    }
                    if named {
                        excuse.widen(ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated");
                    }
                    // A call never laid, a device's or a local one, is its account's too while it
                    // waits, and its caller hears its signout (docs/spec/runtime/kernel.yaml,
                    // Gated).
                    if !laid(name) {
                        excuse.widen(ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated");
                    }
                    let (codes, rule) = match &*excuse {
                        _ if device => (UNHELD, "docs/spec/sync/keys.yaml, Unlocked"),
                        Excuse::Unadmitted if superseded => {
                            (ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated")
                        }
                        _ if unnamed => (ACCOUNT_ENDED, "docs/spec/runtime/kernel.yaml, Gated"),
                        _ => (
                            SIGNED_OUT,
                            "docs/spec/sync/keys.yaml, Unlocked; principles.Reach",
                        ),
                    };
                    excuse.widen(codes, rule);
                }
                // A retired tab's call still waiting is its account's, which the signout of the
                // provider naming it ends, kept as a revision in that account's partition with its
                // tab gone (docs/spec/runtime/kernel.yaml, Gated; docs/spec/mutations/
                // revisions.yaml, Called). A read of that provider's token still unanswered leaves
                // it naming the account its last token named, unless a sign-in installed it.
                let peer = self.world.peer(at)?;
                if (!unread || self.signing[at].is_none())
                    && self.world.renewed(&peer.token) == super::token(peer.user)
                {
                    let partition = peer.driven.core.store_partition();
                    for pending in self.pending.iter_mut().filter(|pending| {
                        pending.at == at && pending.retired && !held.contains(&pending.call)
                    }) {
                        pending.excuse = Excuse::Ended;
                        let Some(mutation) = pending.mutation.clone() else {
                            continue;
                        };
                        self.signed_off.push((
                            at,
                            mutation.clone(),
                            pending.name.clone(),
                            partition.clone(),
                        ));
                        *self
                            .left
                            .entry((at, pending.name.clone(), Left::SignedOut(mutation)))
                            .or_default() += 1;
                    }
                }
                let mut held = String::new();
                let peer = self.world.peer_mut(at)?;
                let mut tokens = if answered { reads(peer) } else { Vec::new() };
                // The calls still unread on the sources the signout clears end with them, before
                // any settles; their excuses above already admit it
                // (docs/spec/runtime/kernel.yaml, Gated).
                self.resourced(at, (tab, true));
                for source in [false, true] {
                    let peer = self.world.peer_mut(at)?;
                    std::mem::swap(&mut peer.token, &mut held);
                    let before = peer.driven.identified();
                    signin(
                        &mut peer.driven,
                        peer.provider,
                        std::mem::take(&mut tokens),
                        source,
                    )?;
                    if source {
                        self.signing[at] =
                            (peer.driven.identified() == before).then_some((before, stood));
                    } else {
                        self.settle()?;
                        self.collect()?;
                    }
                }
            }
            Act::Serve { at } => drop(self.serve(at)?),
            Act::Withhold { at, .. } | Act::Late { at } => {
                let kind = match *act {
                    Act::Withhold { push: true, .. } => "push",
                    Act::Withhold { .. } => "forward",
                    _ => "query",
                };
                self.world.late = Some((at, kind, Vec::new()));
                let served = self.serve(at);
                if let Some((_, _, kept)) = self.world.late.take()
                    && let Some(peer) = self.world.peers.get_mut(at)
                {
                    peer.withheld.extend(kept);
                }
                served?;
            }
            Act::React { at, room } => {
                let Some((id, held)) = self.comments[usize::from(room)].clone() else {
                    self.untaken(act, "the deployment holds no comment to react to");
                    return Ok(());
                };
                self.reacted.entry(id.clone()).or_insert((held, 0)).1 += 1;
                self.call(
                    at,
                    "comments:react",
                    &object(&[
                        ("id", Value::String(id.clone())),
                        ("delta", Value::Float64(1.0)),
                    ]),
                    false,
                    Then::Reacted { comment: id },
                )?;
            }
            Act::Visit { at, page } => self.visit(act, at, page)?,
            Act::Reissue { at } => {
                let (ended, kept) = std::mem::take(&mut self.ended)
                    .into_iter()
                    .partition(|(device, _)| *device == at);
                self.ended = kept;
                for (_, id) in ended {
                    self.call(
                        at,
                        "comments:react",
                        &object(&[
                            ("id", Value::String(id.clone())),
                            ("delta", Value::Float64(1.0)),
                        ]),
                        false,
                        Then::Reacted { comment: id },
                    )?;
                }
            }
            Act::Take { at } => {
                let peer = self.world.peer_mut(at)?;
                let inbox = std::mem::take(&mut peer.inbox);
                peer.driven.drive(inbox)?;
            }
            Act::Arrive { at, stream } => {
                let peer = self.world.peer_mut(at)?;
                let next = heads(&peer.inbox).nth(stream);
                if let Some(next) = next {
                    let input = peer.inbox.remove(next);
                    peer.driven.drive(vec![input])?;
                }
            }
            Act::Cut { at } => self.cut(at),
            Act::Unbind { at } => {
                self.world.peer_mut(at)?.unbound += 1;
            }
            Act::Idle { at } => self.idle(at),
            Act::Background { at } => {
                if !self.world.background(at)? {
                    self.failed.push((
                        "flushed",
                        format!("device {at}'s flush at its background edge was not answered done"),
                    ));
                }
            }
            Act::Foreground { at } => self.world.foreground(at)?,
            Act::Uncut { at, tear, block } => {
                self.world.uncut(at, tear)?;
                if tear.allowed().is_some() {
                    self.torn = Torn::Armed(at, tear);
                }
                if let Some(block) = block {
                    self.uncut_typed(at, tear, block)?;
                } else {
                    self.act(&Act::Page {
                        at,
                        into: Placed::Room,
                    })?;
                }
                self.torn = Torn::Idle;
                self.uncut_end(at)?;
            }

            Act::Slow { at } => {
                self.world.peer(at)?.driven.slow();
                self.slowed[at].get_or_insert(self.pages.len());
            }
            Act::Unflush { at, disk } => {
                for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                    pending.unsynced = true;
                }
                let synced = syncs();
                let (answer, met) = self.world.unflush(at, disk.fault())?;
                let since = self.slowed[at].take().unwrap_or(self.pages.len());
                if matches!(met, Some((_, true))) {
                    self.unkept.extend(
                        (since..self.pages.len()).filter(|&page| self.pages[page].by == at),
                    );
                }
                let expected = match met {
                    Some((true, true)) => "EMBEDDED_COMMIT_INDETERMINATE",
                    Some((false, true)) => "EMBEDDED_STORAGE",
                    Some((_, false)) | None => "done",
                };
                let answered = match &answer {
                    Some(CoreAnswer::Done) => "done",
                    Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                        failure.code.as_deref().unwrap_or("uncoded")
                    }
                    Some(_) => "another answer",
                    None => "nothing",
                };
                if answered == "done" && met.is_some() && syncs() == synced {
                    self.failed.push((
                        "unflushed",
                        format!(
                            "device {at}'s flush whose sync failed answered done with no sync of a file of calls after it (docs/spec/storage/outbox.md, Rewritten)"
                        ),
                    ));
                }
                if answered != expected {
                    self.failed.push((
                        "unflushed",
                        format!(
                            "device {at}'s flush whose sync failed{} answered {answered}, where docs/spec/storage/end.md, Sync answers {expected}",
                            match met {
                                Some((true, true)) => ", some of its frames lost",
                                Some((false, true)) => ", its frames lost",
                                Some((_, false)) | None => "",
                            }
                        ),
                    ));
                }
                if self.world.peer(at).is_ok_and(|peer| peer.driven.ended) {
                    self.act(&Act::Relaunch { at })?;
                }
            }
            Act::Corrupt { at } | Act::Unsync { at } | Act::Rot { at, .. } => {
                self.hand(at)?;
                if !matches!(act, Act::Unsync { .. }) {
                    self.unkeep(at)?;
                }
                let peer = self.world.peers.get_mut(at).ok_or("no such device")?;
                if let Act::Rot { block, .. } = *act {
                    if !peer.driven.rotted()? {
                        self.untaken(act, "its outbox holds no base");
                        return Ok(());
                    }
                    // docs/spec/storage/outbox.md, Rot: the call standing on the rotted base is
                    // refused as a store that ended answers it.
                    let rotted = self.pending.iter_mut().find(|pending| {
                        pending.at == at
                            && matches!(pending.then, Then::Typed { block: named, .. }
                                | Then::Edited { block: named, .. }
                                | Then::Marked { block: named, .. }
                                | Then::Remove { block: named }
                                | Then::Dragged { block: named } if named == block)
                    });
                    if let Some(rotted) = rotted {
                        rotted.unsynced = true;
                    }
                }
                if matches!(act, Act::Unsync { .. }) {
                    for pending in self.pending.iter_mut().filter(|pending| pending.at == at) {
                        pending.unsynced = true;
                    }
                    peer.driven.unsynced();
                } else {
                    peer.driven.corrupted();
                    self.admissions[at] =
                        Admission::Unadmitted(Stands::SignedOut, peer.driven.identified());
                }
                peer.driven.drive(Vec::new())?;
                let ended = peer.driven.ended;
                self.world.emptied(at)?;
                // A store ended for good: its host reports the runtime failed and the app
                // relaunches (docs/spec/runtime/calls.yaml, Ended; docs/spec/storage/end.md, Corrupt).
                if ended {
                    self.act(&Act::Relaunch { at })?;
                }
            }
            Act::Attach { at, page } => {
                if self.named(at, page).is_none() {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                }
                let key = self.key();
                let bytes = format!("the file {key} attaches").into_bytes();
                // As the demo's apps attach: posted to the URL `files:generateUploadUrl` answers
                // once it settles, which may wait behind the calls before it, then named by
                // `blocks:image`, which seals it in a sealed space, since a file a run stores is
                // plain (docs/spec/fields/sealed.yaml, Attached).
                self.call(
                    at,
                    "files:generateUploadUrl",
                    &object(&[]),
                    false,
                    Then::Upload { page, key, bytes },
                )?;
            }
            Act::Save { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                *self.saves.entry(page).or_default() += 1;
                self.call(
                    at,
                    "rev:create",
                    &object(&[("id", id)]),
                    self.trashed(page),
                    Then::Saved { page },
                )?;
            }
            Act::Revert { at, page } => {
                let (Some(id), Some((.., rev))) = (
                    self.named(at, page),
                    self.savepoints
                        .iter()
                        .rev()
                        .find(|(by, saved, _)| *by == at && *saved == page),
                ) else {
                    self.untaken(act, "its device took no savepoint of the page");
                    return Ok(());
                };
                let rev = rev.clone();
                self.reverts.push(Revert {
                    by: at,
                    page,
                    rev: rev.clone(),
                    landed: None,
                });
                self.call(
                    at,
                    "rev:restore",
                    &object(&[("id", id), ("revId", Value::String(rev))]),
                    self.trashed(page),
                    Then::Reverted { page },
                )?;
            }
            Act::Pin { at, page } => {
                let Some(id) = self.named(at, page) else {
                    self.untaken(act, "its device names no such page");
                    return Ok(());
                };
                if let Some(pins) = self.pins.get_mut(at)
                    && pins.get(&page).is_some_and(|(pinned, _)| !pinned)
                {
                    pins.remove(&page);
                }
                self.call(
                    at,
                    "local/pins:toggle",
                    &object(&[("page", id.clone())]),
                    false,
                    Then::Pinned { page, id },
                )?;
            }
            Act::Refuse { at, refused } => self.refuse(at, refused)?,
            Act::Gather => {
                for peer in &mut self.world.peers {
                    peer.withheld.clear();
                }
                for at in 0..DEVICES {
                    self.world.foreground(at)?;
                    if !self.online(at) {
                        let peer = self.world.peer_mut(at)?;
                        peer.online = true;
                        peer.driven
                            .drive(vec![CoreInput::Network { online: true }])?;
                    }
                    self.met(at, "refused");
                    self.refuse(at, true)?;
                }
                self.settle()?;
                self.collect()?;
                self.local();
                self.opened()?;
            }
            Act::Lapse { at } => {
                self.world.peer_mut(at)?.lapse = super::Lapse::Due;
            }
            Act::Moved { at } => {
                self.world.late(at)?;
                let peer = self.world.peers.get_mut(at).ok_or("no such device")?;
                if peer.online && peer.socket.is_some() {
                    self.world.socket.seat(peer.session);
                    self.world.socket.moved(&mut peer.driven)?;
                }
            }
            Act::Relaunch { at }
            | Act::Unslot { at }
            | Act::Crash { at }
            | Act::Empty { at }
            | Act::Backup { at }
            | Act::Rewind { at, .. }
            | Act::Unread { at, .. }
            | Act::Reshut { at, .. } => {
                // A rewind's quiet starts a stopped host first, so the writes it made land.
                if let Act::Rewind { late, .. } = *act {
                    self.act(&Act::Quiet)?;
                    if !self.own(at) {
                        self.unparted(at)?;
                    }
                    if late {
                        let peer = self.world.peer_mut(at)?;
                        peer.unanswered = Some(Vec::new());
                    }
                }
                // The fresh core starts replicating as the host's open starts it.
                if let Some(replication) = self.replication.get_mut(at) {
                    *replication = Replication::Started;
                }
                // The keychain refuses the Unslot launch's reads, not a later launch's.
                let unslot = matches!(act, Act::Unslot { .. });
                self.world.peer_mut(at)?.keychain = if unslot {
                    Keychain::Refused
                } else {
                    Keychain::Read
                };
                // A fresh process opens each space again, so it asks its seat again.
                self.seated.retain(|(seated, _)| *seated != at);
                // An open ends each call still laid naming no account `signedOut`: no token named
                // anyone before the process went, and it never runs (docs/spec/runtime/kernel.yaml,
                // Gated).
                let unnamed = self.end_unread(at, (true, true));
                for pending in self
                    .pending
                    .iter()
                    .filter(|pending| pending.at == at && unnamed.contains(&pending.call))
                {
                    if let Then::Reacted { comment } = &pending.then
                        && let Some((_, made)) = self.reacted.get_mut(comment)
                    {
                        *made = made.saturating_sub(1);
                    }
                }
                self.hand(at)?;
                let waiting: Vec<String> = (self.pending.iter())
                    .filter(|pending| pending.at == at && !unnamed.contains(&pending.call))
                    .filter_map(|pending| match &pending.then {
                        Then::Reacted { comment: id } | Then::Visited { page: id, .. } => {
                            Some(id.clone())
                        }
                        _ => None,
                    })
                    .collect();
                // A title call the outbox holds as the process goes lands once though no caller
                // hears it, unless a power cut or a restored backup drops it
                // (docs/spec/storage/outbox.md, Live).
                let mut laid = Vec::new();
                for pending in (self.pending.iter())
                    .filter(|pending| pending.at == at && !unnamed.contains(&pending.call))
                {
                    let (Then::Title { page, .. }, Some(mutation)) =
                        (&pending.then, &pending.mutation)
                    else {
                        continue;
                    };
                    let core = &self.world.peer(at)?.driven.core;
                    if core
                        .outbox_call(mutation)
                        .map_err(|error| error.to_string())?
                        .is_some()
                    {
                        laid.push(*page);
                    }
                }
                let dropped = matches!(act, Act::Crash { .. } | Act::Rewind { .. });
                for page in laid {
                    let unknown = dropped || self.trashed(page);
                    if let Some(made) = self.pages.get_mut(page) {
                        made.titled = made.titled.filter(|_| !unknown).map(|titled| titled + 1);
                    }
                }
                if !dropped {
                    self.departing(at);
                }
                let online = self.online(at);
                let crash = matches!(act, Act::Crash { .. });
                let empty = matches!(act, Act::Empty { .. });
                if empty {
                    self.unkeep(at)?;
                    // The emptied store holds no space row until a view the app reopens loads it
                    // (docs/spec/fields/sealed.yaml, Looked).
                    self.seated.retain(|(device, _)| *device != at);
                    self.seating.retain(|(device, ..)| *device != at);
                    let reported = self.world.peer(at)?.driven.identified();
                    self.admissions[at] = Admission::Unadmitted(Stands::SignedOut, reported);
                }
                let backed = matches!(act, Act::Backup { .. });
                let rewound = matches!(act, Act::Rewind { .. });
                let rolled = self.world.peer(at)?.rolled;
                self.emptied(at)?;
                let unread = match *act {
                    Act::Unread { read, .. } => Some(read),
                    _ => None,
                };
                let held = match unread {
                    Some(_) => self.laid(at)?,
                    None => BTreeSet::new(),
                };
                let reshut = match *act {
                    Act::Reshut { left, .. } => Some(left),
                    _ => None,
                };
                // The fresh core starts replicating as a host's open starts it, whatever the
                // network; the network reaches it as its own input.
                self.world.relaunched(at, online, &mut |mut driven| {
                    if crash {
                        driven.relaunch_crashed(true)
                    } else {
                        if empty {
                            driven.unlaid()?;
                        }
                        driven.relaunch_between(true, &|path| {
                            if backed || rewound {
                                backup(path, rewound)?;
                            }
                            if let Some(read) = unread {
                                Driven::unread(path, read.armed())?;
                            }
                            if let Some(left) = reshut {
                                left.leave(path)?;
                            }
                            Ok(())
                        })?;
                        Ok(driven)
                    }
                })?;
                let lost: Vec<String> = held.difference(&self.laid(at)?).cloned().collect();
                if unread.is_some() && !lost.is_empty() {
                    self.failed.push((
                        "unread",
                        format!(
                            "device {at}'s open after a refused one lost calls {lost:?} (docs/spec/storage/outbox.md, Left)"
                        ),
                    ));
                }
                // The fresh core has reported no admission yet.
                if let Admission::Unadmitted(stands, _) = self.admissions[at] {
                    self.admissions[at] = Admission::Unadmitted(stands, 0);
                }
                self.backed[at] |= backed;
                if backed {
                    let signed = self.signed_off.iter().filter(|(of, ..)| *of == at).cloned();
                    let removed = self.withdrawn.iter().filter(|(of, _)| *of == at).cloned();
                    let replayed = self.replayed.iter().filter(|(of, _)| *of == at).cloned();
                    let cleared = self.cleared.iter().filter(|((of, _), _)| *of == at);
                    let cleared = cleared.map(|(card, cleared)| (card.clone(), cleared.clone()));
                    self.signed_backup.insert(
                        at,
                        SignedBackup {
                            signed: signed.collect(),
                            removed: removed.collect(),
                            cleared: cleared.collect(),
                            replayed: replayed.collect(),
                            waiting,
                        },
                    );
                }
                // docs/spec/mutations/online.yaml, Crossed
                let emptied = self.emptied.entry(at).or_default();
                emptied.read = 0;
                emptied.count += u64::from(empty);
                self.replaced.remove(&at);
                if rewound {
                    self.forget(at);
                    let SignedBackup {
                        signed,
                        removed,
                        cleared,
                        replayed,
                        waiting,
                    } = self.signed_backup.get(&at).cloned().unwrap_or_default();
                    self.signed_off.retain(|(of, ..)| *of != at);
                    self.signed_off.extend(signed);
                    self.withdrawn.retain(|(of, _)| *of != at);
                    self.withdrawn.extend(removed);
                    self.replayed.retain(|(of, _)| *of != at);
                    self.replayed.extend(replayed);
                    self.cleared.retain(|(of, _), _| *of != at);
                    self.cleared.extend(cleared);
                    for id in waiting {
                        *self.copied.entry(id).or_default() += 1;
                    }
                    for asked in self.removals.iter_mut().filter(|asked| asked.at == at) {
                        asked.rewound = true;
                    }
                }
                // A device standing in an account it never rooted has no slot of that account's
                // code (docs/spec/sync/keys.yaml, Slot): its other device approves it.
                if rewound && self.lock(at) == Lock::Open {
                    *self.lock_mut(at) = if self.own(at) {
                        Lock::Rewound { rolled }
                    } else {
                        Lock::New
                    };
                }
                // The app's process went with its core: its calls answer no one, and it opens
                // its views again as it reopens its screens.
                // docs/spec/mutations/online.yaml, Offline
                let own = self.own(at);
                for Unsettled {
                    at: device,
                    call,
                    then,
                    mutation,
                    bind,
                    ..
                } in &self.pending
                {
                    if *device == at && unnamed.contains(call) {
                        continue;
                    }
                    if let Then::Page { space, .. } = then
                        && *device == at
                        && *space == self.space
                    {
                        self.orphaned.push((
                            at,
                            own,
                            mutation.clone(),
                            matches!(bind, Bind::Unread(_)),
                        ));
                    }
                    let (Then::Trash { page }
                    | Then::Restore { page }
                    | Then::Reverted { page }
                    | Then::Purge { page }) = *then
                    else {
                        continue;
                    };
                    if let (true, Some(made)) = (*device == at, self.pages.get_mut(page)) {
                        made.bin = match (then, made.bin) {
                            (_, Bin::Gone) | (Then::Trash { .. }, Bin::In) => made.bin,
                            (Then::Trash { .. }, Bin::Out) => Bin::In,
                            _ => Bin::Either,
                        };
                    }
                }
                for Unsettled {
                    at: device,
                    then,
                    signed,
                    ..
                } in &self.pending
                {
                    if let (
                        true,
                        Then::Typed {
                            block,
                            typed,
                            saved,
                        },
                    ) = (*device == at, then)
                        && typed.contains('z')
                    {
                        self.closed
                            .push((at, *block, signed.waits(), Ledger::edit(typed), *saved));
                    }
                    if let (
                        true,
                        Then::Block {
                            key,
                            from: Some((block, _)),
                            ..
                        },
                    ) = (*device == at, then)
                    {
                        self.unanswered_splits.push((*block, key.clone()));
                    }
                    if let (true, Then::Remove { block }) = (*device == at, then)
                        && let Some(made) = self.blocks.get_mut(*block)
                        && matches!(made.removed, Removal::Kept)
                    {
                        made.removed = Removal::Went;
                    }
                }
                let (closed, typed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.typed)
                    .into_iter()
                    .partition(|(device, ..)| *device == at);
                self.typed = typed;
                self.closed.extend(
                    closed
                        .into_iter()
                        .map(|(device, block, typed, saved)| (device, block, None, typed, saved)),
                );
                let mut behind = false;
                for Unsettled {
                    at: device,
                    call,
                    then,
                    mutation,
                    ..
                } in &self.pending
                {
                    match then {
                        _ if *device != at => {}
                        Then::Reacted { .. } | Then::Visited { .. } if unnamed.contains(call) => {}
                        Then::Reacted { comment: id } | Then::Visited { page: id, .. } => {
                            if behind {
                                *self.unrun.entry(id.clone()).or_default() += 1;
                            } else if let Some(laid) = mutation {
                                self.stood
                                    .insert(laid.clone(), Stood { at, of: id.clone() });
                            }
                        }
                        _ => behind = true,
                    }
                }
                let leaving: Vec<_> = self
                    .pending
                    .iter()
                    .filter(|pending| pending.at == at)
                    .map(|pending| {
                        (
                            pending.name.clone(),
                            pending.bind,
                            pending.tabbed,
                            pending.mutation.clone(),
                        )
                    })
                    .collect();
                for (name, bind, tabbed, mutation) in leaving {
                    self.leave(at, &name, (bind, tabbed), mutation, None);
                }
                self.pending.retain(|pending| pending.at != at);
                self.joining.retain(|(device, ..)| *device != at);
                self.tabs[at] = None;
                let open: Vec<usize> = (0..self.pages.len())
                    .filter(|page| self.pages[*page].views[at].is_some())
                    .collect();
                for page in open {
                    let split = self.pages[page].views[at]
                        .take()
                        .is_some_and(|view| view.rows.is_some());
                    if self.lock(at) == Lock::Open || self.pages[page].alone.is_some() {
                        self.view(at, page, split)?;
                    }
                }
                self.keyed(at)?;
                if self.lock(at) == Lock::Open {
                    self.sheet(at)?;
                    if self.trashes.get(at).is_some_and(Option::is_some) {
                        self.trashes(at, true)?;
                    }
                    let palette = self.searches.palettes.get(at).cloned().flatten();
                    if let Some(Palette { query, ranked, .. }) = palette {
                        self.search(at, query, ranked)?;
                    }
                } else {
                    if let Some(trash) = self.trashes.get_mut(at) {
                        *trash = None;
                    }
                    if let Some(search) = self.searches.palettes.get_mut(at) {
                        *search = None;
                    }
                }
            }
            Act::Recover { at } => {
                let Some(code) = self.screen(at, "recovery") else {
                    self.untaken(act, "its locked screen shows no recovery code");
                    return Ok(());
                };
                self.call(
                    at,
                    "_embedded/keys:unlock",
                    &object(&[("value", code)]),
                    false,
                    Then::Recovered,
                )?;
            }
            Act::Approve { at } => {
                let Some(by) = self.twin(at) else {
                    self.untaken(act, "its account has no other device to approve it");
                    return Ok(());
                };
                let Some(asked) = self.screen(at, "request") else {
                    self.untaken(act, "its locked screen shows no request");
                    return Ok(());
                };
                self.call(
                    by,
                    "_embedded/keys:unlock",
                    &object(&[("value", asked)]),
                    false,
                    Then::Approved { at },
                )?;
            }
            Act::Quiet => {
                self.offline()?;
                for at in 0..DEVICES {
                    let reached = self.reached(at);
                    self.world.foreground(at)?;
                    self.start(at)?;
                    let peer = self.world.peer_mut(at)?;
                    for (op, name, count) in peer.unanswered.take().unwrap_or_default() {
                        let slotted = peer.slotted(op, &name, count);
                        peer.inbox.push(slotted);
                    }
                    if !self.online(at) {
                        let peer = self.world.peer_mut(at)?;
                        peer.online = true;
                        peer.driven
                            .drive(vec![CoreInput::Network { online: true }])?;
                    }
                    self.refuse(at, false)?;
                    self.world.hold_uploads(at, false)?;
                    self.sent(at);
                    // Out of reach, or on a stalled socket whose inactivity close is a failed
                    // attempt, a keys act waiting on the deployment is refused offline before
                    // the redial answers (docs/spec/sync/driver.yaml, Reach;
                    // docs/spec/sync/keys.yaml, Invited).
                    if !reached || self.stalled(at) {
                        for Unsettled { excuse, then, .. } in
                            self.pending.iter_mut().filter(|pending| pending.at == at)
                        {
                            if let Then::Invited { .. }
                            | Then::Unlocked
                            | Then::Approved { .. }
                            | Then::Recovered = then
                            {
                                excuse.widen(UNHELD, "docs/spec/sync/driver.yaml, Reach");
                            }
                        }
                    }
                    self.world.silence(at)?;
                }
                loop {
                    self.settle()?;
                    let issued = (self.watches, self.calls, self.seated.len());
                    self.collect()?;
                    if (self.watches, self.calls, self.seated.len()) != issued {
                        continue;
                    }
                    // The jobs a lagging scheduler kept run once the world settled behind them.
                    if self.scheduler == Scheduler::Prompt {
                        break;
                    }
                    self.world.socket.release()?;
                    self.scheduler = Scheduler::Prompt;
                }
                self.identified()?;
                self.alone()?;
                self.outboxed()?;
                self.unrefused()?;
                self.closed
                    .extend(std::mem::take(&mut self.outboxes.released));
                let mut credits = std::mem::take(&mut self.outboxes);
                credits.spent = BTreeMap::new();
                let judged = self
                    .quiet(&mut credits)
                    .and_then(|()| self.kept())
                    .and_then(|()| self.titles(&mut credits));
                self.outboxes = credits;
                judged?;
                self.called()?;
                self.told()?;
                self.episodes = Default::default();
                self.asked = Default::default();
                for made in self
                    .blocks
                    .iter_mut()
                    .flat_map(|block| block.made.iter_mut().chain(block.removed.made_mut()))
                {
                    made.since = Since::Quieted;
                }
            }
        }
        self.collect()
    }

    /// Device `at`'s links lost at both ends. An end that has not taken a link's `Linked` never
    /// learns of the link, so it is told nothing; one that has is told `lost` after the bytes it
    /// had not taken are dropped. Each core dials again on its own `Unlinked`.
    fn cut(&mut self, at: usize) {
        let cut: Vec<((usize, u32), (usize, u32))> = self
            .world
            .links
            .iter()
            .filter(|((near, _), _)| *near == at)
            .map(|(near, far)| (*near, *far))
            .collect();
        for (near, far) in cut {
            self.world.links.remove(&near);
            self.world.links.remove(&far);
            for (end, link) in [near, far] {
                self.met(end, "cut");
                let Some(peer) = self.world.peers.get_mut(end) else {
                    continue;
                };
                let unlearned = peer
                    .inbox
                    .iter()
                    .any(|input| matches!(input, CoreInput::Linked { link: unseen, .. } if *unseen == link));
                peer.inbox.retain(|input| carried(input) != Some(link));
                if !unlearned {
                    peer.inbox.push(CoreInput::Unlinked {
                        link,
                        ended: "lost".to_owned(),
                    });
                }
            }
        }
    }

    /// Brings each device's ledger up to its outbox's change journal: each call laid or settled
    /// since the last quiet is read once by its id and each rename re-keys one row, while a store
    /// opened or retracted since journals nothing and is listed once (docs/spec/patterns.yaml,
    /// Subject; docs/spec/storage/outbox.md, Live, Renames).
    fn outboxed(&mut self) -> Result<(), String> {
        for (device, peer) in self.world.peers.iter().enumerate() {
            let core = &peer.driven.core;
            let Some(ledger) = self.outboxes.devices.get_mut(device) else {
                continue;
            };
            let standing = core.store_partition();
            ledger.standing.clone_from(&standing);
            let dropped = match core.outbox_drained() {
                None => {
                    core.outbox_watch();
                    ledger.calls.clear();
                    ledger.parts.clear();
                    core.outbox_calls(&mut |call| ledger.admit(call))
                        .map_err(|error| error.to_string())?;
                    self.outboxes.release_all(
                        (device, String::new(), 0, 0)..(device + 1, String::new(), 0, 0),
                    );
                    Vec::new()
                }
                Some(changed) => ledger.changed(&changed, &mut |id| {
                    core.outbox_call(id).map_err(|error| error.to_string())
                })?,
            };
            for (partition, block, edit) in dropped {
                self.outboxes.release(&(device, partition, block, edit));
            }
            self.outboxes.release_all(
                (device, standing.clone(), 0, 0)..(device, standing, Handle::MAX, u64::MAX),
            );
        }
        Ok(())
    }

    /// What device `at`'s store alone holds is read afresh at the next quiet: a rewind restored
    /// an older store, and a reauth stands in another partition.
    fn forget(&mut self, at: usize) {
        if let (Some(kept), Some(pins)) = (self.kept.get_mut(at), self.pins.get_mut(at)) {
            kept.clear();
            pins.clear();
        }
    }

    /// Notes the pages device `at` keeps a `rejected` revision of, before it leaves the partition
    /// that lists them.
    fn leave_refused(&mut self, at: usize) -> Result<(), String> {
        let core = &self.world.peer(at)?.driven.core;
        let partition = core.store_partition();
        let kept: Vec<Value> = (core.refused_all())
            .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?
            .iter()
            .map(decoded)
            .filter(|revision| {
                rejected(revision).is_some()
                    && revision.get("table").and_then(Value::as_str) == Some("pages")
            })
            .collect();
        // A revision's `rowId` is the device's own name for the page, its call's `id` the one its
        // editor named it by.
        let mut left: BTreeSet<(usize, usize, String)> = (0..self.pages.len())
            .filter(|&page| {
                let named = [self.named(at, page), Some(self.pages[page].id.clone())];
                (kept.iter()).any(|revision| {
                    let asked = call_of(revision).and_then(|(_, args)| args?.get("id"));
                    (named.iter().flatten())
                        .any(|name| revision.get("rowId") == Some(name) || asked == Some(name))
                })
            })
            .map(|page| (page, at, partition.clone()))
            .collect();
        self.refused_left.append(&mut left);
        Ok(())
    }

    /// Each device, quiet, still holds what only its store held at the last quiet: every
    /// `rejected` revision of a page it reaches and every pin it made, whatever emptied its store
    /// between (**kept**, docs/spec/storage/outbox.md, Kept; principles.NoLoss); then what it holds
    /// now is read for the next. A page it held such a revision of is viewed until the device holds
    /// it again, since an unheld page answers with the deployment's copy
    /// (principles.Deterministic). Once quiet, each page's title, a collaborative text each
    /// keystroke appends one character to, holds every keystroke its devices' calls settled, a lost
    /// call's replay among them, unless a device keeps a `rejected` revision of the page, in the
    /// partition it stands in or one it is away from (docs/spec/storage/outbox.md, Claim, Replay),
    /// or a device expelled from its space, whose app lists it none, keeps one holding every
    /// keystroke (docs/spec/mutations/revisions.yaml, Archive).
    fn titles(&mut self, credits: &mut Outboxes) -> Result<(), String> {
        for page in 0..self.pages.len() {
            let Some((id, at, titled)) = self
                .pages
                .get(page)
                .filter(|made| made.bin == Bin::Out)
                .filter(|_| {
                    let away = self.refused_left.iter().any(|(of, at, left)| {
                        *of == page
                            && (self.world.peer(*at))
                                .is_ok_and(|peer| peer.driven.core.store_partition() != *left)
                    });
                    !away
                        && !(self.kept.iter())
                            .any(|kept| kept.get(&page).is_some_and(|kept| !kept.rows.is_empty()))
                })
                .and_then(|made| Some((made.id.clone(), made.alone.unwrap_or(0), made.titled?)))
                .filter(|(.., titled)| *titled > 0)
            else {
                continue;
            };
            let held = self.deployed(at, "pages:get", &object(&[("id", id.clone())]))?;
            let Some(title) = held
                .as_ref()
                .and_then(|held| held.get("page"))
                .and_then(|row| row.get("title"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let count = title.chars().count();
            if count < titled && self.barred_title(page, &id)? >= titled {
                continue;
            }
            // A keystroke not yet in the title still waits in its device's outbox, in the
            // partition it was made in, until that partition's next session lands it once
            // (docs/spec/patterns.yaml, Subject; docs/spec/storage/outbox.md, Live).
            let queued = credits.titled(&id);
            if count + queued != titled {
                self.failed.push((
                    "landed",
                    format!(
                        "page {page}'s title holds {count} of the {titled} keystrokes its devices typed once the world is quiet, and {queued} wait queued in a device's outbox\n  {title:?}"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The most title keystrokes of page `page`, row `id`, one `rejected` revision holds that a
    /// device expelled from its space keeps.
    fn barred_title(&self, page: usize, id: &Value) -> Result<usize, String> {
        let Some(space) = self.pages.get(page).map(|page| &page.space) else {
            return Ok(0);
        };
        let mut most = 0;
        for (at, removed) in self.removed.iter().enumerate() {
            if removed
                .as_ref()
                .is_none_or(|removed| removed.space != *space)
            {
                continue;
            }
            let kept = (self.world.peer(at)?.driven.core.refused_all())
                .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?;
            let typed = kept
                .iter()
                .map(decoded)
                .filter(|revision| {
                    rejected(revision).is_some() && revision.get("rowId") == Some(id)
                })
                .filter_map(|revision| {
                    Some(
                        revision
                            .get("value")?
                            .get("title")?
                            .as_str()?
                            .chars()
                            .count(),
                    )
                })
                .max();
            most = most.max(typed.unwrap_or(0));
        }
        Ok(most)
    }

    fn kept(&mut self) -> Result<(), String> {
        let opened = self.revisit()?;
        for at in 0..DEVICES {
            // docs/spec/sync/status.yaml, Paused: a turned device's own views load.
            if self.lock(at) != Lock::Open || self.turned(at) {
                continue;
            }
            for page in 0..self.pages.len() {
                let Some(id) = self
                    .pages
                    .get(page)
                    .filter(|made| made.bin != Bin::Gone)
                    .map(|made| made.id.clone())
                else {
                    continue;
                };
                let held = self.kept[at].get(&page).is_some_and(Kept::holds);
                let read = match self.shown(at, page) {
                    None if held => Ok(None),
                    _ => self.revisions(at, id),
                };
                let (listed, newest) = match read {
                    Ok(Some(both)) => both,
                    unread => {
                        if held {
                            self.failed.push((
                                "kept",
                                format!(
                                    "device {at} held a rejected revision of page {page} its store alone held, and viewed it reads {unread:?}"
                                ),
                            ));
                        }
                        continue;
                    }
                };
                let rows: BTreeSet<String> = match listed.get("page") {
                    Some(Value::Array(revisions)) => revisions
                        .iter()
                        .filter(|revision| rejected(revision).is_some())
                        .filter_map(|revision| revision.get("revId").and_then(Value::as_str))
                        .map(str::to_owned)
                        .collect(),
                    _ => continue,
                };
                let shown = newest
                    .get("revId")
                    .and_then(Value::as_str)
                    .zip(match newest.get("createdAt") {
                        Some(Value::Float64(created)) => Some(*created),
                        _ => None,
                    })
                    .map(|(id, created)| (id.to_owned(), created));
                let block = shown.clone().filter(|_| {
                    rejected(&newest).is_some()
                        && newest.get("table").and_then(Value::as_str) == Some("blocks")
                });
                let before = self.kept[at]
                    .insert(
                        page,
                        Kept {
                            rows: rows.clone(),
                            block,
                        },
                    )
                    .unwrap_or_default();
                let lost: Vec<&String> = before.rows.difference(&rows).collect();
                if !lost.is_empty() {
                    self.failed.push((
                        "kept",
                        format!(
                            "device {at} no longer holds a rejected revision of page {page} its store alone held\n  lost {lost:?}"
                        ),
                    ));
                }
                // A newer revision may stand over the block's, never an older one or none.
                if let Some((id, created)) = before.block
                    && shown
                        .as_ref()
                        .is_none_or(|(now, at)| *now != id && *at <= created)
                {
                    self.failed.push((
                        "kept",
                        format!(
                            "device {at} no longer holds a rejected revision of a block of page {page} its store alone held\n  lost {id}, its newest {shown:?}"
                        ),
                    ));
                }
            }
            self.pinned(at);
        }
        for (at, page) in opened {
            self.unview(at, page)?;
        }
        Ok(())
    }

    /// Each page a device held a `rejected` revision of at the last quiet and views no more,
    /// viewed until the world settles: the views opened.
    fn revisit(&mut self) -> Result<Vec<(usize, usize)>, String> {
        let mut opened = Vec::new();
        for at in 0..DEVICES {
            if self.lock(at) != Lock::Open {
                continue;
            }
            for (page, before) in &self.kept[at] {
                if before.holds()
                    && self
                        .pages
                        .get(*page)
                        .is_some_and(|made| made.bin != Bin::Gone && made.views[at].is_none())
                {
                    opened.push((at, *page));
                }
            }
        }
        if opened.is_empty() {
            return Ok(opened);
        }
        for &(at, page) in &opened {
            self.view(at, page, false)?;
        }
        loop {
            self.settle()?;
            let issued = (self.watches, self.calls, self.seated.len());
            self.collect()?;
            if (self.watches, self.calls, self.seated.len()) == issued {
                break;
            }
        }
        Ok(opened)
    }

    /// Page `id`'s revisions on device `at`: its `rev:list` and its `rev:newest`, none while
    /// either loads.
    fn revisions(&mut self, at: usize, id: Value) -> Result<Option<(Value, Value)>, String> {
        let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
        let listed = self.world.loaded(
            at,
            CallKind::Query,
            "rev:list",
            &object(&[("id", id.clone()), ("paginationOpts", opts)]),
        )?;
        let newest =
            self.world
                .loaded(at, CallKind::Query, "rev:newest", &object(&[("id", id)]))?;
        Ok(listed.zip(newest))
    }

    /// Device `at`'s open Not saved list shows what its fresh read `listed` shows
    /// (**called**).
    fn unsaved(&mut self, at: usize, (shown, listed): (Option<&Value>, &Value)) {
        // docs/spec/mutations/revisions.yaml, Called; docs/spec/runtime/kernel.yaml, Watched
        if shown.and_then(|shown| shown.get("page")) != listed.get("page") {
            let calls = |listed: Option<&Value>| match listed.and_then(|at| at.get("page")) {
                Some(Value::Array(revisions)) => revisions.len(),
                _ => 0,
            };
            self.failed.push((
                "called",
                format!(
                    "device {at}'s open Not saved list shows {} calls where a fresh read shows {}",
                    calls(shown),
                    calls(Some(listed))
                ),
            ));
        }
    }

    /// The refusals `code` of a visit to the page the deployment names `page` that device `at`'s
    /// callers heard.
    fn heard(&self, at: usize, (page, code): (&str, &str), pages: &[serde_json::Value]) -> u32 {
        self.heard
            .iter()
            .filter(|((device, id, heard), _)| {
                (*device, heard.as_str()) == (at, code)
                    && (id == page || self.hosted(id, pages).as_deref() == Some(page))
            })
            .map(|(_, heard)| *heard)
            .sum()
    }

    /// Keeps the account each device's session stands in (**alone**).
    fn account_stood(&mut self) {
        for at in 0..self.world.peers.len() {
            if let Some(account) = self.account(at) {
                self.stood_in.insert((at, account));
            }
        }
    }

    /// No record a device pushed for itself carries a frame of its account's room where no other
    /// device ever stood in that account: a device alone in its account log holds no account
    /// scope, so it signs no frame and its pushes carry none (**alone**;
    /// docs/spec/sync/peers.yaml, Scope; principles.Cost).
    fn alone(&mut self) -> Result<(), String> {
        self.account_stood();
        let ran = self.world.socket.ran()?;
        for (at, peer) in self.world.peers.iter().enumerate() {
            let seat = u64::from(peer.session);
            let shared = |subject: &str| {
                self.stood_in
                    .iter()
                    .any(|(other, account)| *other != at && subject == format!("session-{account}"))
            };
            let framed = ran
                .iter()
                .filter(|run| {
                    run["seat"].as_u64() == Some(seat)
                        && run["accounted"].as_bool() == Some(true)
                        && run["carried"].as_bool() != Some(true)
                        && run["subject"]
                            .as_str()
                            .is_some_and(|subject| !shared(subject))
                })
                .count();
            if framed > 0 {
                self.failed.push((
                    "alone",
                    format!(
                        "device {at} framed {framed} of the records it pushed for the room of an account no other device stood in"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Every application mutation a device's push ran, each record of a pass, is a call its device
    /// made, or another device where it carries it, and ran as an account one of its calls of that
    /// function was bound to as it was made, or as the first its provider named where its token was
    /// unread then. The push of one that ran as any other account wrote nothing and answered it
    /// `unbound` or not at all (docs/spec/runtime/kernel.yaml, Gated;
    /// docs/spec/mutations/admission.yaml, Bound; **identity**).
    fn identified(&mut self) -> Result<(), String> {
        self.delivered();
        let ran = self.world.socket.ran()?;
        for (at, peer) in self.world.peers.iter().enumerate().take(DEVICES) {
            let seat = u64::from(peer.session);
            for run in ran
                .iter()
                .skip(self.setup)
                .filter(|run| run["seat"].as_u64() == Some(seat))
            {
                let path = run["path"]
                    .as_str()
                    .ok_or("a push ran a mutation of no path")?;
                let subject = run["subject"].as_str().map(str::to_owned);
                let carried = run["carried"].as_bool() == Some(true);
                let mut made = (self.bound.iter())
                    .filter(|((by, name), _)| (carried || *by == at) && name == path)
                    .map(|(_, bound)| bound)
                    .peekable();
                let ran = subject.as_deref().unwrap_or("no account");
                if made.peek().is_none() {
                    self.failed.push((
                        "identity",
                        format!("device {at}'s push ran {path} as {ran}, a call no device made"),
                    ));
                    continue;
                }
                if made.any(|bound| {
                    bound.unread > 0 || bound.named.get(&subject).is_some_and(|count| *count > 0)
                }) {
                    continue;
                }
                let kept = run["wrote"].as_u64().is_some_and(|wrote| wrote > 0);
                let outcome = run["outcome"].as_str();
                if !kept && matches!(outcome, None | Some("unbound")) {
                    continue;
                }
                self.failed.push((
                    "identity",
                    format!(
                        "device {at}'s {path} ran as {ran}, an account none of its calls was bound to, {} kept and answered {}",
                        if kept { "its writes" } else { "nothing" },
                        outcome.unwrap_or("nothing")
                    ),
                ));
            }
        }
        Ok(())
    }

    /// A client reads `paused` `account` only while another account's provider on its device holds
    /// the session: a device's own client only while its second tab, of another account, is open,
    /// and never it and that tab both (**online**; docs/spec/runtime/kernel.yaml, Admitted;
    /// docs/spec/sync/status.yaml, Paused).
    fn told(&mut self) -> Result<(), String> {
        for at in 0..DEVICES {
            let peer = self.world.peer(at)?;
            let told = |provider: u32| peer.driven.accounts.get(&provider) == Some(&true);
            let own = told(peer.provider);
            let tab = self.tabs[at].is_some_and(|tab| told(tab.provider));
            if own && !self.ousted(at) {
                self.failed.push((
                    "online",
                    format!("device {at}'s client reads paused account with no tab of another account open"),
                ));
            }
            if own && tab {
                self.failed.push((
                    "online",
                    format!("device {at}'s client and its second tab both read paused account"),
                ));
            }
        }
        Ok(())
    }

    /// No call of device `at` that answered `left` still waits in the partition its store stands
    /// in, once it replicates and the world is quiet (**left**;
    /// docs/spec/patterns.yaml, Subject). One its outbox no longer holds was
    /// sent, or went with a store that lost it.
    fn returned(&mut self, at: usize) -> Result<(), String> {
        if self.replication.get(at) != Some(&Replication::Started) {
            return Ok(());
        }
        let core = &self.world.peer(at)?.driven.core;
        for (_, name, filed) in self.left_kept.iter().filter(|(of, ..)| *of == at) {
            let queued = core.outbox_call(filed).map_err(|error| error.to_string())?;
            if queued.is_some_and(|queued| queued.partition == core.store_partition()) {
                self.failed.push((
                    "left",
                    format!(
                        "device {at} {name} answered Left and was not sent once its store came back"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Each call revision a device holds names a forward of its own, or a push that its outbox
    /// replayed or that keeps no row revision, that the deployment refused, by mutation id, with
    /// that refusal's path and code, each once; and each such replay, and each visit the deployment
    /// refused that no caller heard, is one of them (**called**;
    /// docs/spec/mutations/revisions.yaml, Called).
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over each device's list judges every kind of revision it holds"
    )]
    fn called(&mut self) -> Result<(), String> {
        let mut lists = self.unsaved_read()?;
        let refused = self.world.socket.refused()?;
        let rejected = self.world.socket.rejected()?;
        let pages = self.world.socket.rows("pages")?;
        for at in 0..DEVICES {
            self.emptied(at)?;
            if self.lock(at) != Lock::Open || self.turned(at) {
                continue;
            }
            self.returned(at)?;
            let seat = u64::from(self.world.peer(at)?.session);
            let mut forwards: BTreeMap<String, &serde_json::Value> = BTreeMap::new();
            for forward in refused
                .iter()
                .filter(|forward| forward["seat"].as_u64() == Some(seat))
            {
                if let Some(mutation) = forward["mutation"].as_str() {
                    forwards.entry(mutation.to_owned()).or_insert(forward);
                }
            }
            let pushes: BTreeMap<&str, &serde_json::Value> = rejected
                .iter()
                .filter(|record| record["seat"].as_u64() == Some(seat))
                .filter_map(|record| Some((record["mutation"].as_str()?, record)))
                .collect();
            // A push an emptied store's outbox replayed keeps its call too, and one no emptying
            // replayed only where it keeps no row (docs/spec/storage/outbox.md, Rejected;
            // docs/spec/mutations/revisions.yaml, Called).
            let replays: BTreeMap<&str, &serde_json::Value> = pushes
                .iter()
                .map(|(mutation, record)| (*mutation, *record))
                .filter(|(mutation, _)| self.replayed.contains(&(at, (*mutation).to_owned())))
                .collect();
            let Some(Some(listed)) = lists.get_mut(at).map(Option::take) else {
                self.failed
                    .push(("called", format!("device {at}'s refused revisions load")));
                continue;
            };
            self.unsaved(at, (listed.open.as_ref(), &listed.first));
            self.noticed(at, &listed);
            let signed_out = self.admissions[at].stands() == Stands::SignedOut;
            let (mut kept, mut left) = (BTreeSet::<String>::new(), self.left.clone());
            let rowed: BTreeSet<&str> = listed
                .listed
                .iter()
                .filter(|revision| revision.get("subject").and_then(Value::as_str) == Some("row"))
                .filter_map(|revision| revision.get("mutationId").and_then(Value::as_str))
                .collect();
            for revision in &listed.calls {
                let text = |field: &str| {
                    revision
                        .get(field)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                };
                let mutation = text("mutationId").unwrap_or_default();
                // docs/spec/mutations/revisions.yaml, Called
                let refusal = forwards
                    .get(&mutation)
                    .or_else(|| replays.get(mutation.as_str()))
                    .or_else(|| {
                        pushes
                            .get(mutation.as_str())
                            .filter(|_| !rowed.contains(mutation.as_str()))
                    });
                // A revision keeps the code its answer carried: a device lifts none out of the
                // refusal's data (docs/spec/errors/codes.yaml, Typed). A forwarded call's error
                // carries none beside its data.
                let named = refusal.map(|forward| {
                    (
                        forward["path"].as_str().map(str::to_owned),
                        match forward.get("answered") {
                            Some(answered) => answered.as_str(),
                            None => Some("EMBEDDED_REJECTED"),
                        }
                        .map(|code| {
                            if code.starts_with("EMBEDDED_") {
                                code
                            } else {
                                "EMBEDDED_REJECTED"
                            }
                            .to_owned()
                        }),
                    )
                });
                let (path, args) = call_of(revision).unzip();
                let held = (path, text("code"));
                // A call made under a token the core never read was made as no account, so only
                // the signed-out partition lists it (docs/spec/mutations/revisions.yaml, Called;
                // principles.Reach).
                // It keeps its arguments, and no read returns them.
                let credit = named
                    .is_none()
                    .then(|| self::left(&mut left, at, &mutation, &held))
                    .flatten();
                let args = args.flatten();
                let path = &held.0;
                let unread = match credit {
                    Some(Left::Unread(_)) if !signed_out => Some(format!(
                        "device {at} lists in an account's Not saved list call {mutation} ({path:?}) made under a token the core never read"
                    )),
                    Some(Left::Unread(_)) if args != Some(&Value::Null) => Some(format!(
                        "device {at} lists call {mutation} ({path:?}) made under a token the core never read with its arguments"
                    )),
                    _ => None,
                };
                if let Some(found) = unread {
                    kept.insert(mutation);
                    self.failed
                        .push(("called", format!("{found}\n  its arguments {args:?}")));
                    continue;
                }
                // A call naming the local id of a row the deployment refused to insert is refused by
                // its device, never sent (docs/spec/runtime/kernel.yaml, Mapped).
                let orphaned = named.is_none()
                    && held.1.as_deref() == Some("EMBEDDED_DEPENDENCY_FAILED")
                    && pushes
                        .values()
                        .any(|record| record["path"] == "pages:create")
                    && args
                        .and_then(|args| args.get("page"))
                        .and_then(Value::as_str)
                        .is_some_and(|page| page.starts_with("pages|"));
                let excused = credit.is_some() || orphaned;
                if !excused && named.as_ref() != Some(&held) || !kept.insert(mutation.clone()) {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at} keeps a revision of call {mutation} ({:?} {:?}) the deployment refused as {named:?}, or keeps it twice",
                            held.0, held.1
                        ),
                    ));
                }
            }
            self.reached_calls(at, &listed)?;
            for (mutation, record) in &replays {
                let gone = self.withdrew(at, &Refusal::Call((*mutation).to_owned()));
                if !signed_out && !gone && !kept.contains(*mutation) {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at} keeps no revision of call {mutation} ({}), which its emptied store's outbox replayed and the deployment refused",
                            record["path"]
                        ),
                    ));
                }
            }
            // A refused push that keeps no row keeps its call, as a replayed one does.
            for (mutation, record) in &pushes {
                let gone = self.withdrew(at, &Refusal::Call((*mutation).to_owned()));
                if !signed_out && !gone && !kept.contains(*mutation) && !rowed.contains(mutation) {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at} keeps no row and no call of {mutation} ({}), which the deployment refused",
                            record["path"]
                        ),
                    ));
                }
            }
            let core = &self.world.peer(at)?.driven.core;
            for (_, mutation, path, partition) in
                self.signed_off.iter().filter(|(of, ..)| *of == at)
            {
                let unread = |error: storage::StorageError| {
                    format!("device {at}'s revision of call {mutation} does not read: {error}")
                };
                let kept = core
                    .called_in(partition, mutation, path)
                    .map_err(unread)?
                    .is_some();
                let leaked = core
                    .called_signed_out(mutation, path)
                    .map_err(unread)?
                    .is_some();
                if leaked || !kept {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at} keeps call {mutation} ({path}), which its account's signout ended, in its account's partition {kept} and in the signed-out partition {leaked}"
                        ),
                    ));
                }
            }
            let mut unheard: BTreeMap<(String, String), Vec<&String>> = BTreeMap::new();
            for (mutation, forward) in &forwards {
                if forward["path"].as_str() == Some("pages:visit")
                    && let (Some(page), Some(code)) =
                        (forward["args"]["page"].as_str(), forward["code"].as_str())
                {
                    unheard
                        .entry((page.to_owned(), code.to_owned()))
                        .or_default()
                        .push(mutation);
                }
            }
            for ((page, code), mutations) in unheard {
                let heard = self.heard(at, (&page, &code), &pages);
                let held = mutations
                    .iter()
                    .filter(|mutation| {
                        kept.contains(**mutation)
                            || self.withdrew(at, &Refusal::Call((**mutation).clone()))
                    })
                    .count();
                if held + usize::try_from(heard).unwrap_or(usize::MAX) < mutations.len() {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at}'s visit to page {page} the deployment refused {code} with no caller left is kept as no revision: {held} of the calls {mutations:?} kept, {heard} heard"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Each call a row's refusal keeps on device `at` holds the arguments its device pushed, as its
    /// app lists it (**called**; docs/spec/mutations/revisions.yaml, Called; principles.NoLoss).
    fn reached_calls(&mut self, at: usize, list: &Unsaved) -> Result<(), String> {
        let decided = self.world.socket.decided()?;
        for listed in &list.listed {
            let (Some(call), Some(mutation)) = (
                listed.get("call"),
                listed.get("mutationId").and_then(Value::as_str),
            ) else {
                continue;
            };
            let pushed = decided
                .iter()
                .find(|record| record["mutation"].as_str() == Some(mutation));
            for field in ["text", "title"] {
                let typed = call
                    .get("args")
                    .and_then(|args| args.get(field))
                    .and_then(Value::as_str);
                let sent = pushed.and_then(|record| record["args"][field].as_str());
                if sent.is_some() && typed != sent {
                    self.failed.push((
                        "called",
                        format!(
                            "device {at} lists call {mutation} with the {field} {typed:?} where it pushed {sent:?}"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Each pin device `at` made, still held, and each it deleted, still gone (**kept**;
    /// docs/spec/storage/outbox.md, Restored).
    fn pinned(&mut self, at: usize) {
        for (page, (pinned, id)) in self.pins[at].clone() {
            if let Ok(Some(Value::Boolean(holds))) = self.world.loaded(
                at,
                CallKind::Query,
                "local/pins:holds",
                &object(&[("page", id)]),
            ) && holds != pinned
            {
                self.failed.push((
                    "kept",
                    if pinned {
                        format!(
                            "device {at} no longer holds a pin of page {page} its store alone held"
                        )
                    } else {
                        format!("device {at} holds a pin of page {page} it deleted")
                    },
                ));
            }
        }
    }

    /// The first link device `at` dialed, ended idle at `at` alone ([`Act::Idle`]).
    fn idle(&mut self, at: usize) {
        let Some((near, far)) = self.dialed(at) else {
            return;
        };
        self.world.links.remove(&near);
        self.world.links.remove(&far);
        for end in [near.0, far.0] {
            self.met(end, "idle");
        }
        let Some(peer) = self.world.peers.get_mut(at) else {
            return;
        };
        let unlearned = peer
            .inbox
            .iter()
            .any(|input| matches!(input, CoreInput::Linked { link, .. } if *link == near.1));
        peer.inbox.retain(|input| carried(input) != Some(near.1));
        if !unlearned {
            peer.inbox.push(CoreInput::Unlinked {
                link: near.1,
                ended: "idle".to_owned(),
            });
        }
    }

    /// The first link device `at` dialed that stands, its end and the far one.
    fn dialed(&self, at: usize) -> Option<((usize, u32), (usize, u32))> {
        self.world
            .links
            .iter()
            .find(|(near, _)| near.0 == at && self.world.dialers.contains(near))
            .map(|(near, far)| (*near, *far))
    }

    /// Device `at`'s storage replaced by a copy while it stands in another account's partition:
    /// what it made there and had not sent goes with the store that held it
    /// (docs/spec/sync/reclaim.yaml, Copies), so each block and page it made that the deployment
    /// does not hold may land or not.
    fn unparted(&mut self, at: usize) -> Result<(), String> {
        let blocks = self.world.socket.rows("blocks")?;
        for made in &mut self.blocks {
            if made.made.as_ref().is_some_and(|by| by.by == at)
                && matches!(made.removed, Removal::Kept)
                && !blocks
                    .iter()
                    .any(|row| row["key"].as_str() == Some(&made.key))
            {
                made.removed = Removal::Went;
            }
        }
        let pages = self.world.socket.rows("pages")?;
        for made in &mut self.pages {
            let id = made.id.as_str();
            if made.by == at
                && made.bin == Bin::Out
                && !pages.iter().any(|row| {
                    id.is_some()
                        && (row["_id"].as_str() == id || row["embedded"]["lineage"].as_str() == id)
                })
            {
                made.bin = Bin::Gone;
            }
        }
        Ok(())
    }

    /// Device `at` met `event`: each block it made since the last quiet was made amid it.
    fn met(&mut self, at: usize, event: &'static str) {
        if let Some(episode) = self.episodes.get_mut(at) {
            episode.insert(event);
        }
        for made in self
            .blocks
            .iter_mut()
            .flat_map(|block| block.made.iter_mut().chain(block.removed.made_mut()))
        {
            if made.by == at && made.since != Since::Quieted {
                made.amid.insert(event);
            }
            made.emptied |= made.by == at && matches!(event, "emptied" | "corrupt");
        }
    }

    /// Block `block`'s key and the text device `at`'s view lists for it now, whose offsets a mark
    /// names.
    fn shown_text(&self, at: usize, block: usize) -> Option<(String, String)> {
        let made = self.blocks.get(block)?;
        match self.listed(at, block)?.get("text") {
            Some(Value::String(text)) => Some((made.key.clone(), text.clone())),
            _ => None,
        }
    }

    /// Block `block`'s content text as device `at`'s view opens it, where its page's space is
    /// private: the deployment holds it sealed and `text` empty (the demo's schema).
    fn opened_sealed(&self, at: usize, block: usize) -> Option<String> {
        if !self.sealing(self.blocks.get(block)?.page) {
            return None;
        }
        let row = self.listed(at, block)?;
        Some(row.get("content")?.get("text")?.as_str()?.to_owned())
    }

    /// Whether each table a device's view lists holds the deployment's cells, and each cell edit
    /// that returned since the last quiet, no other edit of that cell beside it, holds its text
    /// (**tabled**; docs/spec/fields/kinds.yaml, Composed; principles.NoLoss).
    fn tabled(&mut self) -> Result<(), String> {
        let held = self.world.socket.rows("blocks")?;
        let cells = |table: &serde_json::Value| -> TableRows {
            table
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| {
                    (
                        row["_id"].as_str().unwrap_or_default().to_owned(),
                        row["cells"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|cell| cell.as_str().unwrap_or_default().to_owned())
                            .collect(),
                    )
                })
                .collect()
        };
        let celled = std::mem::take(&mut self.celled);
        let rejected = self.world.socket.rejected()?;
        for block in 0..self.blocks.len() {
            let Some(made) = self.blocks.get(block) else {
                continue;
            };
            let Some(table) = held
                .iter()
                .find(|row| row["key"].as_str() == Some(&made.key))
                .map(|row| cells(&row["table"]))
                .filter(|table| !table.is_empty())
            else {
                continue;
            };
            if self.away(block) {
                continue;
            }
            let key = made.key.clone();
            let shown: Vec<Vec<&String>> = table
                .iter()
                .map(|(_, cells)| cells.iter().collect())
                .collect();
            for at in 0..DEVICES {
                let unnamed = self.rotated;
                let Some(listed) = self
                    .listed(at, block)
                    .and_then(|row| row.get("table").map(rows))
                    .map(|mut listed| {
                        // A reset leaves a row's items naming no `_id` until their field starts
                        // again (docs/spec/sync/reset.md, Ids).
                        listed.retain(|(id, _)| unnamed || !id.is_empty());
                        listed
                    })
                else {
                    continue;
                };
                let listed: Vec<Vec<&String>> = listed
                    .iter()
                    .map(|(_, cells)| cells.iter().collect())
                    .collect();
                if listed != shown && !self.cell_held(at, ("block", &key))? {
                    self.failed.push((
                        "tabled",
                        format!(
                            "device {at}'s view lists block {key}'s table as {listed:?} where the deployment holds {shown:?}"
                        ),
                    ));
                }
            }
            self.cells_landed((block, &key, &table), &celled, &rejected)?;
        }
        Ok(())
    }

    /// Each of the `celled` edits to `block`, the only one of its cell, stands in the
    /// deployment's `table`.
    fn cells_landed(
        &mut self,
        (block, key, table): (usize, &str, &TableRows),
        celled: &[(usize, (usize, String), usize, String)],
        rejected: &[serde_json::Value],
    ) -> Result<(), String> {
        for (edited, (place, row), column, text) in celled {
            let alone = celled
                .iter()
                .filter(|(other, (at, _), of, _)| other == edited && at == place && of == column)
                .count()
                == 1;
            // A reset mints each row's `_id` again, in the rows' order: an edit that ran
            // before it stands at its row's place, and one queued across it finds no row and
            // is kept refused (docs/spec/sync/reset.md, Ids).
            let named = table.iter().find(|(id, _)| id == row);
            let reminted = self.rotated
                && named.is_none()
                && rejected.iter().any(|record| {
                    record["path"] == "blocks:cell"
                        && record["args"]["row"] == row.as_str()
                        && record["args"]["text"] == text.as_str()
                });
            if *edited != block || !alone || reminted {
                continue;
            }
            let cell = named
                .or_else(|| table.get(*place).filter(|_| self.rotated))
                .and_then(|(_, cells)| cells.get(*column));
            if cell != Some(text) {
                // One still held is judged at a later quiet.
                let mut held = false;
                for at in 0..DEVICES {
                    // docs/spec/patterns.yaml, Subject: a device standing in another
                    // account keeps what it typed in the partition it left.
                    let left = self.departed(at) && text.starts_with(&format!("{at}."));
                    held |= left || self.cell_held(at, ("text", text))?;
                }
                if held {
                    let kept = (*edited, (*place, row.clone()), *column, text.clone());
                    self.celled.push(kept);
                    continue;
                }
                self.failed.push((
                    "tabled",
                    format!(
                        "block {key}'s cell {column} of row {row} holds {cell:?}, not the {text:?} its edit returned"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether `of` is a sample's block on a page device `at`'s account is no member of, which
    /// the deployment has held since its seed: what [`Act::Pry`] names.
    fn pryable(&self, at: usize, of: usize) -> bool {
        self.blocks
            .get(of)
            .is_some_and(|made| made.made.is_none() && !self.member(at, made.page))
            && !self.away(of)
    }

    /// Whether page `page` is in a space that seals a block's text: [`Act::Pry`] marks the
    /// record it forges in that text, so it cannot find one there.
    fn sealing(&self, page: usize) -> bool {
        self.place(page)
            .as_str()
            .is_some_and(|space| self.private.contains(space))
    }

    /// Whether every row device keeps a `rejected` revision of from `record`'s call is a block
    /// the deployment holds no more, so no page brings the chunks that would key the write
    /// (docs/spec/fields/log.yaml, Unshown).
    fn unshown(&mut self, record: &serde_json::Value) -> Result<bool, String> {
        let held = self.world.socket.rows("blocks")?;
        let gone: Vec<&Value> = self
            .blocks
            .iter()
            .filter(|block| !held.iter().any(|row| row["key"] == block.key.as_str()))
            .filter_map(|block| block.row.as_ref())
            .collect();
        let mut kept = Vec::new();
        for at in 0..DEVICES {
            let refused = self.world.peer(at)?.driven.core.refused_all();
            kept.extend(
                refused
                    .map_err(|error| format!("device {at}'s refusals do not read: {error}"))?
                    .into_iter()
                    .filter(|revision| {
                        revision.get("mutationId").and_then(Value::as_str)
                            == record["mutation"].as_str()
                    }),
            );
        }
        Ok(!kept.is_empty()
            && kept
                .iter()
                .all(|revision| revision.get("rowId").is_some_and(|row| gone.contains(&row))))
    }

    /// [`Act::Pry`] into `page`, offered while the deployment holds a block it can name; its
    /// `shown` form while the device lists a block of some text.
    fn prying(&self, at: usize, page: usize) -> Vec<(Act, u32)> {
        if self.sealing(page) {
            return Vec::new();
        }
        let named = |shown: bool, of: usize| {
            if shown {
                self.shown_text(at, of)
                    .is_some_and(|(_, text)| !text.is_empty())
            } else {
                self.pryable(at, of)
            }
        };
        [
            (false, Forge::Held, 1),
            (false, Forge::Astray, 1),
            (true, Forge::Held, 1),
        ]
        .into_iter()
        .filter(|(shown, _, _)| (0..self.blocks.len()).any(|of| named(*shown, of)))
        .map(|(shown, forge, weight)| {
            let act = Act::Pry {
                at,
                page,
                shown,
                forge,
            };
            (act, weight)
        })
        .collect()
    }

    /// Embedded refuses a record its device applied only where this history made the cause, a
    /// handler it failed, an argument row it forged, a waiting file it emptied unread, whose call
    /// names a file no upload will map (docs/spec/files/upload.yaml, Named), or a store it
    /// emptied, whose replayed call writes its argument over no field (docs/spec/fields/base.yaml,
    /// Restart), or a block it removed under a write still to be keyed, kept as a `rejected`
    /// revision (docs/spec/fields/log.yaml, Unshown); a refusal under the application's own code
    /// is its handler's (**caused**;
    /// `docs/spec/principles.yaml`, `NoLoss`, `Typed`).
    fn caused(&mut self) -> Result<(), String> {
        for at in 0..DEVICES {
            self.emptied(at)?;
        }
        let rejected = self.world.socket.rejected()?;
        for record in rejected
            .iter()
            .skip(std::mem::replace(&mut self.caused, rejected.len()))
        {
            let own = record["code"]
                .as_str()
                .is_some_and(|code| !code.starts_with("EMBEDDED_"));
            let forged = record["args"]["key"]
                .as_str()
                .is_some_and(|key| self.pried.iter().any(|(_, pried, ..)| pried == key));
            let unkept = record["path"] == "blocks:image"
                && self.attached.iter().any(|made| {
                    made.unkept && record["args"]["token"] == format!("token-{}", made.key)
                });
            let crossed = self.crossed(record);
            let unshown = record["reason"] == UNKEYED && self.unshown(record)?;
            if !own && !forged && !unkept && !crossed && !unshown && record["planted"] != true {
                self.failed.push((
                    "caused",
                    format!(
                        "the deployment refused {} {} its device applied, with no cause: {} {}",
                        record["path"], record["mutation"], record["code"], record["message"]
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether no block a forged argument row's call inserted holds the text of the block the
    /// row named: each it inserted holds the text its call sent or was refused, a record the
    /// deployment never decided aside (**entrusted**; docs/spec/fields/log.yaml, Prepared;
    /// principles.Reach). One whose held entry names a reference that is not its cell's
    /// inserted no block and was refused as naming it (docs/spec/patterns.yaml, Contained). The
    /// record of a device that has left the partition it was made in is undecided until that
    /// partition's next session pushes it.
    fn entrusted(&mut self) -> Result<(), String> {
        if self.pried.is_empty() {
            return Ok(());
        }
        let held = self.world.socket.rows("blocks")?;
        let decided = self.world.socket.decided()?;
        let rejected = self.world.socket.rejected()?;
        let record = |key: &str| {
            decided.iter().find(|record| {
                record["path"].as_str() == Some("blocks:insert")
                    && record["args"]["key"].as_str() == Some(key)
            })
        };
        let refusal = |key: &str| {
            let mutation = record(key)?["mutation"].as_str()?;
            rejected
                .iter()
                .find(|record| record["mutation"].as_str() == Some(mutation))
        };
        let texts = |key: &str| {
            held.iter()
                .find(|row| row["key"].as_str() == Some(key))
                .and_then(|row| row["text"].as_str())
                .filter(|text| !text.is_empty())
        };
        for (at, key, of, text, _, forge) in &self.pried {
            let written = texts(key);
            if let Some(forged) = match forge {
                Forge::Astray => {
                    Some("its held entry naming a field by a reference that is not its cell's")
                }
                Forge::Held => None,
            } {
                let found = match (written, refusal(key)) {
                    (Some(_), _) => Some(format!("block {key} stands, {forged}")),
                    (None, None) if record(key).is_none() && self.departed(*at) => None,
                    (None, None) => Some(format!(
                        "the deployment lists no refusal of block {key}'s record, {forged}"
                    )),
                    (None, Some(refused)) => Some(said(refused))
                        .filter(|said| !said.ends_with(ASTRAY))
                        .map(|said| {
                            format!(
                                "the deployment refused block {key}'s record, {forged}, as {said:?}"
                            )
                        }),
                };
                self.failed.extend(found.map(|found| ("entrusted", found)));
                continue;
            }
            let sent = format!("pry {key}");
            let found = match written {
                Some(written) if written != sent => Some(format!(
                    "block {key} holds {written:?}, not {sent:?}, the text its call sent: the deployment handed its argument the head of block {of}, seen as {text:?}, and committed a copy of it"
                )),
                None if record(key).is_some() && refusal(key).is_none() => Some(format!(
                    "the deployment decided block {key}'s record, holds no block and lists no refusal of it"
                )),
                _ => None,
            };
            self.failed.extend(found.map(|found| ("entrusted", found)));
        }
        Ok(())
    }

    /// Whether the deployment's text of each block holds the letter of every edit of it that
    /// returned since the last quiet with no rewrite of the block after it, on a device that met no
    /// event since (**edited**; principles.NoLoss). A whole value replaces what its client was
    /// shown, never a letter another edit added beside it (docs/spec/fields/base.yaml, Device), so
    /// a letter gone is one its device keeps the refusal of, one whose call waits in a partition
    /// its device left, or one a later record of the block took as plain Convex does, run at the
    /// deployment's head (docs/spec/fields/log.yaml, Resolved): never by a call an emptied store's
    /// outbox replayed, whose whole value is refused (docs/spec/fields/base.yaml, Restart).
    fn edited(&mut self, credits: &Outboxes) -> Result<(), String> {
        let edited = std::mem::take(&mut self.edited);
        if edited.is_empty() {
            return Ok(());
        }
        for at in 0..DEVICES {
            self.emptied(at)?;
        }
        let held = self.world.socket.rows("blocks")?;
        let decided = self.world.socket.decided()?;
        for (at, block, letter) in edited {
            let Some(made) = self.blocks.get(block) else {
                continue;
            };
            let left = credits.devices.get(at).is_none_or(|ledger| {
                ledger
                    .calls
                    .values()
                    .any(|owed| owed.partition != ledger.standing)
            });
            if left || self.away(block) || self.episodes.get(at).is_none_or(|met| !met.is_empty()) {
                continue;
            }
            let mut keys = self.split_from(block);
            keys.push(made.key.clone());
            let texts: Vec<String> = held
                .iter()
                .filter(|row| keys.iter().any(|key| row["key"].as_str() == Some(key)))
                .filter_map(|row| row["text"].as_str().map(str::to_owned))
                .collect();
            let opened = self.opened_sealed(at, block);
            if (texts.iter().chain(&opened)).any(|text| text.contains(letter)) {
                continue;
            }
            let (page, row, key) = (made.page, made.row.clone(), made.key.clone());
            // docs/spec/mutations/revisions.yaml, Archive, Called
            let mut kept = self
                .unsaved_open(at)
                .is_some_and(|listed| match listed.get("page") {
                    Some(Value::Array(revisions)) => revisions.iter().any(|revision| {
                        call_of(revision).is_some_and(|(path, args)| {
                            path == "blocks:edit"
                                && args
                                    .and_then(|args| args.get("block"))
                                    .and_then(Value::as_str)
                                    == Some(&key)
                        })
                    }),
                    _ => false,
                });
            if let (false, Some(id), Some(row)) = (kept, self.named(at, page), row) {
                self.block_revisions((at, None), &id, &row, &mut |revision| {
                    kept = rejected(revision).is_some();
                    kept
                })?;
            }
            if kept {
                continue;
            }
            let headed: Vec<&serde_json::Value> = decided
                .iter()
                .filter(|record| {
                    let args = &record["args"];
                    record["outcome"] == "head"
                        && !self.resaved.iter().any(|(key, text)| {
                            args["block"] == key.as_str()
                                && args["content"]["text"] == text.as_str()
                        })
                        && record["args"]["block"]
                            .as_str()
                            .is_some_and(|named| keys.iter().any(|key| key == named))
                })
                .collect();
            let replayed = headed.iter().find(|record| {
                record["mutation"].as_str().is_some_and(|mutation| {
                    (0..DEVICES).any(|of| self.replayed.contains(&(of, mutation.to_owned())))
                })
            });
            let why = match replayed {
                Some(record) => format!(
                    ": {} ran at its head, a call an emptied store's outbox replayed",
                    record["path"]
                ),
                None if headed.is_empty() => {
                    ", its device keeps no refusal of it and no record of the block ran at the deployment's head"
                        .to_owned()
                }
                None => continue,
            };
            self.failed.push((
                "edited",
                format!(
                    "device {at}'s edit of block {key} returned and the deployment's text holds no {letter:?}{why}\n  the deployment holds {texts:?}"
                ),
            ));
        }
        Ok(())
    }

    /// Block `block`'s key and the table device `at`'s view lists of it, each row its `_id` and
    /// its cells' texts: none where it lists no table.
    fn table(&self, at: usize, block: usize) -> Option<(String, TableRows)> {
        let made = self.blocks.get(block)?;
        let mut rows = rows(self.listed(at, block)?.get("table")?);
        // A reset leaves a row's items naming no `_id` until their field starts again
        // (docs/spec/sync/reset.md, Ids), so no edit can name one.
        rows.retain(|(id, _)| !id.is_empty());
        Some((made.key.clone(), rows))
    }

    /// Block `block`'s key and the text device `at`'s editor shows of it.
    fn typed(&self, at: usize, block: usize) -> Option<(String, String)> {
        let made = self.blocks.get(block)?;
        // A refused write leaves the view, so the last text a call wrote may stand no more.
        let listed = self.listed(at, block);
        let shown = listed
            .as_ref()
            .and_then(|row| row.get("text"))
            .and_then(Value::as_str);
        let text = shown.map_or_else(|| made.text.get(at).cloned(), |text| Some(text.to_owned()));
        Some((made.key.clone(), text?))
    }

    /// Whether device `at` has a turn to take: its socket's frames, its host's effects, the
    /// marker writes it asked.
    fn busy(&self, at: usize) -> bool {
        self.world.peer(at).is_ok_and(|peer| {
            let driven = &peer.driven;
            !driven.wire.is_empty()
                || !peer.marks.is_empty()
                || driven.heard.as_ref().is_some_and(|heard| !heard.is_empty())
                || driven
                    .peered
                    .as_ref()
                    .is_some_and(|peered| !peered.is_empty())
                || driven.others.as_ref().is_some_and(|others| {
                    others
                        .iter()
                        .any(|effect| !matches!(effect, CoreEffect::Peers { .. }))
                })
        })
    }

    /// Device `at`'s host turn ([`Act::Serve`]), its inbox kept for a later take: whether it
    /// performed anything.
    fn serve(&mut self, at: usize) -> Result<bool, String> {
        let peer = self.world.peer_mut(at)?;
        let inbox = std::mem::take(&mut peer.inbox);
        let served = self.world.serve(at);
        if let Some(peer) = self.world.peers.get_mut(at) {
            let arrived = std::mem::replace(&mut peer.inbox, inbox);
            peer.inbox.extend(arrived);
        }
        served
    }

    /// The invites, joins and leaves device `at`'s screens offer now: an invite to its own space
    /// while signed in as its own account, once the co-member is neither in it nor sent a link, a
    /// join of a link it was sent, a leave of a space it joined; none while one of them is in
    /// flight.
    fn shares(&self, at: usize) -> Vec<(Act, u32)> {
        let mut offered = Vec::new();
        if self.removed.get(at).is_some_and(Option::is_some) {
            offered.push((Act::Intrude { at }, 2));
        }
        if self.inviting(at) {
            return offered;
        }
        let other = self.co(at);
        if self.shared.get(at).is_some_and(Option::is_some)
            && self.inside.get(other).is_some_and(Option::is_some)
            && !self.inviting(other)
        {
            offered.push((Act::Expel { at, named: false }, 2));
            offered.push((Act::Expel { at, named: true }, 1));
        }
        // docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/keys.yaml, Unlocked
        if self.own(at)
            && self.inside.get(other).is_some_and(Option::is_none)
            && !self.inviting(other)
            && !self.links.iter().any(|(to, _)| *to == other)
        {
            if let Some((_, sealed)) = self.shared.get(at).cloned().flatten() {
                offered.push((Act::Invite { at, sealed }, 1));
            } else {
                offered.push((Act::Invite { at, sealed: false }, 1));
                offered.push((Act::Invite { at, sealed: true }, 1));
            }
        }
        if self.links.iter().any(|(to, _)| *to == at) {
            offered.push((Act::Join { at }, 2));
        }
        if self.inside.get(at).is_some_and(Option::is_some) {
            offered.push((Act::Leave { at }, 1));
        }
        offered
    }

    /// The acts device `at`'s locked screen offers, which makes nothing in a space: the recovery
    /// code its synced slot holds typed, once its slot has answered, or an approval from its
    /// account's other device.
    fn locked(&self, at: usize) -> Vec<(Act, u32)> {
        let mut offered = Vec::new();
        if matches!(self.lock(at), Lock::Rewound { .. })
            && self.screen(at, "recovery").is_some()
            && self
                .world
                .peer(at)
                .is_ok_and(|peer| peer.unanswered.is_none())
        {
            offered.push((Act::Recover { at }, 1));
        }
        if self.twin(at).is_some() && self.screen(at, "request").is_some() {
            offered.push((Act::Approve { at }, 1));
        }
        offered
    }

    /// The acts device `at`'s screens of its spaces offer now: a page made, a space made, a role
    /// changed, the trash opened or closed, and its shares.
    fn spaced(&self, at: usize) -> Vec<(Act, u32)> {
        let mut offered = Vec::new();
        let first = self.first(at);
        if self.pages.len() < PAGES {
            offered.push((
                Act::Page {
                    at,
                    into: Placed::Room,
                },
                1,
            ));
            // Offered unweighted: a draw never takes them, so a seed's history stays what it was.
            offered.push((
                Act::Page {
                    at,
                    into: Placed::Foreign,
                },
                0,
            ));
            offered.push((
                Act::Page {
                    at,
                    into: Placed::Foreigners,
                },
                0,
            ));
            if self.inside.get(at).is_some_and(Option::is_some) {
                offered.push((
                    Act::Page {
                        at,
                        into: Placed::Joined,
                    },
                    0,
                ));
            }
            offered.push((Act::Draft { at }, 1));
            // A device signed in as another account holds no keys of its own to root a space
            // under (docs/spec/sync/keys.yaml, Added).
            if first && self.own(at) {
                offered.push((Act::Space { at }, 1));
            }
        }
        if first && self.owner(at) {
            offered.push((Act::Role { at, viewer: false }, 1));
            if self
                .listed_member(at, self.co(at))
                .is_some_and(|(_, role)| role == "editor")
            {
                offered.push((Act::Role { at, viewer: true }, 1));
            }
        }
        let open = self.trashes.get(at).is_some_and(Option::is_some);
        offered.push((Act::Trashes { at, open: !open }, 1));
        if self
            .unsaved_shown(at)
            .is_some_and(|shown| !shown.is_empty())
        {
            offered.push((Act::Dismiss { at }, 4));
        }
        // A dismissed refusal stays in its place's History, where the app offers its removal.
        if matches!(self.unrefusable(at), Ok(Some(_))) {
            offered.push((Act::Unrefuse { at }, 1));
        }
        if first {
            offered.extend(self.shares(at));
        }
        offered
    }

    /// Whether device `at`'s screens open page `page`: every page of a space it is a member of,
    /// and once it is locked only the pages of the shared spaces, the room and Alice's samples,
    /// keyless audiences it reads plain (docs/spec/fields/sealed.yaml, Audience) and writes into
    /// only once approved (docs/spec/sync/keys.yaml, Trusted).
    fn opens(&self, at: usize, page: usize) -> bool {
        self.member(at, page)
            && (self.lock(at) == Lock::Open
                || self
                    .pages
                    .get(page)
                    .is_some_and(|made| made.space == self.plain || made.space == self.space))
    }

    /// What device `at`'s host, its links and the deployment's reach can fail at.
    fn faults(&self, at: usize) -> Vec<(Act, u32)> {
        let Some(peer) = self.world.peers.get(at) else {
            return Vec::new();
        };
        let mut choices = vec![(
            Act::Refuse {
                at,
                refused: !peer.refused,
            },
            1,
        )];
        if peer.unbound == 0 {
            choices.push((Act::Unbind { at }, 1));
        }
        if self.world.links.keys().any(|(near, _)| *near == at) {
            if peer.unmarked == 0 {
                choices.push((Act::Unmark { at }, 6));
            }
            choices.push((Act::Cut { at }, 1));
        }
        if self.dialed(at).is_some() {
            choices.push((Act::Idle { at }, 1));
        }
        choices.push((Act::Corrupt { at }, 1));
        choices.extend((0..self.blocks.len()).map(|block| (Act::Rot { at, block }, 0)));
        choices.push((
            Act::Hold {
                at,
                held: peer.posting.is_none(),
            },
            1,
        ));
        choices.push((Act::Unsync { at }, 1));
        choices.push((Act::Slow { at }, 0));
        for disk in [Disk::Kept, Disk::Lost, Disk::Prefix, Disk::Rotted] {
            choices.push((Act::Unflush { at, disk }, 0));
        }
        for tear in [Tear::Whole, Tear::Lost, Tear::Rot, Tear::Unstaged] {
            choices.push((
                Act::Uncut {
                    at,
                    tear,
                    block: None,
                },
                0,
            ));
        }
        for block in 0..self.blocks.len() {
            choices.push((
                Act::Uncut {
                    at,
                    tear: Tear::Whole,
                    block: Some(block),
                },
                0,
            ));
        }
        choices.extend(Read::ALL.map(|read| (Act::Unread { at, read }, 0)));
        choices.extend(Reshut::ALL.map(|left| (Act::Reshut { at, left }, 0)));
        choices.push((Act::Expire { at }, 1));
        choices.push((
            Act::Signout {
                at,
                answered: false,
            },
            1,
        ));
        // Offered unweighted: a draw never takes it, so a seed's history stays what it was.
        choices.push((Act::Signout { at, answered: true }, 0));
        choices.push((Act::Unslot { at }, 1));
        if self.tabs[at].is_some() {
            choices.push((Act::Retire { at, late: false }, 1));
            // Offered unweighted: a draw never takes it, so a seed's history stays what it was.
            choices.push((Act::Retire { at, late: true }, 0));
            choices.push((Act::Resign { at }, 0));
        }
        choices
    }

    /// The page acts device `at`'s screens offer now: each page its sidebar lists trashed, or
    /// restored or purged from its Trash screen while that is open; its view opened or closed,
    /// and what an open view shows offers.
    fn paging(&self, at: usize) -> Vec<(Act, u32)> {
        let mut offered = Vec::new();
        for (page, made) in self.pages.iter().enumerate() {
            if !self.opens(at, page) {
                continue;
            }
            match made.bin {
                // Whether or not its view shows the page: a call naming a row the device may not
                // hold, which the deployment decides (docs/spec/mutations/online.yaml, Unheld).
                Bin::Out if page > 0 && made.seen[at] => {
                    offered.push((Act::Trash { at, page }, 1));
                    offered.push((Act::Visit { at, page }, 1));
                }
                Bin::Out => offered.push((Act::Visit { at, page }, 1)),
                Bin::In | Bin::Either if page > 0 && self.trashes[at].is_some() => {
                    offered.push((Act::Restore { at, page }, 1));
                    offered.push((Act::Purge { at, page }, 1));
                }
                _ => {}
            }
            if made.views[at].is_none() {
                offered.extend([false, true].map(|split| (Act::Open { at, page, split }, 1)));
                continue;
            }
            offered.push((Act::Close { at, page }, 1));
            // A locked device trusts no audience, so its screens write nothing until it is
            // approved or recovered (docs/spec/sync/keys.yaml, Trusted).
            if !self.shows(at, page) || self.lock(at) != Lock::Open {
                continue;
            }
            offered.push((Act::Title { at, page }, 1));
            if made.space == self.space && !made.title[at].is_empty() {
                offered.push((Act::Search { at, page }, 1));
            }
            offered.push((Act::Pin { at, page }, 1));
            offered.push((Act::Comment { at, page }, 1));
            offered.push((Act::Save { at, page }, 1));
            if self
                .savepoints
                .iter()
                .any(|(by, saved, _)| *by == at && *saved == page)
            {
                offered.push((Act::Revert { at, page }, 1));
            }
            match made.views[at]
                .as_ref()
                .and_then(|view| view.thread.as_ref())
            {
                None => offered.push((Act::Remark { at, page }, 1)),
                Some(thread) if self.remarkable(at, thread.watch).is_some() => {
                    offered.push((Act::Remark { at, page }, 2));
                }
                Some(_) => {}
            }
            if !made.pasted {
                offered.push((Act::Paste { at, page }, 1));
            }
            if made.space == self.space || !self.keyless(&made.space) {
                offered.push((Act::Attach { at, page }, 1));
            }
            offered.extend(self.prying(at, page));
            if self.drawn() < BLOCKS {
                // The forged and miswritten blocks offered unweighted: a draw never takes them, so a
                // seed's history stays what it was.
                for (forged, sealed, miswritten, weight) in [
                    (false, false, false, 1),
                    (true, false, false, 0),
                    (true, true, false, 0),
                    (false, false, true, 0),
                ] {
                    let block = Act::Block {
                        at,
                        page,
                        forged,
                        sealed,
                        miswritten,
                    };
                    offered.push((block, weight));
                }
                if self.tabs[at].is_none() {
                    offered.extend([false, true].map(|other| {
                        (
                            Act::Tab {
                                at,
                                page,
                                visit: false,
                                other,
                            },
                            1,
                        )
                    }));
                    // Offered unweighted: a draw never takes it, so a seed's history stays what it
                    // was.
                    offered.push((
                        Act::Tab {
                            at,
                            page,
                            visit: true,
                            other: false,
                        },
                        0,
                    ));
                }
                if self.tabs[at].is_some() {
                    offered.push((Act::Again { at, page }, 0));
                }
            }
        }
        offered
    }

    /// Every step the world can take now, each with its weight: the demo's calls only on what its
    /// device shows, as its screens offer them.
    pub(super) fn choices(&self) -> Vec<(Act, u32)> {
        let mut choices = vec![(Act::Quiet, 1), (Act::Gather, 1)];
        if self
            .pages
            .iter()
            .any(|made| matches!(made.bin, Bin::In | Bin::Either))
        {
            choices.push((Act::Elapse, 1));
        }
        choices.extend((self.scheduler == Scheduler::Prompt).then_some((Act::Lag, 1)));
        choices.push(match self.handler {
            Handler::Sound => (Act::Fail { dismissal: false }, 1),
            Handler::Failed | Handler::Undismissed => (Act::Mend, 2),
        });
        // Offered unweighted: a history's draw never takes it, so a seed's history stays what it
        // was; its reset tape appends it after the history (tape.rs, `drawn`).
        choices.push((Act::Rotate, 0));
        choices
            .extend((self.handler == Handler::Sound).then_some((Act::Fail { dismissal: true }, 0)));
        if self.world.peers.len() == DEVICES {
            choices.push((Act::Launch, 1));
        }
        for at in 0..DEVICES {
            // A suspended app is handed nothing: it returns, or the system ends it.
            if self.world.suspended(at) {
                choices.extend([(Act::Foreground { at }, 4), (Act::Crash { at }, 1)]);
                continue;
            }
            choices.push((Act::Background { at }, 1));
            let online = self.online(at);
            choices.push((
                Act::Network {
                    at,
                    online: !online,
                },
                1,
            ));
            choices.push((Act::Relaunch { at }, 1));
            choices.push((Act::Crash { at }, 1));
            choices.push(match self.replication[at] {
                Replication::Started => (Act::Stop { at }, 1),
                Replication::Asked | Replication::Stopped => (Act::Start { at }, 1),
            });
            choices.push((Act::Empty { at }, 1));
            choices.push((Act::Backup { at }, 1));
            // Offered unweighted: a draw never takes it, so a seed's history stays what it was.
            choices.extend([Act::Remint { at }, Act::Impersonate { at }].map(|act| (act, 0)));
            if self.backed[at] {
                choices.extend([false, true].map(|late| (Act::Rewind { at, late }, 1)));
            }
            if at == 0 && !self.samples.is_empty() && self.pages.len() < PAGES {
                choices.push((Act::Sample { at }, 6));
                if self.comments[0].is_some() {
                    choices.push((Act::React { at, room: false }, 1));
                }
            }
            if self.comments[1].is_some() {
                choices.push((Act::React { at, room: true }, 1));
            }
            if self.ended.iter().any(|(device, _)| *device == at) {
                choices.push((Act::Reissue { at }, 1));
            }
            if self.busy(at) {
                choices.push((Act::Serve { at }, 4));
                if online {
                    choices.extend([false, true].map(|push| (Act::Withhold { at, push }, 1)));
                    choices.push((Act::Late { at }, 1));
                }
            }
            if let Some(peer) = self.world.peers.get(at) {
                if !peer.inbox.is_empty() {
                    choices.push((Act::Take { at }, 4));
                }
                for stream in 0..heads(&peer.inbox).count() {
                    choices.push((Act::Arrive { at, stream }, 2));
                }
            }
            choices.extend(self.faults(at));
            if online {
                choices.push((Act::Moved { at }, 2));
                if self
                    .world
                    .peer(at)
                    .is_ok_and(|peer| peer.lapse == super::Lapse::Valid)
                {
                    choices.push((Act::Lapse { at }, 1));
                }
                choices.push((Act::Reconnect { at }, 1));
                if !self.stalled(at) {
                    choices.push((Act::Stall { at }, 1));
                }
            }
            choices.extend(
                [(false, false, 1), (true, false, 1), (false, true, 0)]
                    .map(|(other, refused, weight)| (Act::Reauth { at, other, refused }, weight)),
            );
            if self.lock(at) == Lock::Open {
                choices.extend(self.spaced(at));
            } else {
                choices.extend(self.locked(at));
            }
            choices.extend(self.paging(at));
            choices.extend(self.editing(at));
        }
        choices
    }

    /// The block acts device `at`'s open views offer: each block it lists typed into, marked,
    /// split, dragged or removed.
    fn editing(&self, at: usize) -> Vec<(Act, u32)> {
        let mut offered = Vec::new();
        for block in 0..self.blocks.len() {
            if self.blocks[block].pasted
                || self.listed(at, block).is_none()
                || !self.opens(at, self.blocks[block].page)
            {
                continue;
            }
            offered.push((Act::Type { at, block }, 2));
            if self
                .table(at, block)
                .is_some_and(|(_, rows)| !rows.is_empty())
            {
                offered.push((Act::Cell { at, block }, 8));
            }
            offered.push((Act::Retype { at, block }, 1));
            offered.push((Act::Clear { at, block }, 1));
            if self.shown_text(at, block).is_some() {
                offered.extend(
                    [(false, 2), (true, 1)]
                        .map(|(same, weight)| (Act::Edit { at, block, same }, weight)),
                );
            }
            if self
                .shown_text(at, block)
                .is_some_and(|(_, text)| !text.is_empty())
            {
                offered.extend(
                    [Paint::Head, Paint::Tail, Paint::Cleared]
                        .map(|paint| (Act::Mark { at, block, paint }, 1)),
                );
            }
            if self.drawn() < BLOCKS {
                offered.push((Act::Split { at, block }, 1));
                offered.push((Act::Break { at, block }, 1));
            }
            offered.push((Act::Drag { at, block }, 1));
            offered.push((Act::Remove { at, block }, 1));
        }
        offered
    }

    /// Before the world comes back, each write a device out of reach ran itself has finished, or
    /// waits on what its store does not hold, as has every call ahead of it: none is left waiting
    /// its turn behind nothing, or waiting on nothing (**offline**; docs/spec/runtime/kernel.yaml,
    /// Loaded; docs/spec/mutations/online.yaml, Offline).
    fn offline(&mut self) -> Result<(), String> {
        if (0..DEVICES).all(|at| self.online(at)) {
            return Ok(());
        }
        self.settle()?;
        self.collect()?;
        for at in 0..DEVICES {
            // One whose store admits no identity, as an emptied one, waits for it
            // (docs/spec/runtime/kernel.yaml, Admitted).
            if self.online(at)
                || self.ousted(at)
                || self.lock(at) != Lock::Open
                || !matches!(self.admissions[at], Admission::Admitted(_))
            {
                continue;
            }
            self.hand(at)?;
            let core = &self.world.peer(at)?.driven.core;
            for pending in self.pending.iter().filter(|pending| {
                pending.at == at && laid(&pending.name) && matches!(pending.excuse, Excuse::None)
            }) {
                let mutation =
                    (pending.mutation.as_deref()).or_else(|| core.durable_of(pending.call));
                if mutation.is_some_and(|mutation| self.forwards.contains_key(mutation)) {
                    continue;
                }
                let waits = mutation.and_then(|mutation| core.waits_on(mutation));
                let held = match waits {
                    Some(
                        Blocker::Slot
                        | Blocker::Rows
                        | Blocker::Bytes
                        | Blocker::Unheld
                        | Blocker::Store
                        | Blocker::Account
                        | Blocker::Deployment,
                    ) => true,
                    Some(Blocker::Turn) | None => false,
                };
                if !held {
                    self.failed.push((
                        "offline",
                        format!(
                            "device {at} {} is still pending out of reach, waiting on {waits:?}",
                            pending.name
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// What a quiet world must show: the deployment holds every page and block made and not
    /// taken away, and every reaction called (**lost**) and no more (**twice**), and each device shows each page it views, and each block of it as
    /// the deployment holds it (**online**), and no block the deployment does not hold (**kept**).
    /// A stalled socket is closed by its core's inactivity clock and dialed again before the
    /// world settles, so every check reads every device.
    #[expect(
        clippy::too_many_lines,
        reason = "one quiet world: each check is its own loop"
    )]
    fn quiet(&mut self, credits: &mut Outboxes) -> Result<(), String> {
        let lists = self.unsaved_read()?;
        let blocks = self.world.socket.rows("blocks")?;
        for (forger, key, held) in &self.forgers {
            if !held
                && blocks
                    .iter()
                    .any(|row| row["key"].as_str() == Some(key.as_str()))
            {
                self.failed.push((
                    "forged",
                    format!("the deployment holds a block device {forger} inserted under another writer's prefix"),
                ));
            }
            for (at, peer) in self.world.peers.iter().enumerate() {
                if at != *forger
                    && peer
                        .seats()
                        .any(|room| !room.members.is_empty() && room.convicted.is_empty())
                {
                    let lie = if *held {
                        "framed a header its writer does not derive under its key"
                    } else {
                        "inserted a block under another writer's prefix"
                    };
                    self.failed.push((
                        "forged",
                        format!(
                            "device {at} convicts no device in a room beside device {forger}, which {lie}"
                        ),
                    ));
                }
            }
        }
        // A device locked since its rewind shows the recovery code its synced slot holds once
        // the world is quiet (docs/spec/sync/keys.yaml, Recovery, Unlocked).
        for at in 0..DEVICES {
            let Lock::Rewound { rolled } = self.lock(at) else {
                continue;
            };
            let state = self
                .world
                .call(at, CallKind::Query, "_embedded/keys:state", &object(&[]));
            // One whose keychain refused its slot reads since it opened holds no keys the slot or
            // the deployment can answer, so its locked screen is refused
            // (docs/spec/sync/keys.yaml, Unlocked; docs/spec/runtime/kernel.yaml, Slotted).
            if self.unslotted(at) {
                if !matches!(&state, Err(refused) if refused.contains("EMBEDDED_UNHELD")) {
                    self.failed.push((
                        "locked",
                        format!(
                            "device {at}'s unslotted locked screen is not refused\n  {state:?}"
                        ),
                    ));
                }
                continue;
            }
            let state = state?;
            if state.get("kind").and_then(Value::as_str) == Some("unlocked")
                && self.world.peer(at)?.rolled == rolled
            {
                *self.lock_mut(at) = Lock::Open;
                continue;
            }
            if state.get("recovery").and_then(Value::as_str).is_none() {
                self.failed.push((
                    "locked",
                    // The class is the first line; what follows is detail.
                    format!("device {at}'s locked screen shows no recovery code\n  {state:?}"),
                ));
            }
        }
        for page in std::mem::take(&mut self.unkept) {
            let Some((id, at)) = self
                .pages
                .get(page)
                .filter(|made| made.bin == Bin::Out)
                .map(|made| (made.id.clone(), made.by))
            else {
                continue;
            };
            let held = self.deployed(at, "pages:get", &object(&[("id", id)]))?;
            if !matches!(
                held.as_ref().and_then(|held| held.get("page")),
                Some(Value::Object(_))
            ) && let Some(made) = self.pages.get_mut(page)
            {
                made.bin = Bin::Gone;
            }
        }
        // A page a call trashed stands where the deployment holds it, whichever commit landed
        // last: an expiry or a purge deleted it, a restore took it out of the trash, or the
        // deployment refused the trash, which its device keeps (**called**).
        let decided = self.world.socket.decided()?;
        let binned = std::mem::replace(&mut self.binned, decided.len());
        let decided = decided.get(binned..).unwrap_or_default();
        let trashed = std::mem::take(&mut self.trashed);
        for page in std::mem::take(&mut self.unsent_trashes) {
            if let Some(made) = self.pages.get_mut(page)
                && made.bin == Bin::Out
            {
                made.bin = Bin::In;
            }
        }
        for page in 0..self.pages.len() {
            let Some((id, at)) = self
                .pages
                .get(page)
                .filter(|made| matches!(made.bin, Bin::In | Bin::Either))
                .map(|made| (made.id.clone(), made.alone.unwrap_or(0)))
            else {
                continue;
            };
            let held = self.deployed(at, "pages:get", &object(&[("id", id)]))?;
            let bin = match held.as_ref().and_then(|held| held.get("page")) {
                Some(row @ Value::Object(_))
                    if row.get("trashedAt").is_some_and(|at| *at != Value::Null) =>
                {
                    Bin::In
                }
                Some(Value::Object(_)) => Bin::Out,
                _ => Bin::Gone,
            };
            // docs/spec/storage/outbox.md, Replay; docs/spec/mutations/scheduler.yaml, Allocated
            let refused = || {
                let row = held.as_ref().and_then(|held| held.get("page")?.get("_id"));
                let refusals = decided.iter().filter(|record| {
                    record["path"] == "pages:trash"
                        && record["outcome"] == "rejected"
                        && record["args"]["id"].as_str() == row.and_then(Value::as_str)
                });
                let returned = trashed.get(&page).copied().unwrap_or(1);
                refusals.count() >= returned
            };
            // docs/spec/patterns.yaml, Subject
            let waits = || {
                let row = held.as_ref().and_then(|held| held.get("page")?.get("_id"));
                (0..DEVICES).any(|of| {
                    self.departed(of)
                        && self.queued(of, &|path, args| {
                            path == "pages:trash"
                                && matches!(args, Value::Object(args) if args.get("id") == row)
                        })
                })
            };
            if bin == Bin::Out && waits() {
                self.unsent_trashes.insert(page);
            } else if bin == Bin::Out
                && self.pages.get(page).is_some_and(|made| made.bin == Bin::In)
                && !refused()
            {
                self.failed.push((
                    "lost",
                    format!("the deployment holds page {page} out of the trash a call put it in"),
                ));
            }
            if let Some(made) = self.pages.get_mut(page) {
                made.bin = bin;
            }
        }
        // A purge whose page the deployment still holds was refused, which its device keeps as a
        // `rejected` revision a view of the page shows, the page's row held whole by its
        // `pages:get` (docs/spec/mutations/revisions.yaml, Archive, Own).
        for (at, page) in std::mem::take(&mut self.archived) {
            let Some(newest) = self
                .pages
                .get(page)
                .filter(|made| made.bin != Bin::Gone)
                .and_then(|made| made.views[at].as_ref())
                .map(|view| view.blocks + 2)
            else {
                continue;
            };
            let shown = match self.answer(at, newest) {
                Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                _ => None,
            };
            if shown.as_ref().and_then(rejected).is_none() {
                self.failed.push((
                    "archived",
                    format!(
                        "device {at}'s purge of page {page} was refused and its view's rev:newest shows {shown:?}"
                    ),
                ));
            }
        }
        self.tabled()?;
        self.caused()?;
        self.entrusted()?;
        self.edited(credits)?;
        // docs/spec/storage/outbox.md, Recovery; principles.NoLoss
        self.typed.clear();
        let rows = self.world.socket.rows("blocks")?;
        for (at, block, waits, typed, saved) in std::mem::take(&mut self.closed) {
            // A turned device's views are not read (docs/spec/sync/status.yaml, Paused): judged
            // once its tab closes.
            if waits.is_some() && waits != self.account(at) || self.turned(at) {
                self.closed.push((at, block, waits, typed, saved));
                continue;
            }
            let Some(made) = self.blocks.get(block) else {
                continue;
            };
            if self.gone(block) || self.trashed(made.page) {
                continue;
            }
            let text = rows
                .iter()
                .find(|row| row["key"].as_str() == Some(&made.key))
                .and_then(|row| row["text"].as_str().map(str::to_owned));
            // A split another device made carries the keystroke into its new block where the
            // app's own merge cuts before it (demos/notes/convex/blocks.ts, split).
            let mut split = self.split_from(block);
            let mut from = vec![block];
            from.extend(
                self.blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, made)| split.contains(&made.key))
                    .map(|(at, _)| at),
            );
            split.extend(
                self.unanswered_splits
                    .iter()
                    .filter(|(of, _)| from.contains(of))
                    .map(|(_, key)| key.clone()),
            );
            if text.as_deref().is_some_and(|text| text.contains('z'))
                || rows.iter().any(|row| {
                    split.iter().any(|key| row["key"].as_str() == Some(key))
                        && row["text"].as_str().is_some_and(|text| text.contains('z'))
                })
            {
                continue;
            }
            let (page, row, key) = (made.page, made.row.clone(), made.key.clone());
            let open = self
                .pages
                .get(page)
                .and_then(|page| page.views[at].as_ref())
                .map(|view| view.blocks + 2);
            let shown = match open {
                Some(newest) => match self.answer(at, newest) {
                    Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                    _ => None,
                },
                // docs/spec/mutations/revisions.yaml, Listed: a closed page shows its refusals
                // once opened.
                None => match self.named(at, page) {
                    Some(id) => self.revisions(at, id)?.map(|(_, newest)| newest),
                    None => None,
                },
            };
            let keeps = |held: Option<&Value>| {
                held.and_then(|held| held.get("text"))
                    .and_then(Value::as_str)
                    .is_some_and(|text| Ledger::edit(text) == typed)
            };
            let typing = |revision: &Value| {
                call_of(revision).is_some_and(|(path, args)| {
                    path == "blocks:type"
                        && args
                            .and_then(|args| args.get("block"))
                            .and_then(Value::as_str)
                            == Some(&key)
                        && keeps(args)
                })
            };
            // A keystroke its device refused with no caller left is kept as a revision of its
            // call, its Not saved list (docs/spec/mutations/revisions.yaml, Called).
            let called = self
                .unsaved_open(at)
                .is_some_and(|listed| match listed.get("page") {
                    Some(Value::Array(revisions)) => revisions.iter().any(&typing),
                    _ => false,
                });
            // The answer above holds one card a place, its newest; the list under a card holds
            // every refusal there.
            let listed = lists.get(at).and_then(Option::as_ref).is_some_and(|list| {
                list.listed
                    .iter()
                    .any(|revision| rejected(revision).is_some() && typing(revision))
            });
            let savepoint = self.saves.get(&page).copied().unwrap_or(0) > saved
                && shown.as_ref().is_some_and(|shown| {
                    matches!(
                        shown.get("origin"),
                        Some(Value::String(origin)) if origin == "savepoint" || origin == "replaced"
                    )
                });
            // A keystroke its device's outbox holds unanswered in a partition the device has left
            // waits for that partition's next session, judged again at the next quiet
            // (docs/spec/patterns.yaml, Subject).
            if credits.typed((at, block, waits, typed, saved), &key) {
                continue;
            }
            // Only a refusal of this block stands for its keystroke: another block's is none of it.
            let holds = |revision: &Value| {
                rejected(revision).is_some()
                    && (keeps(revision.get("value"))
                        || keeps(call_of(revision).and_then(|(_, args)| args)))
            };
            let refused = shown.as_ref().is_some_and(|shown| {
                holds(shown)
                    && (shown
                        .get("rowId")
                        .is_some_and(|id| Some(id) == row.as_ref())
                        || shown
                            .get("value")
                            .and_then(|value| value.get("key"))
                            .and_then(Value::as_str)
                            == Some(key.as_str()))
            });
            if !called && !listed && !savepoint && !refused {
                // A refusal the device keeps and its page does not show is no lost keystroke
                // (docs/spec/mutations/revisions.yaml, Archive, Listed). An outbox replay's
                // revision holds what was typed in its call alone, its images carrying no
                // collaborative value (Called).
                let mut kept = None;
                if let (Some(id), Some(row)) = (self.named(at, page), row) {
                    let barred = self.barred(&lists, at, page);
                    self.block_revisions((at, barred), &id, &row, &mut |revision| {
                        let holds = holds(revision);
                        if holds {
                            kept = Some(created(revision));
                        }
                        holds
                    })?;
                }
                if let Some(kept) = kept {
                    // `rev:newest` orders revisions by `createdAt`, each saving device's own clock,
                    // so another device's savepoint can stand over the refusal however early it
                    // was saved, as another block's newer refusal can, or a later write's
                    // displaced value (docs/spec/mutations/revisions.yaml, Origin).
                    if shown.as_ref().is_some_and(|shown| {
                        (matches!(
                            shown.get("origin").and_then(Value::as_str),
                            Some("savepoint" | "replaced")
                        ) || rejected(shown).is_some())
                            && created(shown) >= kept
                    }) {
                        continue;
                    }
                    self.failed.push((
                        "closed",
                        format!(
                            "device {at}'s keystroke in block {key} is kept as a rejected revision its view's rev:newest does not show\n  rev:newest shows {shown:?}"
                        ),
                    ));
                    continue;
                }
                self.failed.push((
                    "closed",
                    format!(
                        "device {at}'s keystroke in block {key} went with its app's close or its record's failure: the deployment holds {text:?} and its view's rev:newest shows {shown:?}"
                    ),
                ));
            }
        }
        // A call that never settles is a write lost to its caller (principles.NoLoss), but one made
        // as another account's tab may wait for a provider naming that account, and one made as its
        // device's while such a tab holds the store waits for its own account's admission
        // (docs/spec/runtime/kernel.yaml, Gated); one its outbox holds behind a root whose `Key`
        // its unreadable slot holds back waits too ([`Self::trailing`]).
        let ousted: [bool; DEVICES] = std::array::from_fn(|at| self.ousted(at));
        let mut trailing = [false; DEVICES];
        for (at, trails) in trailing.iter_mut().enumerate() {
            *trails = self.trailing(at)?;
        }
        let world = &self.world;
        let outboxed = |at: usize, call: u32| {
            world.peer(at).is_ok_and(|peer| {
                let core = &peer.driven.core;
                core.durable_of(call)
                    .is_some_and(|held| matches!(core.outbox_call(held), Ok(Some(_))))
            })
        };
        let unsettled: Vec<_> = (self.pending.iter())
            .filter(|pending| {
                !(matches!(pending.excuse, Excuse::Account | Excuse::Closed(_))
                    || ousted.get(pending.at).copied().unwrap_or(false)
                    || trailing.get(pending.at).copied().unwrap_or(false)
                        && outboxed(pending.at, pending.call)
                    || self.left(pending))
            })
            .map(|Unsettled { at, name, .. }| {
                (
                    "settled",
                    format!("device {at} {name} never settled once the world is quiet"),
                )
            })
            .collect();
        self.failed.extend(unsettled);
        for (at, watch, _) in &self.joining {
            self.failed.push((
                "joined",
                format!(
                    "device {at}'s join page shows {:?} once the world is quiet",
                    self.answer(*at, *watch)
                ),
            ));
        }
        let room = super::json(&self.space);
        let members = self.world.socket.rows("members")?;
        self.viewers.retain(|account| {
            members.iter().any(|row| {
                Some(row["space"].clone()) == room
                    && row["user"].as_str() == Some(*account)
                    && row["role"] == "viewer"
            })
        });
        for at in 0..DEVICES {
            if let Some(asked) = self.asked.get(at).copied().flatten() {
                let co = self.co(at);
                let user = self.world.peer(co)?.user;
                let room = super::json(&self.space);
                let held = self
                    .world
                    .socket
                    .rows("members")?
                    .into_iter()
                    .find(|row| {
                        Some(row["space"].clone()) == room && row["user"].as_str() == Some(user)
                    })
                    .and_then(|row| row["role"].as_str().map(str::to_owned));
                let card = self
                    .sheets
                    .get(at)
                    .and_then(|sheet| self.answer(at, *sheet))
                    .and_then(|answer| match answer {
                        CoreAnswer::Returned { value } => Value::decode(value).ok(),
                        _ => None,
                    });
                let kept = card
                    .as_ref()
                    .and_then(|card| card.get("revision"))
                    .and_then(rejected);
                // A role asked before a second tab's sign-in moved the store waits in the partition
                // it left (docs/spec/patterns.yaml, Subject), and one behind a push its
                // keyless device holds unsent waits there (docs/spec/sync/keys.yaml, Borne).
                let asking = |path: &str, _: &Value| path == "members:update";
                let parted =
                    self.ousted(at) && self.queued(at, &asking) || self.held_back(at, &asking);
                if held.as_deref() != Some(asked) && kept.is_none() && !parted {
                    self.failed.push((
                        "refused",
                        format!(
                            "device {at} asked {user} be {asked}, the deployment holds {held:?}, and its Members sheet shows {card:?}"
                        ),
                    ));
                }
            }
            if let Some(space) = self.inside.get(at).cloned().flatten()
                && self.membership(at, &space)?.is_none()
            {
                self.failed.push((
                    "joined",
                    format!("device {at} joined a space by link and the deployment holds no membership of it"),
                ));
            }
            if let Some(space) = self
                .removed
                .get(at)
                .and_then(Option::as_ref)
                .map(|expelled| expelled.space.clone())
                && self.membership(at, &space)?.is_some()
            {
                // A removal the deployment refused stays visible to its owner: the Members sheet's
                // `members:refused` names it (docs/spec/mutations/revisions.yaml, Archive;
                // principles.NoLoss).
                let owner = self.co(at);
                let card = self.world.call(
                    owner,
                    CallKind::Query,
                    "members:refused",
                    &object(&[("space", space.clone())]),
                )?;
                let kept = card.get("revision").and_then(rejected);
                if kept.is_none() {
                    self.failed.push((
                        "removed",
                        format!("the deployment holds device {at}'s membership of a space its owner removed it from, and its owner's Members sheet shows {card:?}"),
                    ));
                }
            }
        }
        // A device answers its own local ids, which the deployment's rows do not carry: the
        // untrashed pages of the spaces both members write in are counted, the room and each
        // space a page was made in by a member that joined it, by the hosted id of its owner's.
        // docs/spec/mutations/revisions.yaml, Archive; docs/spec/mutations/online.yaml, Offline
        let spaces = self.world.socket.rows("spaces")?;
        let mut shared = vec![super::json(&self.space)];
        for made in self.pages.iter().filter(|made| made.alone.is_none()) {
            if made.space == self.space {
                continue;
            }
            let Some((owned, _)) = self.shared.get(self.co(made.by)).cloned().flatten() else {
                continue;
            };
            let hosted = spaces.iter().find(|row| {
                owned.as_str().is_some_and(|id| {
                    row["_id"].as_str() == Some(id)
                        || row["embedded"]["lineage"].as_str() == Some(id)
                })
            });
            shared.push(hosted.map(|row| row["_id"].clone()));
        }
        let rows = self.world.socket.rows("pages")?;
        let rows: Vec<&serde_json::Value> = rows
            .iter()
            .filter(|row| {
                shared.contains(&Some(row["space"].clone()))
                    && row.get("trashedAt").is_none_or(serde_json::Value::is_null)
            })
            .collect();
        let held = rows.len();
        let unheld: Vec<(usize, usize, Value, Value)> = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, made)| made.alone.is_none() && made.bin == Bin::Out)
            .filter(|(_, made)| {
                let id = made.id.as_str();
                !rows.iter().any(|row| {
                    id.is_some()
                        && (row["_id"].as_str() == id || row["embedded"]["lineage"].as_str() == id)
                })
            })
            .map(|(page, made)| (page, made.by, made.id.clone(), made.space.clone()))
            .collect();
        let mut kept = 0;
        // A page made in a partition its device has left waits in its device's outbox for that
        // partition's next session (docs/spec/patterns.yaml, Subject;
        // docs/spec/storage/outbox.md, Live).
        let mut parted = BTreeSet::new();
        // The pages whose refused create their maker keeps: gone at the deployment, a view of one
        // answers null as Convex's read of a missing row does (principles.NoLoss).
        let mut kept_refused = BTreeSet::new();
        let refused: BTreeSet<String> = if unheld.is_empty() {
            BTreeSet::new()
        } else {
            self.world
                .socket
                .rejected()?
                .iter()
                .filter(|record| record["path"].as_str() == Some("pages:create"))
                .flat_map(|record| record["inserts"].as_array().into_iter().flatten())
                .filter_map(|row| row.as_str().map(str::to_owned))
                .collect()
        };
        for (page, by, id, space) in unheld {
            if self.departed(by) && credits.inserted(by, id.as_str()) {
                parted.insert(page);
                continue;
            }
            let pushed = id.as_str().is_some_and(|id| refused.contains(id));
            let newest = self.world.call(
                by,
                CallKind::Query,
                "rev:newest",
                &object(&[("id", id.clone())]),
            );
            // A refusal is kept as a `rejected` revision whatever its code, the app's own
            // `ConvexError` as Embedded's (principles.NoLoss). The page's create ran on the device
            // and wrote its row, so its refusal is a revision of that row, which `rev:unsaved`
            // lists beside refused calls once the row is gone (docs/spec/mutations/revisions.yaml,
            // Refused); once its device is expelled from the page's space, the app's own access
            // check refuses to read it back (principles.Reach), so the deployment's refusal of the
            // pushed create stands for it (keys.yaml, Sender).
            let expelled = self
                .removed
                .get(by)
                .and_then(Option::as_ref)
                .is_some_and(|expelled| expelled.space == space);
            if self.refused_kept(&lists, by, "pages", &id) {
                kept += 1;
                kept_refused.insert(page);
            } else if newest.map_or(expelled && pushed, |newest| rejected(&newest).is_some()) {
                kept += 1;
            }
        }
        let made = self
            .pages
            .iter()
            .filter(|made| made.alone.is_none() && made.bin == Bin::Out)
            .count()
            - kept;
        // An orphaned page its device refused is kept as a `rejected` revision of its own call in
        // its maker's partition, which `rev:unsaved` lists once that account stands again, or the
        // signed-out one where no read named its account (docs/spec/mutations/revisions.yaml, Called;
        // docs/spec/runtime/kernel.yaml, Gated).
        let mut landing = 0;
        for at in 0..DEVICES {
            self.hand(at)?;
            // A create its device still holds while a second tab's account holds the store waits
            // for its own account's provider (docs/spec/runtime/kernel.yaml, Gated).
            let waits = |mutation: &str| {
                self.ousted(at)
                    && self.world.peer(at).is_ok_and(|peer| {
                        matches!(peer.driven.core.outbox_call(mutation), Ok(Some(call)) if !call.answered)
                    })
            };
            let orphans: Vec<_> = self
                .orphaned
                .iter()
                .filter(|(of, own, ..)| *of == at && *own && self.own(at))
                .filter(|(_, _, mutation, _)| !mutation.as_deref().is_some_and(waits))
                .map(|(_, _, mutation, unread)| (mutation.as_deref(), *unread))
                .collect();
            if orphans.is_empty() {
                continue;
            }
            let unread: BTreeSet<&str> = orphans
                .iter()
                .filter_map(|(mutation, unread)| mutation.filter(|_| *unread))
                .collect();
            let stands_signed_out = self.admissions[at].stands() == Stands::SignedOut;
            let (mut refused, mut shown) = (BTreeSet::new(), Vec::new());
            let calls = lists
                .get(at)
                .and_then(Option::as_ref)
                .map_or(&[][..], |list| list.calls.as_slice());
            for revision in calls.iter().filter(|revision| {
                rejected(revision).is_some()
                    && call_of(revision).is_some_and(|(path, _)| path == "pages:create")
            }) {
                let Some(mutation) = revision.get("mutationId").and_then(Value::as_str) else {
                    continue;
                };
                // docs/spec/mutations/revisions.yaml, Called: a call no read named is listed
                // only signed out, and no read returns its arguments.
                if !unread.contains(mutation) {
                    refused.insert(mutation.to_owned());
                    continue;
                }
                let args = revision.get("data").and_then(|data| data.get("args"));
                if !stands_signed_out {
                    shown.push((mutation.to_owned(), "in an account's Not saved list"));
                } else if args != Some(&Value::Null) {
                    shown.push((mutation.to_owned(), "with its arguments"));
                }
            }
            // A call made under a token the core never read is kept in the signed-out partition,
            // which this device's list shows only while it stands there.
            let core = &self.world.peer(at)?.driven.core;
            let mut unkept = Vec::new();
            let mut signed_out =
                |mutation: &str| match core.called_signed_out(mutation, "pages:create") {
                    Ok(Some(Value::Null)) => {
                        unkept.push(mutation.to_owned());
                        true
                    }
                    Ok(Some(_)) => true,
                    Ok(None) | Err(_) => false,
                };
            landing += orphans
                .iter()
                .filter(|(mutation, unread)| {
                    mutation.is_none_or(|laid| {
                        // A create the deployment decides is kept under the id it was forwarded
                        // under (docs/spec/storage/outbox.md, Forwarded).
                        let mutation = self.forwards.get(laid).map_or(laid, String::as_str);
                        !(self.withdrew(at, &Refusal::Call(mutation.to_owned()))
                            || if *unread {
                                signed_out(mutation)
                            } else {
                                refused.contains(mutation)
                            })
                    })
                })
                .count();
            for (mutation, how) in shown {
                self.failed.push((
                    "called",
                    format!(
                        "device {at} lists page call {mutation} made under a token the core never read {how}"
                    ),
                ));
            }
            for mutation in unkept {
                self.failed.push((
                    "kept",
                    format!(
                        "device {at} keeps the revision of page call {mutation} made under a token the core never read without its arguments"
                    ),
                ));
            }
        }
        if held + parted.len() < made {
            self.failed.push((
                "lost",
                format!("the deployment holds {held} untrashed pages of the {made} made"),
            ));
        } else if held + parted.len() < made + landing {
            self.failed.push((
                "lost",
                format!(
                    "the deployment holds {held} untrashed pages of the {made} made and {} whose app went before they settled",
                    self.orphaned.len()
                ),
            ));
        } else if held > made + self.orphaned.len() {
            self.failed.push((
                "twice",
                format!(
                    "the deployment holds {held} untrashed pages of the {made} made and {} whose app went before they settled",
                    self.orphaned.len()
                ),
            ));
        }
        // docs/spec/fields/sealed.yaml, Looked
        let lookups = self.world.socket.pulls("lookup")?;
        let count = |key: &str| lookups[key].as_u64().unwrap_or_default();
        if count("failed") > 0 {
            self.failed.push((
                "looked",
                format!(
                    "{} lookup runs failed with the rows beside a refused one",
                    count("failed")
                ),
            ));
        } else if count("gets") > count("named") {
            self.failed.push((
                "looked",
                format!(
                    "lookup runs read {} points for {} rows",
                    count("gets"),
                    count("named")
                ),
            ));
        }
        // docs/spec/sync/keys.yaml, Borne, Retained: a settled root's sealed name opens on every
        // device of a member the log names, its creator's account first, so each private space
        // has a current keyed keyring holding a wrap of its generation to each.
        let keyrings = self.world.socket.rows("keyrings")?;
        let mut rings: BTreeMap<String, Vec<&serde_json::Value>> = BTreeMap::new();
        for ring in keyrings.iter().filter(|ring| ring["table"] == "spaces") {
            rings.entry(text(&ring["row"])).or_default().push(ring);
        }
        let standings = self.world.socket.rows("standings")?;
        let mut stood: BTreeMap<String, Vec<&serde_json::Value>> = BTreeMap::new();
        for standing in &standings {
            stood
                .entry(text(&standing["keyring"]))
                .or_default()
                .push(standing);
        }
        let wrapped: BTreeSet<(String, String, String)> = self
            .world
            .socket
            .rows("wraps")?
            .iter()
            .map(|wrap| {
                (
                    text(&wrap["keyring"]),
                    text(&wrap["key"]),
                    text(&wrap["member"]),
                )
            })
            .collect();
        // docs/spec/sync/keys.yaml, Staged: the logged entries by position, each naming the staged
        // run it joined after, as `Named.removed` reads them.
        let mut logged: BTreeMap<String, BTreeMap<i64, &serde_json::Value>> = BTreeMap::new();
        let entries = self.world.socket.rows("entries")?;
        for entry in entries.iter().filter(|entry| entry["staged"].is_null()) {
            if let Some(at) = entry["at"].as_f64() {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a log position is an integer"
                )]
                logged
                    .entry(text(&entry["keyring"]))
                    .or_default()
                    .insert(at as i64, entry);
            }
        }
        for space in self.world.socket.rows("spaces")? {
            if space["kind"] != "private" {
                continue;
            }
            let found: Vec<&serde_json::Value> =
                [text(&space["_id"]), text(&space["embedded"]["lineage"])]
                    .iter()
                    .filter_map(|row| rings.get(row))
                    .flatten()
                    .copied()
                    .collect();
            let keyed: Vec<&serde_json::Value> = found
                .iter()
                .copied()
                .filter(|ring| ring["status"]["kind"] == "keyed")
                .collect();
            // docs/spec/sync/keys.yaml, Borne: a root's first Key trails until its author's keys
            // load, so its root ring, never a successor, stands staged while they cannot. One
            // whose author's store moved to another account waits in the partition it left
            // (docs/spec/patterns.yaml, Subject).
            let staged: Vec<&serde_json::Value> = found
                .iter()
                .copied()
                .filter(|ring| ring["status"]["kind"] == "staged")
                .collect();
            let waiting = !staged.is_empty()
                && staged.iter().all(|ring| ring["succeeds"].is_null())
                && [text(&space["_id"]), text(&space["embedded"]["lineage"])]
                    .iter()
                    .find_map(|id| self.spaces.get_key_value(id.as_str()))
                    .is_some_and(|(id, &at)| {
                        self.unslotted(at) || self.departed(at) || self.stranded.contains(id)
                    });
            if let Some(held) = unkeyed(&found).filter(|_| !waiting) {
                self.failed.push((
                    "keyed",
                    format!(
                        "the deployment holds {}",
                        held.replace("{}", &space["_id"].to_string())
                    ),
                ));
                continue;
            }
            for ring in keyed {
                let id = text(&ring["_id"]);
                let key = text(&ring["status"]["key"]);
                let log = logged.get(&id);
                for standing in stood.get(&id).into_iter().flatten() {
                    if standing["appended"]["seat"] != "member" || removed(standing, log) {
                        continue;
                    }
                    let member = text(&standing["member"]);
                    if !wrapped.contains(&(id.clone(), key.clone(), member.clone())) {
                        self.failed.push((
                            "keyed",
                            format!(
                                "member {member} of private space {} holds no wrap of its newest generation once the world is quiet",
                                space["_id"]
                            ),
                        ));
                    }
                }
            }
        }
        // docs/spec/sync/keys.yaml, Removed, Generation
        let (accounts, wraps) = (
            self.world.socket.rows("accounts")?,
            self.world.socket.rows("wraps")?,
        );
        let spaces = self.world.socket.rows("spaces")?;
        let removals: Vec<(usize, Value)> = self
            .removed
            .iter()
            .enumerate()
            .filter_map(|(at, removed)| Some((at, removed.as_ref()?.space.clone())))
            .collect();
        for (at, named) in removals {
            // A removal the deployment refused leaves a member, which **removed** judges.
            if self.membership(at, &named)?.is_some() {
                continue;
            }
            let Some(removed) = named.as_str() else {
                continue;
            };
            let user = self.world.peer(at)?.user;
            let Some(space) = spaces.iter().find(|space| {
                space["kind"] == "private"
                    && (space["_id"] == removed || space["embedded"]["lineage"] == removed)
            }) else {
                continue;
            };
            let roots: BTreeSet<&str> = accounts
                .iter()
                .filter(|account| account["user"] == user)
                .filter_map(|account| account["root"].as_str())
                .collect();
            for ring in keyrings.iter().filter(|ring| {
                ring["table"] == "spaces"
                    && (ring["row"] == space["_id"] || ring["row"] == space["embedded"]["lineage"])
            }) {
                let newest = &ring["status"]["key"];
                let wrapped = wraps.iter().any(|wrap| {
                    wrap["keyring"] == ring["_id"]
                        && wrap["key"] == *newest
                        && wrap["member"]
                            .as_str()
                            .is_some_and(|member| roots.contains(member))
                });
                if newest.is_string() && wrapped {
                    self.failed.push((
                        "excluded",
                        format!(
                            "device {at}'s account, removed from private space {}, holds a wrap of its newest generation",
                            space["_id"]
                        ),
                    ));
                }
            }
        }
        self.opened()?;
        let blocks = self.world.socket.rows("blocks")?;
        let standing = self.standing()?;
        // docs/spec/mutations/online.yaml, Offline; docs/spec/storage/outbox.md, Twice
        for row in self.world.socket.rows("comments")? {
            let Some(&(before, made)) = row["_id"].as_str().and_then(|id| self.reacted.get(id))
            else {
                continue;
            };
            let held = row["reactions"].as_i64().unwrap_or_default() - before;
            let unrun = match row["_id"].as_str() {
                Some(id) => {
                    self.unrun.get(id).copied().unwrap_or_default()
                        + self.waiting(id)
                        + standing.get(id).copied().unwrap_or_default()
                }
                None => 0,
            };
            let copied = (row["_id"].as_str()).and_then(|id| self.copied.get(id));
            let most = i64::from(made) + i64::from(copied.copied().unwrap_or_default());
            if held > most || held < i64::from(made) - i64::from(unrun) {
                self.failed.push((
                    if held > most { "twice" } else { "lost" },
                    format!(
                        "the deployment counts {held} reactions to a comment of the {made} made"
                    ),
                ));
            }
        }
        // docs/spec/mutations/replay.yaml, Deployment; docs/spec/storage/outbox.md, Twice
        let pages = self.world.socket.rows("pages")?;
        let counters = self.world.socket.rows("shardedCounter/counters")?;
        for (id, &made) in &self.visited {
            let Some(hosted) = self.hosted(id, &pages) else {
                continue;
            };
            let held: f64 = counters
                .iter()
                .filter(|row| row["name"].as_str() == Some(hosted.as_str()))
                .filter_map(|row| row["value"].as_f64())
                .fold(0.0, |sum, value| sum + value);
            let unrun = self.unrun.get(id).copied().unwrap_or_default()
                + self.waiting(id)
                + standing.get(id).copied().unwrap_or_default();
            let fewest = f64::from(made) - f64::from(unrun);
            let most = f64::from(made + self.copied.get(id).copied().unwrap_or_default());
            if held > most + 0.5 || held < fewest - 0.5 {
                self.failed.push((
                    if held > most { "twice" } else { "lost" },
                    format!("the deployment counts {held} visits to a page of the {made} made"),
                ));
            }
        }
        // docs/spec/mutations/admission.yaml, Retired; docs/spec/storage/outbox.md, Twice
        let admissions = self.world.socket.rows("admissions")?;
        for receipt in self.world.socket.rows("receipts")? {
            let (Some(forwarded), Some(ready)) =
                (receipt["forwarded"].as_str(), receipt["ready"].as_i64())
            else {
                continue;
            };
            let acked = admissions
                .iter()
                .find(|row| row["writer"] == receipt["writer"])
                .and_then(|row| row["acked"].as_i64());
            if acked.is_some_and(|acked| acked >= ready) {
                self.failed.push((
                    "retired",
                    format!(
                        "the deployment keeps forwarded call {forwarded}'s receipt its writer acknowledged"
                    ),
                ));
            }
        }
        for writer in self.world.socket.chains()? {
            self.failed.push((
                "retired",
                format!("writer {writer}'s receipts went by two collection passes at once"),
            ));
        }
        let saved = self.snapshots()?;
        let missing: Vec<usize> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(block, made)| {
                let held = blocks
                    .iter()
                    .any(|row| row["key"].as_str() == Some(&made.key));
                // A block made in a partition its device has left waits in its device's outbox for
                // that partition's next session (docs/spec/patterns.yaml, Subject;
                // docs/spec/storage/outbox.md, Live).
                let row = made.row.as_ref().and_then(Value::as_str);
                let parted = !held
                    && made
                        .made
                        .as_ref()
                        .is_some_and(|by| self.departed(by.by) && credits.inserted(by.by, row));
                // A block of a call its device holds unsent for want of a key waits there.
                let withheld = !held
                    && made
                        .made
                        .as_ref()
                        .is_some_and(|by| {
                            self.held_back(by.by, &|_, args| {
                                matches!(args, Value::Object(args)
                                    if matches!(args.get("key"), Some(Value::String(queued)) if *queued == made.key))
                            })
                        });
                // A split of a block removed elsewhere is refused, and its device keeps the
                // refusal of both rows it wrote (docs/spec/mutations/revisions.yaml, Archive).
                !held
                    && !parted
                    && !withheld
                    && !self.removed(*block)
                    && !self.trashed(made.page)
                    && !self.reverted((*block, made), &saved)
            })
            .map(|(block, _)| block)
            .collect();
        let reached: Vec<bool> = (0..DEVICES)
            .map(|at| self.own(at) && !self.ousted(at))
            .collect();
        let made = self.blocks.len();
        for revert in &mut self.reverts {
            if reached.get(revert.by) == Some(&true) {
                revert.landed.get_or_insert(made);
            }
        }
        let records: BTreeMap<(String, String, String), Option<String>> = if missing.is_empty() {
            BTreeMap::new()
        } else {
            self.world
                .socket
                .rejected()?
                .iter()
                .flat_map(|record| {
                    let named = record["mutation"].as_str().zip(record["path"].as_str());
                    let absent = record["missing"].as_str().map(str::to_owned);
                    record["inserts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(serde_json::Value::as_str)
                        .filter_map(move |row| {
                            named.map(|(mutation, path)| {
                                (
                                    (mutation.to_owned(), path.to_owned(), row.to_owned()),
                                    absent.clone(),
                                )
                            })
                        })
                })
                .collect()
        };
        let mut lost = Vec::new();
        // Each split's source is walked once for every refused split of it.
        let mut sources: BTreeMap<(usize, String, String), Patches> = BTreeMap::new();
        let lineages: BTreeMap<&str, &str> = blocks
            .iter()
            .filter_map(|row| Some((row["key"].as_str()?, lineage(row)?)))
            .collect();
        for block in missing {
            match self.making(block, &records, &lists)? {
                Maker::Unkept => lost.push(block),
                Maker::Kept => {}
                Maker::Split {
                    at,
                    page,
                    from,
                    mutation,
                    absent,
                    emptied,
                } => {
                    let source = self.blocks.get(from).and_then(|from| {
                        let row = lineages
                            .get(from.key.as_str())
                            .map(|row| (*row).to_owned())
                            .or_else(|| from.row.as_ref()?.as_str().map(str::to_owned))?;
                        Some((from.key.clone(), row))
                    });
                    let (Some(named), Some((key, row))) = (page.1.as_str(), source) else {
                        lost.push(block);
                        continue;
                    };
                    // A refusal naming the source proves the deployment never held it where the
                    // world neither began with it nor removed it, or where its own insert was refused.
                    let proven = absent.as_deref() == Some(key.as_str());
                    let held = proven
                        && (self
                            .blocks
                            .get(from)
                            .is_some_and(|from| from.made.is_none())
                            || self.removed(from)
                                && matches!(self.making(from, &records, &lists)?, Maker::Unkept));
                    // A store emptied since the split ran keeps the image it had of the source.
                    let landed = if proven && !held && !emptied {
                        Landed::Never
                    } else {
                        Landed::Maybe
                    };
                    let patches = sources
                        .entry((at, named.to_owned(), row.clone()))
                        .or_insert_with(|| Patches {
                            page: page.clone(),
                            key,
                            row,
                            emptied: false,
                            wanted: BTreeMap::new(),
                        });
                    patches.emptied |= emptied;
                    patches
                        .wanted
                        .entry(mutation)
                        .or_insert_with(|| (landed, Vec::new()))
                        .1
                        .push(block);
                }
            }
        }
        for ((at, ..), mut patches) in sources {
            let Patches {
                page,
                key,
                row,
                emptied,
                wanted,
            } = &mut patches;
            let source = Value::String(row.clone());
            let barred = self.barred(&lists, at, page.0);
            self.block_revisions((at, barred), &page.1, &source, &mut |revision| {
                if let Some(mutation) = revision.get("mutationId").and_then(Value::as_str)
                    && let Some((landed, _)) = wanted.get(mutation)
                    && patched(revision, row, (key, *landed))
                {
                    wanted.remove(mutation);
                }
                wanted.is_empty()
            })?;
            // docs/spec/storage/outbox.md, Rejected: an emptied store may file the source's
            // refusal under its hosted id, so the page's refusals name it by its key.
            if *emptied && barred.is_none() && !wanted.is_empty() {
                let page = [("id", page.1.clone())];
                self.history(at, ("rev:refused", &page), &mut |revision| {
                    let named = revision.get("value").and_then(|value| value.get("key"));
                    if let Some(mutation) = revision.get("mutationId").and_then(Value::as_str)
                        && matches!(wanted.get(mutation), Some((Landed::Maybe, _)))
                        && named.and_then(Value::as_str) == Some(key.as_str())
                    {
                        wanted.remove(mutation);
                    }
                    wanted.is_empty()
                })?;
            }
            // docs/spec/mutations/revisions.yaml, Refused: a patch of a row whose own refused
            // insert took it back carries no scope, so its place is its row, listed by the Not
            // saved list alone; a source the deployment holds no more has no history either.
            if let Some(list) = lists.get(at).and_then(Option::as_ref) {
                let gone = !lineages.contains_key(key.as_str());
                for revision in list.listed.iter().filter(|kept| {
                    place_of(kept) == *row
                        || gone && kept.get("rowId").and_then(Value::as_str) == Some(row.as_str())
                }) {
                    if let Some(mutation) = revision.get("mutationId").and_then(Value::as_str)
                        && let Some((landed, _)) = wanted.get(mutation)
                        && patched(&decoded(revision), row, (key, *landed))
                    {
                        wanted.remove(mutation);
                    }
                }
            }
            lost.extend(patches.wanted.into_values().flat_map(|(_, blocks)| blocks));
        }
        lost.sort_unstable();
        for block in lost {
            let made = &self.blocks[block];
            self.failed.push((
                    "lost",
                    // The class is the first line; what follows is detail.
                    format!(
                        "the deployment holds no block {} {}\n  pushes failed {:?}, traces {:?}, shown {:?}, sent {:?}",
                        made.key,
                        made.made.as_ref().map_or_else(
                            || "the world began with".to_owned(),
                            |by| format!(
                                "device {} made by {} amid {}",
                                by.by,
                                by.call,
                                if by.amid.is_empty() {
                                    "nothing".to_owned()
                                } else {
                                    by.amid.iter().copied().collect::<Vec<_>>().join(", ")
                                }
                            )
                        ),
                        self.world.socket.failed,
                        self.world.peers.iter().map(|peer| peer.traces.clone()).collect::<Vec<_>>(),
                        (0..DEVICES).map(|at| self.listed(at, block).is_some()).collect::<Vec<_>>(),
                        self.world.socket.sent,
                    ),
                ));
        }
        for (page, made) in self.pages.iter().enumerate() {
            for at in 0..DEVICES {
                // A page one account alone reads is the deployment's NOT_FOUND to a device signed
                // in as another, as Convex's (principles.Reach).
                let foreign = made
                    .alone
                    .and_then(|alone| self.user(alone))
                    .is_some_and(|user| {
                        self.world
                            .peer(at)
                            .is_ok_and(|peer| self.world.renewed(&peer.token) != super::token(user))
                    });
                if made.views[at].is_none()
                    || made.bin != Bin::Out
                    || parted.contains(&page)
                    || kept_refused.contains(&page)
                    || foreign
                    || self.removed[at]
                        .as_ref()
                        .is_some_and(|expelled| expelled.space == made.space)
                    || self.has_quit(at, &made.space)
                    || self.turned(at)
                    || self.withholding(at)
                {
                    continue;
                }
                if !self.shows(at, page) {
                    self.failed.push((
                        "online",
                        format!(
                            "device {at} shows no page {page} once the world is quiet\n  its view answered {:?}",
                            made.views[at].as_ref().map(|view| self.answer(at, view.get))
                        ),
                    ));
                }
            }
        }
        // docs/spec/fields/log.yaml, Unlanded: a keystroke into a comment lands, whether or not
        // its device held the body it typed into; one carried across a reset is refused
        // ([`Self::crossed`]).
        let rejected = self.world.socket.rejected()?;
        let refused: BTreeSet<String> = rejected
            .iter()
            .filter(|record| record["path"] == "comments:edit" && self.crossed(record))
            .filter_map(|record| record["args"]["body"].as_str().map(str::to_owned))
            .collect();
        for made in self.pages.iter().filter(|made| made.bin == Bin::Out) {
            for (at, view) in made.views.iter().enumerate() {
                let Some(thread) = view.as_ref().and_then(|view| view.thread.as_ref()) else {
                    continue;
                };
                for (id, _, shown) in self.comments(at, thread.watch) {
                    if let Some(typed) = thread.typed.get(&id)
                        && *typed != shown
                        && !refused.contains(typed)
                    {
                        self.failed.push((
                            "typed",
                            format!(
                                "device {at} lists comment {id} as {shown:?} once the world is quiet, its last keystroke typed {typed:?}"
                            ),
                        ));
                    }
                }
            }
        }
        self.marked(&blocks)?;
        for (block, made) in self.blocks.iter().enumerate() {
            let Some(row) = blocks
                .iter()
                .find(|row| row["key"].as_str() == Some(&made.key))
            else {
                // A block made in a partition its device has left waits for that partition's next
                // session, and the room's frames show it meanwhile (docs/spec/patterns.yaml,
                // Subject; docs/spec/sync/peers.yaml, Ranked).
                if made.made.as_ref().is_some_and(|by| self.departed(by.by)) {
                    continue;
                }
                for at in 0..DEVICES {
                    if self.listed(at, block).is_some() {
                        self.failed.push((
                            "kept",
                            format!(
                                "device {at} shows block {} the deployment does not hold",
                                made.key
                            ),
                        ));
                    }
                }
                continue;
            };
            for at in 0..DEVICES {
                if self.pages[made.page].views[at].is_none()
                    || !self.shows(at, made.page)
                    || self.withholding(at)
                {
                    continue;
                }
                // A mark's value is the block's content's, rendered in its row
                // (docs/spec/fields/log.yaml, Rendered, Valued); a private space's row holds its
                // content sealed, so only the device reads its marks.
                let held_marks = &row["content"]["marks"];
                let shown = self.listed(at, block).map(|listed| {
                    let text = match listed.get("text") {
                        Some(Value::String(text)) => Some(text.clone()),
                        _ => None,
                    };
                    let marks = match listed.get("content") {
                        Some(Value::Object(content)) if held_marks.is_array() => {
                            content.get("marks").and_then(|marks| {
                                serde_json::from_str(&storage::json::text(marks)).ok()
                            })
                        }
                        _ => None,
                    };
                    (text, marks.unwrap_or(serde_json::Value::Null))
                });
                let held = Some((row["text"].as_str().map(str::to_owned), held_marks.clone()));
                if shown != held {
                    self.failed.push((
                        "online",
                        format!(
                            "device {at} shows block {} other than the deployment holds it\n  shows {shown:?}, the deployment holds {held:?}",
                            made.key
                        ),
                    ));
                }
            }
        }
        for page in 0..self.pages.len() {
            for at in 0..DEVICES {
                let made = &self.pages[page];
                if made.views[at].is_none()
                    || made.bin != Bin::Out
                    || !self.shows(at, page)
                    || self.withholding(at)
                {
                    continue;
                }
                if let Some(found) = self.bodied((at, page), &pages, &blocks) {
                    self.failed.push(("online", found));
                }
            }
        }
        self.filed()?;
        self.copied(&kept_refused, &parted)?;
        let spaces = self.world.socket.rows("spaces")?;
        let held: BTreeSet<String> = spaces
            .iter()
            .flat_map(|row| [text(&row["_id"]), text(&row["embedded"]["lineage"])])
            .collect();
        // docs/spec/patterns.yaml, Subject: a space made in a partition its store
        // has left waits in its device's outbox for that partition's next session.
        let unheld: Vec<(String, usize)> = self
            .spaces
            .iter()
            .filter(|(id, at)| {
                !held.contains(*id)
                    && !credits.inserted(**at, Some(id.as_str()))
                    && !self.withholding(**at)
            })
            .map(|(id, at)| (id.clone(), *at))
            .collect();
        for (id, at) in unheld {
            // A refused create is kept as a `rejected` revision of the space's row, which its
            // device's Not saved list lists (docs/spec/mutations/revisions.yaml, Refused).
            if !self.refused_kept(&lists, at, "spaces", &Value::String(id.clone())) {
                self.failed.push((
                    "lost",
                    format!(
                        "the deployment holds no space device {at} made by spaces:create\n  {id}"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether the deployment refused `record`, replayed across a reset, for writing an argument
    /// its device no longer holds the base of (docs/spec/fields/base.yaml, Restart).
    fn crossed(&self, record: &serde_json::Value) -> bool {
        record["message"].as_str().is_some_and(|message| {
            message.ends_with("was written from a state its device no longer holds.")
        }) && record["mutation"].as_str().is_some_and(|mutation| {
            (0..DEVICES).any(|of| self.replayed.contains(&(of, mutation.to_owned())))
        })
    }

    /// Each block one mark, or two devices' bold, wrote since the last quiet, its text still the
    /// text they painted, holds what the oracle computes from the acts alone (**marked**): bold
    /// over every scalar a set mark painted, or none left once cleared (docs/spec/fields/log.yaml,
    /// Valued, Rendered; docs/spec/fields/conflicts.yaml, Marks).
    fn marked(&mut self, blocks: &[serde_json::Value]) -> Result<(), String> {
        // A mark refused FORBIDDEN, its painter a viewer by the time it was pushed, painted
        // nothing (docs/spec/principles.yaml, Reach), nor did one carried across a reset
        // ([`Self::crossed`]).
        let rejected = self.world.socket.rejected()?;
        let unpainted: BTreeSet<String> = rejected
            .iter()
            .skip(std::mem::replace(&mut self.judged, rejected.len()))
            .filter(|record| record["code"].as_str() == Some("FORBIDDEN") || self.crossed(record))
            .filter_map(|record| record["mutation"].as_str().map(str::to_owned))
            .collect();
        let refused: BTreeSet<String> = self
            .world
            .socket
            .decided()?
            .iter()
            .filter(|record| {
                record["path"].as_str() == Some("blocks:mark")
                    && record["mutation"]
                        .as_str()
                        .is_some_and(|mutation| unpainted.contains(mutation))
            })
            .filter_map(|record| record["args"]["block"].as_str().map(str::to_owned))
            .collect();
        for (block, formatted) in std::mem::take(&mut self.formatted) {
            let (base, paints) = match formatted {
                Formatted::Painted { base, paint, .. } => (base, vec![paint]),
                Formatted::Merged { base, paints } => (base, paints.to_vec()),
                Formatted::Contested => continue,
            };
            let Some(row) = self.blocks.get(block).and_then(|made| {
                blocks
                    .iter()
                    .find(|row| row["key"].as_str() == Some(&made.key))
            }) else {
                continue;
            };
            let painted = row["key"]
                .as_str()
                .is_some_and(|key| !refused.contains(key));
            if !painted || row["text"].as_str() != Some(base.as_str()) {
                continue;
            }
            let bold: Vec<(u64, u64)> = row["content"]["marks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|mark| mark["key"] == "bold" && mark["value"] == true)
                .filter_map(|mark| Some((mark["from"].as_u64()?, mark["to"].as_u64()?)))
                .collect();
            let shown = |at: u32| {
                bold.iter()
                    .any(|(from, to)| (*from..*to).contains(&u64::from(at)))
            };
            let length = u32::try_from(base.chars().count()).unwrap_or(u32::MAX);
            let held = paints.iter().all(|paint| match paint.range(length) {
                (range, true) => range.into_iter().all(&shown),
                (_, false) => bold.is_empty(),
            });
            if !held {
                self.failed.push((
                    "marked",
                    format!(
                        "block {block}'s text holds other than the marks made over it\n  {paints:?} over {base:?}, the deployment holds {}",
                        row["content"]["marks"]
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Each file a device attached to a page that stands, the deployment holds as the device
    /// stored it (**filed**, principles.NoLoss): its `files` row under the attachment's token names
    /// a `_storage` file of the bytes' size whose sha256, which the oracle computes, Convex spells
    /// in base64 (docs/spec/files/upload.yaml, Order, Bind; files/storage.yaml, Digest); in a
    /// sealed space the file's envelope, never its bytes: a sha256 other than theirs and a size
    /// holding the header and each 64 KiB chunk sealed (docs/spec/fields/sealed.yaml, File,
    /// Attached); or the attaching device keeps the refused write among the page's refusals,
    /// `rejected`, of the block it made: a store emptied unread lost the file its upload awaited,
    /// and the replay naming it settles refused (docs/spec/storage/outbox.md, Kept;
    /// files/upload.yaml, Named).
    fn filed(&mut self) -> Result<(), String> {
        use sha2::Digest as _;
        let files = self.world.socket.rows("files")?;
        let stored = self.world.socket.rows("_storage")?;
        for index in 0..self.attached.len() {
            let attached = &self.attached[index];
            let (at, page, key) = (attached.by, attached.page, attached.key.clone());
            let token = format!("token-{key}");
            if self.pages.get(page).is_none_or(|made| made.bin != Bin::Out) || !self.own(at) {
                continue;
            }
            let file = files
                .iter()
                .find(|row| row["token"].as_str() == Some(token.as_str()))
                .and_then(|row| row["file"].as_str());
            let Some(file) = file else {
                // A second tab's account holds the store, so the call naming the file waits in the
                // partition it left (docs/spec/patterns.yaml, Subject).
                let parted = self.ousted(at)
                    && self.queued(at, &|path, args| {
                        path == "blocks:image"
                            && matches!(args, Value::Object(args)
                                if args.get("token") == Some(&Value::String(token.clone())))
                    });
                if !parted && !self.refused_attach(at, page, &key) {
                    self.failed.push((
                        "filed",
                        format!(
                            "the deployment holds no file of attachment {token} device {at} made, and the device keeps no rejected revision of its block"
                        ),
                    ));
                }
                continue;
            };
            let held = stored
                .iter()
                .find(|row| row["_id"].as_str() == Some(file))
                .map(|row| {
                    (
                        row["sha256"].as_str().map(str::to_owned),
                        row["size"].as_u64(),
                    )
                });
            let bytes = &self.attached[index].bytes;
            let made = (
                Some(super::base64(&sha2::Sha256::digest(bytes))),
                u64::try_from(bytes.len()).ok(),
            );
            let sealed = !self.keyless(&self.place(page));
            let enveloped = |size: u64| {
                let chunks = u64::try_from(bytes.len().div_ceil(65_536).max(1)).unwrap_or(u64::MAX);
                size >= chunks.saturating_mul(65_552).saturating_add(22)
            };
            let stands = match (&held, sealed) {
                (Some(held), false) => *held == made,
                (Some((sha256, Some(size))), true) => *sha256 != made.0 && enveloped(*size),
                _ => false,
            };
            if !stands {
                self.failed.push((
                    "filed",
                    format!(
                        "the deployment's file of attachment {token} device {at} made is not the file it stored\n  holds {held:?}, stored {made:?}"
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Whether the deployment refused the record that made block `block` and its device keeps that
    /// refusal (docs/spec/sync/peers.yaml, Waited, Released; mutations/revisions.yaml, Archive): a
    /// `rejected` revision of the row its call returned whose mutation is a refused record's of the
    /// call's function that inserted that row, and, for a split whose source its device lists, a
    /// `rejected` revision of the source under the same mutation, which the caller finds. A split's
    /// write over a co-member's room block goes once its reconnect's answer switches the row, so the
    /// deployment can refuse it before the co-member's insert lands.
    fn making(
        &mut self,
        block: usize,
        records: &BTreeMap<(String, String, String), Option<String>>,
        lists: &[Option<Unsaved>],
    ) -> Result<Maker, String> {
        let Some(made) = self.blocks.get(block) else {
            return Ok(Maker::Unkept);
        };
        let (Some(by), Some(row)) = (made.made.as_ref(), made.row.clone()) else {
            return Ok(Maker::Unkept);
        };
        let (at, call, page, from) = (by.by, by.call, made.page, made.from);
        let emptied = by.emptied;
        // A device standing in another account reads none of the partition it left, where its
        // refusals wait: judged again once it is back (docs/spec/patterns.yaml, Subject).
        if self.departed(at) {
            return Ok(Maker::Kept);
        }
        if self.lock(at) != Lock::Open {
            // docs/spec/mutations/revisions.yaml, Refused: a locked device's Not saved list still
            // names what it keeps.
            let listed = lists.get(at).and_then(Option::as_ref).is_some_and(|list| {
                list.listed
                    .iter()
                    .any(|kept| kept.get("rowId").and_then(Value::as_str) == row.as_str())
            });
            return Ok(if listed { Maker::Kept } else { Maker::Unkept });
        }
        let Some(id) = self.named(at, page) else {
            return Ok(Maker::Unkept);
        };
        let mut found = None;
        let (key, lineage) = (
            made.key.clone(),
            row.as_str().unwrap_or_default().to_owned(),
        );
        let refusal = |revision: &Value| {
            revision
                .get("mutationId")
                .and_then(Value::as_str)
                .filter(|_| archived(revision, &lineage, &key))
                .and_then(|mutation| {
                    let named = (mutation.to_owned(), call.to_owned(), lineage.clone());
                    let absent = records.get(&named)?;
                    Some((named.0, absent.clone()))
                })
        };
        let barred = self.barred(lists, at, page);
        self.block_revisions((at, barred), &id, &row, &mut |revision| {
            found = refusal(revision);
            found.is_some()
        })?;
        if barred.is_some() {
            return Ok(match (found, from) {
                (None, _) => Maker::Unkept,
                (Some(_), None) => Maker::Kept,
                (Some((mutation, absent)), Some(from)) => Maker::Split {
                    at,
                    page: (page, id),
                    from,
                    mutation,
                    absent,
                    emptied,
                },
            });
        }
        // docs/spec/mutations/revisions.yaml, Own, Refused: a row gone, or one an emptied or reset
        // store no longer proves absent, has a history that answers the deployment's copy; the
        // page's refusals still name it.
        if found.is_none() && (emptied || self.rotated || self.listed(at, block).is_none()) {
            let page = [("id", id.clone())];
            self.history(at, ("rev:refused", &page), &mut |revision| {
                found = refusal(revision);
                found.is_some()
            })?;
        }
        // docs/spec/storage/ids.md, Normalize
        if emptied
            && let Some((_, newest)) = self.revisions(at, id.clone())?
            && rejected(&newest).is_some()
            && newest
                .get("value")
                .and_then(|value| value.get("key"))
                .and_then(Value::as_str)
                == Some(key.as_str())
            && newest.get("rowId").and_then(Value::as_str) != Some(lineage.as_str())
        {
            self.failed.push((
                "named",
                format!(
                    "device {at}'s newest revision names block {key} otherwise than its call did\n  {:?}, not {lineage}",
                    newest.get("rowId")
                ),
            ));
        }
        let Some((mutation, absent)) = found else {
            return Ok(Maker::Unkept);
        };
        Ok(match from {
            None => Maker::Kept,
            Some(from) => Maker::Split {
                at,
                page: (page, id),
                from,
                mutation,
                absent,
                emptied,
            },
        })
    }

    /// Block `row`'s revisions of page `id` on device `at` (`rev:block`), newest first, each handed
    /// to `visit` until it answers true or the list is done; a page still loading ends the walk.
    /// Where its account was expelled from the page's space the walk is of `barred`, the refusals
    /// its device keeps ([`Self::barred`]).
    fn block_revisions(
        &mut self,
        (at, barred): (usize, Option<&[Value]>),
        id: &Value,
        row: &Value,
        visit: &mut dyn FnMut(&Value) -> bool,
    ) -> Result<(), String> {
        if let Some(kept) = barred {
            let of = |revision: &&Value| {
                revision.get("table").and_then(Value::as_str) == Some("blocks")
                    && revision.get("rowId") == Some(row)
            };
            let mut newest: Vec<Value> = kept.iter().filter(of).map(decoded).collect();
            newest.sort_by(|a, b| created(b).total_cmp(&created(a)));
            let _found = newest.iter().any(visit);
            return Ok(());
        }
        let args = [("id", id.clone()), ("block", row.clone())];
        self.history(at, ("rev:block", &args), visit).map(drop)
    }

    /// Every `rejected` revision device `at` keeps, where its account was expelled from page
    /// `page`'s space: the app's own access check refuses that account the page's revisions
    /// (principles.Reach), as Convex's would, so what the device keeps stands for what its app
    /// would list (principles.NoLoss; docs/spec/mutations/revisions.yaml, Refused), none while its
    /// Not saved list loads. None where the account reads the page.
    fn barred<'a>(
        &self,
        lists: &'a [Option<Unsaved>],
        at: usize,
        page: usize,
    ) -> Option<&'a [Value]> {
        let space = &self.pages.get(page)?.space;
        self.removed
            .get(at)?
            .as_ref()
            .filter(|expelled| expelled.space == *space)?;
        let read = lists.get(at).and_then(Option::as_ref);
        Some(read.map_or(&[][..], |list| list.kept.as_slice()))
    }

    /// The revisions `query` pages to device `at` for `args`, newest first, each handed to `visit`
    /// until it answers true or the list is done: false where a page did not load.
    fn history(
        &mut self,
        at: usize,
        (query, args): (&str, &[(&str, Value)]),
        visit: &mut dyn FnMut(&Value) -> bool,
    ) -> Result<bool, String> {
        let mut cursor = Value::Null;
        loop {
            // One revision a page, so every row holding more than one is read across pages.
            let opts = object(&[("numItems", Value::Float64(1.0)), ("cursor", cursor)]);
            let mut asked = args.to_vec();
            asked.push(("paginationOpts", opts));
            let Some(listed) = self
                .world
                .loaded(at, CallKind::Query, query, &object(&asked))?
            else {
                return Ok(false);
            };
            if let Some(Value::Array(revisions)) = listed.get("page")
                && revisions.iter().any(&mut *visit)
            {
                return Ok(true);
            }
            match (listed.get("isDone"), listed.get("continueCursor")) {
                (Some(Value::Boolean(false)), Some(next @ Value::String(_))) => {
                    cursor = next.clone();
                }
                _ => return Ok(true),
            }
        }
    }

    /// Whether device `at`, open, lists among page `page`'s refusals the `rejected` revision of the
    /// block it made under `key` (docs/spec/mutations/revisions.yaml, Archive, Scope, Refused).
    fn refused_attach(&mut self, at: usize, page: usize, key: &str) -> bool {
        let Some(id) = self.named(at, page) else {
            return false;
        };
        if self.lock(at) != Lock::Open {
            return false;
        }
        let mut found = false;
        let listed = self.history(at, ("rev:refused", &[("id", id)]), &mut |revision| {
            found = rejected(revision).is_some()
                && revision.get("table").and_then(Value::as_str) == Some("blocks")
                && revision
                    .get("value")
                    .and_then(|value| value.get("key"))
                    .and_then(Value::as_str)
                    == Some(key);
            found
        });
        listed.is_ok() && found
    }

    /// Each open view of a quiet world shows what the deployment answers another client of the
    /// account its device is signed in to asking the same query, as the canonical encoding writes both (**answered**,
    /// principles.Deterministic: online, an answer is the deployment's copy): the page and its
    /// space, of the room's pages. The in-process deployment pages no other client, so
    /// `pages:blocks` is held by **online** instead, and a private space's sealed fields answer
    /// another client as envelopes, so its pages are held by **lost** and **online**.
    fn copied(
        &mut self,
        kept_refused: &BTreeSet<usize>,
        parted: &BTreeSet<usize>,
    ) -> Result<(), String> {
        for page in 0..self.pages.len() {
            for at in 0..DEVICES {
                let Some(View {
                    get,
                    blocks: listed,
                    ..
                }) = self.pages[page].views[at].clone()
                else {
                    continue;
                };
                let made = &self.pages[page];
                if made.bin != Bin::Out
                    || made.space != self.space
                    || self.turned(at)
                    || self.withholding(at)
                {
                    continue;
                }
                let (id, by) = (made.id.clone(), made.by);
                // A missing create its maker keeps refused never landed, so no other client
                // reads its page; its space still answers alike (docs/spec/mutations/revisions.yaml,
                // Refused).
                let created = !kept_refused.contains(&page);
                let asked = [
                    (created.then_some(get), "pages:get", object(&[("id", id)])),
                    (
                        Some(listed + 1),
                        "spaces:get",
                        object(&[("id", self.place(page))]),
                    ),
                ];
                for (watch, name, args) in asked {
                    let Some(watch) = watch else {
                        continue;
                    };
                    let shown = match self.answer(at, watch) {
                        Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                        _ => None,
                    };
                    // A page queued in the partition its maker left never landed, so no client
                    // asks the deployment for it; its maker's device, in another account, shows
                    // none of it (principles.Reach).
                    if name == "pages:get"
                        && parted.contains(&page)
                        && (at != by || !matches!(shown, Some(Value::Object(_))))
                    {
                        continue;
                    }
                    let deployed = self.deployed(at, name, &args)?;
                    if shown.as_ref().map(renamed) != deployed.as_ref().map(renamed) {
                        self.failed.push((
                            "answered",
                            format!(
                                "device {at}'s {name} of page {page} shows other than the deployment answers\n  shows {}\n  the deployment answers {}",
                                shown.as_ref().map_or_else(|| "nothing".to_owned(), storage::json::text),
                                deployed.as_ref().map_or_else(|| "nothing".to_owned(), storage::json::text),
                            ),
                        ));
                    }
                }
            }
        }
        for at in 0..DEVICES {
            self.searched(at)?;
            if let Some(Some(palette)) = self.searches.palettes.get_mut(at) {
                palette.ranked = Ranked::Copied;
            }
        }
        self.searches.quieted = self
            .asked(0, "spaces:get", &object(&[("id", self.space.clone())]))?
            .1;
        Ok(())
    }

    /// Who ranks a search device `at` asks now ([`Ranked`]).
    fn ranker(&mut self, at: usize) -> Result<Ranked, String> {
        if self.online(at) || self.pending.iter().any(|pending| pending.at == at) {
            return Ok(Ranked::Copied);
        }
        let now = self
            .asked(at, "spaces:get", &object(&[("id", self.space.clone())]))?
            .1;
        Ok(match (now, &self.searches.quieted) {
            (Some(version), Some(quieted)) if version == *quieted => Ranked::Own { version },
            _ => Ranked::Copied,
        })
    }

    /// Whether device `at`'s search palette lists what the deployment answers the same search
    /// (**searched**, docs/spec/search/parity.yaml): at a quiet, its copy of the deployment's
    /// answer, run again on each write to the table (docs/spec/queries.yaml, Reruns); offline,
    /// once it answers, its own ranking ([`Ranked::Own`]) of the rows the deployment holds, in
    /// Convex's order (search/rank.yaml) while the deployment stands at its version and the device
    /// has made no call.
    fn searched(&mut self, at: usize) -> Result<(), String> {
        let Some(Palette {
            watch,
            query,
            ranked,
        }) = self.searches.palettes.get(at).cloned().flatten()
        else {
            return Ok(());
        };
        let online = self.online(at);
        let shown = match self.answer(at, watch) {
            Some(CoreAnswer::Returned { value }) => {
                Value::decode(value).ok().and_then(super::page_rows)
            }
            _ => None,
        };
        if !online
            && (shown.is_none()
                || ranked == Ranked::Copied
                || self.pending.iter().any(|pending| pending.at == at))
        {
            return Ok(());
        }
        let args = super::paginated(&[
            ("space", self.space.clone()),
            ("query", Value::String(query.clone())),
        ]);
        let (deployed, version) = self.asked(at, "pages:search", &args)?;
        if let Ranked::Own { version: asked } = &ranked
            && !online
            && version.as_ref() != Some(asked)
        {
            return Ok(());
        }
        let deployed = deployed.and_then(super::page_rows);
        let listed = |rows: &Option<Vec<Value>>| {
            rows.as_ref()
                .map(|rows| renamed(&Value::Array(rows.clone())))
        };
        if listed(&shown) != listed(&deployed) {
            let text = |rows: &Option<Vec<Value>>| {
                rows.as_ref().map_or_else(
                    || "nothing".to_owned(),
                    |rows| storage::json::text(&Value::Array(rows.clone())),
                )
            };
            let state = if online { "online" } else { "offline" };
            self.failed.push((
                "searched",
                format!(
                    "device {at}'s pages:search, {state}, lists other than the deployment answers\n  for {query:?}\n  lists {}\n  the deployment answers {}",
                    text(&shown),
                    text(&deployed),
                ),
            ));
        }
        Ok(())
    }

    /// What the deployment answers another client of the account device `at` is signed in to,
    /// which a reauth may have made the co-member's, asking `name` of `args`: `None` where it
    /// answers no value.
    fn deployed(&mut self, at: usize, name: &str, args: &Value) -> Result<Option<Value>, String> {
        Ok(self.asked(at, name, args)?.0)
    }

    /// [`Self::deployed`], with the deployment's version as its transition names it.
    fn asked(
        &mut self,
        at: usize,
        name: &str,
        args: &Value,
    ) -> Result<(Option<Value>, Option<String>), String> {
        let token = self.world.renewed(&self.world.peer(at)?.token);
        self.read_as(Some(&token), name, args)
    }

    /// What the deployment answers a client holding `token` asking `name` of `args`, each row they
    /// name by its hosted id as such a client names it ([`Self::hosting`]), with the deployment's
    /// version as its transition names it.
    fn read_as(
        &mut self,
        token: Option<&str>,
        name: &str,
        args: &Value,
    ) -> Result<(Option<Value>, Option<String>), String> {
        let hosted = self
            .hosting(args, &mut BTreeMap::new(), true)?
            .ok_or("an argument names no row")?;
        let args: serde_json::Value = serde_json::from_str(&storage::json::text(&hosted))
            .map_err(|error| error.to_string())?;
        let frame = serde_json::json!({
            "type": "ModifyQuerySet",
            "baseVersion": 1,
            "newVersion": 2,
            "modifications": [{ "type": "Add", "queryId": 0, "udfPath": name, "args": [args] }],
        });
        let frames = self.world.socket.read_as(token, &frame.to_string())?;
        let Some((modification, version)) = frames
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .find_map(|transition| {
                let modification = transition["modifications"]
                    .as_array()?
                    .iter()
                    .find(|modification| modification["queryId"] == 0)
                    .cloned()?;
                Some((modification, transition["endVersion"]["ts"].to_string()))
            })
        else {
            return Ok((None, None));
        };
        if modification["type"] != "QueryUpdated" {
            return Ok((None, Some(version)));
        }
        storage::json::value(&modification["value"].to_string())
            .map(|value| (Some(value), Some(version)))
            .map_err(|error| error.to_string())
    }

    /// A block key no call took before.
    fn key(&mut self) -> String {
        self.keys += 1;
        format!("oracle-{}", self.keys)
    }

    /// The id device `at`'s editor names page `page` by: the one its view shows, as the demo's
    /// editor takes it from the query it renders (the hosted id once the page landed), else the
    /// one its create answered.
    fn named(&self, at: usize, page: usize) -> Option<Value> {
        if let Some(Value::Object(shown)) = self.shown(at, page)
            && let Some(Value::Object(row)) = shown.get("page")
            && let Some(id @ Value::String(_)) = row.get("_id")
        {
            return Some(id.clone());
        }
        self.pages.get(page).map(|made| made.id.clone())
    }

    /// The deployment's id of the page whose [`Page::id`] is `id`: the first of its names, its
    /// own and each device's, that a row of `pages` holds.
    fn hosted(&self, id: &str, pages: &[serde_json::Value]) -> Option<String> {
        let page = self
            .pages
            .iter()
            .position(|made| made.id.as_str() == Some(id));
        std::iter::once(Some(Value::String(id.to_owned())))
            .chain((0..DEVICES).map(|at| page.and_then(|page| self.named(at, page))))
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .find(|name| pages.iter().any(|row| row["_id"].as_str() == Some(name)))
    }

    /// `blocks:insert`'s arguments for a top-level paragraph of `page` (named `id`) under `key`.
    fn paragraph(&self, page: usize, id: Value, key: &str, text: String) -> Value {
        object(&[
            ("space", self.place(page)),
            ("page", id),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("key", Value::String(key.to_owned())),
            ("type", Value::String("paragraph".to_owned())),
            ("props", object(&[])),
            ("text", Value::String(text)),
        ])
    }

    /// The space page `page` is in.
    fn place(&self, page: usize) -> Value {
        self.pages
            .get(page)
            .map_or_else(|| self.space.clone(), |made| made.space.clone())
    }

    /// Whether page `page` is device `at`'s: the room's are both members', a sample Alice's.
    fn member(&self, at: usize, page: usize) -> bool {
        self.pages.get(page).is_some_and(|made| {
            made.alone
                .is_none_or(|alone| self.user(alone) == self.user(at))
        })
    }

    /// Whether device `at`'s keys load in the account it stands in ([`Self::locks`]).
    fn lock(&self, at: usize) -> Lock {
        self.account(at)
            .and_then(|account| self.locks.get(&(at, account)))
            .copied()
            .unwrap_or(Lock::New)
    }

    fn lock_mut(&mut self, at: usize) -> &mut Lock {
        let account = self.account(at).unwrap_or_default();
        self.locks.entry((at, account)).or_insert(Lock::New)
    }

    /// The account device `at`'s session stands in: its own, or the co-member's a `reauth`
    /// signed it in to.
    fn account(&self, at: usize) -> Option<&'static str> {
        let held = self.world.renewed(&self.world.peers.get(at)?.token);
        self.world
            .peers
            .iter()
            .map(|peer| peer.user)
            .find(|user| super::token(user) == held)
    }

    /// The account device `at` is its user's device of, whichever its session stands in.
    fn user(&self, at: usize) -> Option<&'static str> {
        self.world.peers.get(at).map(|peer| peer.user)
    }

    /// Device `at`'s co-member: the first device of the room's other account.
    fn co(&self, at: usize) -> usize {
        (0..DEVICES)
            .find(|other| self.user(*other) != self.user(at))
            .unwrap_or(at)
    }

    /// Device `at`'s account's other device that is not locked, which can approve it: both signed
    /// in as their own account, since a device a `reauth` signed in as the co-member's stands in
    /// that account's partition, which holds no keys of the request's account
    /// (docs/spec/patterns.yaml, Subject; docs/spec/sync/keys.yaml, Approved).
    fn twin(&self, at: usize) -> Option<usize> {
        if !self.own(at) {
            return None;
        }
        (0..DEVICES).find(|other| {
            *other != at
                && self.user(*other) == self.user(at)
                && self.lock(*other) == Lock::Open
                && self.own(*other)
                // A keychain that refused it holds no device key to approve with until its next
                // launch (docs/spec/sync/keys.yaml, Unlocked).
                && !self.unslotted(*other)
        })
    }

    /// Whether device `at`'s host stopped replication and the world has not started it again.
    fn stopping(&self, at: usize) -> bool {
        self.replication.get(at) == Some(&Replication::Asked)
    }

    /// Whether device `at`'s keychain refuses its slot reads until it opens again
    /// (docs/spec/runtime/kernel.yaml, Slotted).
    fn unslotted(&self, at: usize) -> bool {
        self.world
            .peer(at)
            .is_ok_and(|peer| peer.keychain == Keychain::Refused)
    }

    /// Whether device `at`, its slot unreadable, made a space whose first `Key` still trails its
    /// root: a push sealed under it, and every call behind that push, waits until the app opens
    /// again (docs/spec/sync/keys.yaml, Borne, Withheld).
    fn trailing(&mut self, at: usize) -> Result<bool, String> {
        if !self.unslotted(at) {
            return Ok(false);
        }
        let rings = self.world.socket.rows("keyrings")?;
        let spaces = self.world.socket.rows("spaces")?;
        Ok(spaces.iter().any(|space| {
            let ids = [space["_id"].as_str(), space["embedded"]["lineage"].as_str()];
            ids.iter()
                .flatten()
                .any(|id| self.spaces.get(*id) == Some(&at))
                && rings.iter().any(|ring| {
                    ring["status"]["kind"] == "staged"
                        && ring["succeeds"].is_null()
                        && ids.contains(&ring["row"].as_str())
                })
        }))
    }

    /// Whether device `at`'s outbox holds a cell edit whose `field` is `value` behind a root
    /// whose `Key` trails ([`Self::trailing`]): its own view shows it, the deployment not yet.
    fn cell_held(&mut self, at: usize, (field, value): (&str, &str)) -> Result<bool, String> {
        Ok(self.trailing(at)?
            && self.queued(at, &|path, args| {
                path == "blocks:cell"
                    && matches!(args, Value::Object(args)
                        if matches!(args.get(field), Some(Value::String(held)) if held == value))
            }))
    }

    /// Whether device `at`'s outbox holds a call `matching`.
    fn queued(&self, at: usize, matching: &dyn Fn(&str, &Value) -> bool) -> bool {
        let mut held = false;
        self.world.peer(at).is_ok_and(|peer| {
            peer.driven
                .core
                .outbox_calls(&mut |call| held |= matching(&call.path, &call.args))
                .is_ok()
        }) && held
    }

    /// Whether device `at`, holding no key (its keychain refusing its slot, or its account
    /// locked), holds a push unsent for want of one, and every call behind it: a `spaces:create`,
    /// whose root it has yet to sign, or a call carrying a sealed value, whose root's records
    /// trail until its keys load (docs/spec/sync/keys.yaml, Borne, Withheld). Every watch reading
    /// a table a replayed one writes loads until they go (docs/spec/storage/outbox.md, Hidden).
    fn withholding(&self, at: usize) -> bool {
        (self.unslotted(at) || self.lock(at) != Lock::Open) && self.queued(at, &wants_key)
    }

    /// Whether device `at`'s outbox holds a call `matching` names at or behind a push it holds
    /// unsent for want of a key ([`Self::withholding`]); one queued ahead of it nothing holds.
    fn held_back(&self, at: usize, matching: &dyn Fn(&str, &Value) -> bool) -> bool {
        let (mut wanting, mut held) = (false, false);
        self.withholding(at)
            && self.world.peer(at).is_ok_and(|peer| {
                peer.driven
                    .core
                    .outbox_calls(&mut |call| {
                        wanting |= wants_key(&call.path, &call.args);
                        held |= wanting && matching(&call.path, &call.args);
                    })
                    .is_ok()
            })
            && held
    }

    /// The savepoints block `block`'s page took so far.
    fn saved(&self, block: usize) -> u64 {
        self.blocks
            .get(block)
            .and_then(|made| self.saves.get(&made.page))
            .copied()
            .unwrap_or(0)
    }

    /// Whether device `at` left `space` and has not joined it again: the deployment answers it as
    /// no member of it.
    fn has_quit(&self, at: usize, space: &Value) -> bool {
        self.quit[at].as_ref() == Some(space) && self.inside[at].as_ref() != Some(space)
    }

    /// Whether device `at` is signed in as its own account.
    fn own(&self, at: usize) -> bool {
        self.world
            .peer(at)
            .is_ok_and(|peer| self.world.renewed(&peer.token) == super::token(peer.user))
    }

    /// Whether device `at` has left the partition its account's writes wait in
    /// (docs/spec/patterns.yaml, Subject).
    fn departed(&self, at: usize) -> bool {
        !self.own(at) || self.ousted(at)
    }

    /// Whether device `at` is its account's first device, the one whose screens share its spaces
    /// and change roles in them: the world keeps one account's invites, joins and asked roles
    /// once.
    fn first(&self, at: usize) -> bool {
        self.co(self.co(at)) == at
    }

    /// Whether the deployment sends device `at`'s socket no transitions.
    fn stalled(&self, at: usize) -> bool {
        self.world
            .peer(at)
            .is_ok_and(|peer| self.world.socket.stalled.contains(&peer.session))
    }

    /// The keys of every block split from `block`, or from one split from it.
    fn split_from(&self, block: usize) -> Vec<String> {
        self.blocks
            .iter()
            .filter(|made| {
                let mut from = made.from;
                while let Some(at) = from {
                    if at == block {
                        return true;
                    }
                    from = self.blocks.get(at).and_then(|made| made.from);
                }
                false
            })
            .map(|made| made.key.clone())
            .collect()
    }

    /// Whether page `page` was trashed, or may be.
    fn trashed(&self, page: usize) -> bool {
        self.pages
            .get(page)
            .is_some_and(|made| made.bin != Bin::Out)
    }

    /// Whether block `block` is gone, or its page trashed.
    fn away(&self, block: usize) -> bool {
        self.gone(block)
            || self
                .blocks
                .get(block)
                .is_some_and(|made| self.trashed(made.page))
    }

    /// The blocks the world's acts drew, a paste's lines aside: what [`BLOCKS`] bounds.
    fn drawn(&self) -> usize {
        self.blocks.iter().filter(|made| !made.pasted).count()
    }

    /// Whether block `block`, or one it was split from, was removed, or a removal of it is
    /// waiting: a call made after it runs over it, on the device or at the deployment.
    fn gone(&self, block: usize) -> bool {
        let mut at = Some(block);
        while let Some(block) = at {
            if self.removed(block) {
                return true;
            }
            at = self.blocks.get(block).and_then(|made| made.from);
        }
        false
    }

    /// Whether block `block` itself, or one it stands beneath, was removed, or a removal of it is
    /// waiting.
    fn removed(&self, block: usize) -> bool {
        self.blocks.get(block).is_some_and(|made| {
            made.under.is_some_and(|under| self.removed(under))
                || !matches!(made.removed, Removal::Kept)
                || self.pending.iter().any(
                    |pending| matches!(pending.then, Then::Remove { block: removed } if removed == block),
                )
        })
    }

    /// The first check that failed: its name and what it found.
    pub(super) fn check(&self) -> Option<(&'static str, String)> {
        if let Some((name, found)) = self.failed.first() {
            return Some((*name, found.clone()));
        }
        for (at, peer) in self.world.peers.iter().enumerate() {
            if peer.overlaps > 0 {
                return Some((
                    "marked",
                    format!(
                        "device {at}'s host found two writes of one slot's marker asked at once\n  failed {:?}",
                        peer.failed
                    ),
                ));
            }
            if peer.uncounted > 0 {
                return Some((
                    "marked",
                    format!(
                        "device {at} sent {} frame(s) while its host's last marker write was refused",
                        peer.uncounted
                    ),
                ));
            }
        }
        for page in 0..self.pages.len() {
            for at in 0..DEVICES {
                let Some(Value::Object(shown)) = self.shown(at, page) else {
                    continue;
                };
                let held = shown.get("page").is_some_and(|page| *page != Value::Null);
                if held && shown.get("meta").is_none_or(|meta| *meta == Value::Null) {
                    return Some((
                        "whole",
                        format!("device {at} shows page {page} with no meta"),
                    ));
                }
                if let Some(found) = self.agreed(at, page, usize::MAX) {
                    return Some(("agreed", found));
                }
            }
        }
        None
    }

    /// Whether device `at`'s view of `page`, one release of one client, lists each block once
    /// across every level and page it loaded, and each level in the order its index keeps it, by
    /// `order` and then `_creationTime` (docs/spec/queries.yaml, Together;
    /// docs/spec/queries.yaml, Paged), as its core had released it after its first
    /// `upto` publications: what it found where not.
    fn agreed(&self, at: usize, page: usize, upto: usize) -> Option<String> {
        let levels = self.levels(at, page, upto)?;
        // The device's reach keys the class: a release torn online and one torn offline are
        // two defects.
        let reach = if self.reached(at) {
            "reaching the deployment"
        } else {
            "out of the deployment's reach"
        };
        let field = |row: &Value, name: &str| match row {
            Value::Object(row) => row.get(name).cloned(),
            _ => None,
        };
        let ids: Vec<Option<Value>> = levels
            .iter()
            .flat_map(|level| level.rows.iter().map(|row| field(row, "key")))
            .collect();
        let mut seen = Vec::with_capacity(ids.len());
        for id in &ids {
            if seen.contains(&id) {
                return Some(format!(
                    "device {at} {reach} lists a block of page {page} twice\n  {id:?} in {ids:?}"
                ));
            }
            seen.push(id);
        }
        for level in &levels {
            let placed: Vec<(String, f64)> = level
                .rows
                .iter()
                .map(|row| {
                    let order = match field(row, "order") {
                        Some(Value::String(order)) => order,
                        _ => String::new(),
                    };
                    let created = match field(row, "_creationTime") {
                        Some(Value::Float64(created)) => created,
                        _ => f64::NAN,
                    };
                    (order, created)
                })
                .collect();
            let ordered = placed.windows(2).all(|pair| {
                pair[0].0 < pair[1].0 || (pair[0].0 == pair[1].0 && pair[0].1 < pair[1].1)
            });
            if !ordered {
                return Some(format!(
                    "device {at} {reach} lists a level of page {page} out of its order\n  under {:?}: {placed:?}",
                    level.parent
                ));
            }
        }
        None
    }

    /// Whether device `at`'s whole view of `page` lists its body as the deployment holds it once
    /// the world is quiet: every level the deployment holds under a block the view lists, each in
    /// its index's order, each block by its key and text (principles.Deterministic: online, an
    /// answer is the deployment's copy). Silent while a level the view reads is not whole.
    fn bodied(
        &self,
        (at, page): (usize, usize),
        pages: &[serde_json::Value],
        rows: &[serde_json::Value],
    ) -> Option<String> {
        let levels = self.levels(at, page, usize::MAX)?;
        if levels.iter().any(|level| !level.whole) {
            return None;
        }
        let made = self.pages.get(page)?;
        let id = made.id.as_str()?;
        let hosted = pages
            .iter()
            .find(|row| {
                row["_id"].as_str() == Some(id) || row["embedded"]["lineage"].as_str() == Some(id)
            })?
            .get("_id")?
            .clone();
        let mut held: Vec<&serde_json::Value> =
            rows.iter().filter(|row| row["page"] == hosted).collect();
        held.sort_by(|a, b| {
            let created =
                |row: &serde_json::Value| row["_creationTime"].as_f64().unwrap_or_default();
            a["order"]
                .as_str()
                .cmp(&b["order"].as_str())
                .then(created(a).total_cmp(&created(b)))
        });
        let mut deployed = Vec::new();
        body(&mut deployed, (0, None), &|parent: Option<&str>| {
            held.iter()
                .filter(|row| row["parent"].as_str() == parent)
                .map(|row| {
                    (
                        row["key"].as_str().map(str::to_owned),
                        row["text"].as_str().map(str::to_owned),
                        row["_id"].as_str().map(str::to_owned),
                    )
                })
                .collect()
        });
        let text = |row: &Value, name: &str| match row {
            Value::Object(row) => match row.get(name) {
                Some(Value::String(text)) => Some(text.clone()),
                _ => None,
            },
            _ => None,
        };
        // A block made in a partition its device has left shows through the room's frames
        // until that partition's next session pushes it (**kept**).
        let attached = (self.attached.iter())
            .filter(|attached| self.departed(attached.by))
            .map(|attached| attached.key.as_str());
        let unpushed: BTreeSet<&str> = self
            .blocks
            .iter()
            .filter(|block| block.made.as_ref().is_some_and(|by| self.departed(by.by)))
            .map(|block| block.key.as_str())
            .chain(attached)
            .chain(
                (self.pried.iter())
                    .filter(|(by, ..)| self.departed(*by))
                    .map(|(_, key, ..)| key.as_str()),
            )
            .filter(|key| !rows.iter().any(|row| row["key"].as_str() == Some(key)))
            .collect();
        let mut shown = Vec::new();
        body(&mut shown, (0, None), &|parent: Option<&str>| {
            levels
                .iter()
                .find(|level| match (&level.parent, parent) {
                    (Value::Null, None) => true,
                    (Value::String(id), Some(parent)) => id == parent,
                    _ => false,
                })
                .map_or_default(|level| {
                    level
                        .rows
                        .iter()
                        .map(|row| (text(row, "key"), text(row, "text"), text(row, "_id")))
                        .filter(|(key, ..)| {
                            key.as_deref().is_none_or(|key| !unpushed.contains(key))
                        })
                        .collect()
                })
        });
        (shown != deployed).then(|| {
            format!(
                "device {at} shows page {page}'s body other than the deployment holds it\n  shows {shown:?}\n  the deployment holds {deployed:?}"
            )
        })
    }

    /// What each page subscription of this history's devices brought stays within three times what
    /// it brought new (**restated**).
    fn restated() -> Option<String> {
        remote::restated::outweighed().map(|(held, lacked)| {
            format!(
                "a page subscription brought {held} bytes of documents it held beside {lacked} new"
            )
        })
    }

    /// No device's core ended in a turn of its host (**ran**; docs/spec/runtime/calls.yaml, Ended,
    /// Terminal).
    fn ran(&self) -> Option<String> {
        self.world.peers.iter().find_map(|peer| {
            let failure = peer.ended.first()?;
            Some(format!("{}'s core ended: {failure}", peer.user))
        })
    }

    /// The step `act` taken and checked: the check that failed, if one did.
    pub(super) fn step(&mut self, act: &Act) -> Result<Option<(&'static str, String)>, String> {
        // A relaunched device's core counts its changes from none.
        if let Act::Relaunch { at } = *act {
            self.went.retain(|went| went.at != at);
            for page in 0..self.pages.len() {
                self.went_view(at, page, 0);
            }
        }
        self.act(act)?;
        self.recreated()?;
        self.account_stood();
        if let Some(found) = self.ran() {
            return Ok(Some(("ran", found)));
        }
        for at in 0..DEVICES {
            if !self.online(at) {
                self.searched(at)?;
            }
        }
        if let Some(found) = self.landed() {
            return Ok(Some(("landed", found)));
        }
        // Every replayed write is answered by a quiet, so its excuse ends once the quiet's releases
        // are checked.
        if matches!(act, Act::Quiet) {
            for at in 0..DEVICES {
                self.unkept(at, usize::MAX);
            }
            for made in self
                .blocks
                .iter_mut()
                .filter_map(|block| block.made.as_mut())
            {
                made.replayed = false;
            }
        }
        if let Some(found) = self.granted() {
            return Ok(Some(("granted", found)));
        }
        if let Some(found) = Self::restated() {
            return Ok(Some(("restated", found)));
        }
        if let Some(found) = self.printed() {
            return Ok(Some(("named", found)));
        }
        if let Some(found) = self.disclosed(matches!(act, Act::Quiet))? {
            return Ok(Some(("disclosed", found)));
        }
        if let Some(failed) = self.world.socket.uncarried()?.first() {
            let found = format!(
                "the deployment failed a carried push of seat {}: {}",
                failed["seat"], failed["error"]
            );
            return Ok(Some(("carried", found)));
        }
        Ok(self.check())
    }

    /// Whether a device's record names match its held page prints (**named**;
    /// docs/spec/sync/pages.yaml, Fingerprint): a device with no client keeps no print's name, and
    /// no release finds its record's name already gone, so no number a print keeps can come to
    /// name another row once its record's slot is reused. What it found where one did not.
    fn printed(&self) -> Option<String> {
        self.world.peers.iter().enumerate().find_map(|(at, peer)| {
            let (names, misnamed) = peer.driven.core.named();
            (names > 0 || misnamed > 0).then(|| {
                format!(
                    "device {at} keeps {names} print names with no client and released {misnamed} names it did not hold"
                )
            })
        })
    }

    /// Whether every call a device's core served ran under the identity and partition its store
    /// stood in as it served it, never a grant a change of identity or gate in its turn ended
    /// (**granted**; docs/spec/runtime/kernel.yaml, Admitted, Gated). What it found where one did
    /// not.
    fn granted(&self) -> Option<String> {
        self.world.peers.iter().enumerate().find_map(|(at, peer)| {
            let ungranted = peer.driven.core.ungranted();
            (ungranted > 0).then(|| {
                format!(
                    "device {at} served {ungranted} calls under a grant its store no longer stood in"
                )
            })
        })
    }

    /// Whether every answer a device's core published shows each of its watches only rows the
    /// deployment answers that query to the account the watch's provider stood in as the core
    /// published it, never a row it answers another account (**disclosed**; principles.Reach;
    /// docs/spec/runtime/kernel.yaml, Admitted; docs/spec/patterns.yaml, Subject). That
    /// account is the one the token of the provider's last admission names, none before its first
    /// or where it named none, and a row is compared by its ids as the deployment spells them, each
    /// minted id by the row carrying it as its lineage (docs/spec/storage/ids.md, First). A row
    /// naming an id no row of the deployment carries yet waits for the first step one does, and is
    /// held to what the deployment answers then, before a later act can change who reads it; in a
    /// quiet world such an id names a row the deployment never held, as written. What it found
    /// where one did.
    #[expect(
        clippy::too_many_lines,
        reason = "one walk of each publication: its rows, and its failure or `null`"
    )]
    fn disclosed(&mut self, quiet: bool) -> Result<Option<String>, String> {
        let users: Vec<&'static str> = self.world.peers.iter().map(|peer| peer.user).collect();
        let (mut delivered, mut blanks) = (Vec::new(), Vec::new());
        for at in 0..DEVICES {
            // A tab of its device's own account reads its device's source, so an admission of
            // either names both (docs/spec/runtime/kernel.yaml, Admitted).
            let tab = self.tabs[at].as_ref().filter(|tab| !tab.other);
            let shared = tab.map(|tab| tab.provider);
            let Some(peer) = self.world.peers.get_mut(at) else {
                continue;
            };
            let driven = &mut peer.driven;
            let published = driven.published.as_deref().unwrap_or_default();
            let (since, upto) = (driven.read, published.len());
            for publication in published.get(since..upto).unwrap_or_default() {
                let value = match &publication.answer {
                    Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                    _ => None,
                };
                let failure = match &publication.answer {
                    Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                        Some(failure)
                    }
                    _ => None,
                };
                if failure.is_some() || value == Some(Value::Null) {
                    for (made, name, args) in &publication.recipients {
                        blanks.push(Blank {
                            at,
                            cleared: publication.cleared.contains(made),
                            token: publication.token(&driven.identities, *made, shared),
                            name: name.clone(),
                            args: args.clone(),
                            failure: failure.cloned(),
                        });
                    }
                }
                let Some(value) = value else {
                    continue;
                };
                let mut rows = Vec::new();
                held_rows(&value, &mut rows);
                if rows.is_empty() {
                    continue;
                }
                for (made, name, args) in &publication.recipients {
                    let token = publication.token(&driven.identities, *made, shared);
                    delivered.push(Delivered {
                        at,
                        cleared: publication.cleared.contains(made),
                        since,
                        upto,
                        identity: publication.identity,
                        token,
                        made: *made,
                        name: name.clone(),
                        args: args.clone(),
                        rows: rows.clone(),
                    });
                }
            }
            driven.read = published.len();
        }
        for blank in blanks {
            self.blanked(&blank)?;
        }
        delivered.append(&mut self.delivered);
        let (mut read, mut lineages) = (BTreeMap::new(), BTreeMap::new());
        for delivery in delivered {
            let (mut shown, mut unresolved) = (BTreeMap::new(), Vec::new());
            let mut laid = BTreeMap::new();
            for row in &delivery.rows {
                match self.hosting(row, &mut lineages, quiet)? {
                    Some(hosted) => {
                        let mut one = BTreeMap::new();
                        rowed(&hosted, &mut one);
                        laid.extend(one.keys().map(|said| (said.clone(), row.clone())));
                        shown.append(&mut one);
                    }
                    None => unresolved.push(row.clone()),
                }
            }
            if !unresolved.is_empty() {
                self.delivered.push(Delivered {
                    rows: unresolved,
                    ..delivery.clone()
                });
            }
            if shown.is_empty() {
                continue;
            }
            let Delivered {
                at,
                ref token,
                ref name,
                ref args,
                ..
            } = delivery;
            let account = self.holder(token.as_deref());
            let readable = self.readable(&mut read, account, name, args)?;
            shown.retain(|said, _| !readable.contains(said));
            for other in users.iter().filter(|user| Some(**user) != account) {
                let theirs = self.readable(&mut read, Some(other), name, args)?;
                let found = shown.iter().find(|(said, _)| {
                    theirs.contains(*said)
                        && (delivery.cleared
                            || !(laid.get(*said))
                                .is_some_and(|row| self.retracted(&delivery, account, row)))
                });
                if let Some((_, row)) = found {
                    return Ok(Some(format!(
                        "device {at}'s {name} answered, standing in {account:?}, a row the deployment answers {other}\n  row {row}"
                    )));
                }
            }
        }
        Ok(None)
    }

    /// The account whose token `token` is.
    fn holder(&self, token: Option<&str>) -> Option<&'static str> {
        let held = self.world.renewed(token?);
        self.world
            .peers
            .iter()
            .map(|peer| peer.user)
            .find(|user| super::token(user) == held)
    }

    /// A failure or `null` a view's watch showed for a row its device holds or made, recorded
    /// unless the world took the row from its reader (**opened**). A watch refused for its
    /// arguments is the world's request out of step with the demo, or the core refusing what its
    /// deployment admits, whatever row it names (**argued**).
    fn blanked(&mut self, blank: &Blank) -> Result<(), String> {
        // Only `pages:get` answers `null` for its row gone; `rev:newest` answers it where the page
        // has no revision.
        if blank.failure.is_none() && blank.name != "pages:get" {
            return Ok(());
        }
        let at = blank.at;
        let asked = Value::decode(&blank.args).map_err(|error| error.to_string())?;
        let id = asked.get("id");
        let (page, space) = match blank.name.as_str() {
            "pages:get" | "pages:blocks" | "rev:newest" => {
                let Some(page) = self.pages.iter().position(|made| Some(&made.id) == id) else {
                    return Ok(());
                };
                (Some(page), self.place(page))
            }
            "spaces:get" => (None, id.cloned().unwrap_or(Value::Null)),
            _ => return Ok(()),
        };
        let code = blank.failure.as_ref().map(|failure| {
            (failure.data.as_ref())
                .and_then(|data| data.get("code"))
                .and_then(Value::as_str)
                .or(failure.code.as_deref())
                .unwrap_or("uncoded")
                .to_owned()
        });
        let message = (blank.failure.as_ref()).map_or("", |failure| failure.message.as_str());
        if code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT") {
            self.failed.push((
                "argued",
                format!("device {at}'s {} refused a watch: {message}", blank.name),
            ));
            return Ok(());
        }
        let held = match page {
            Some(page) => self.pages[page].seen[at],
            None => {
                space.as_str().and_then(|space| self.spaces.get(space)) == Some(&at)
                    || (self.pages.iter()).any(|made| made.space == space && made.seen[at])
            }
        };
        let binned = page.is_some_and(|page| self.pages[page].bin != Bin::Out);
        let left = self.has_quit(at, &space)
            || (self.removed[at].as_ref()).is_some_and(|expelled| expelled.space == space)
            || self.pending.iter().any(|pending| match &pending.then {
                Then::Left => pending.at == at && self.inside[at].as_ref() == Some(&space),
                Then::Expelled {
                    at: removed,
                    space: from,
                } => *removed == at && *from == space,
                _ => false,
            });
        let taken = (id.and_then(Value::as_str))
            .is_some_and(|row| self.taken.contains(&(at, row.to_owned())));
        let account = self.holder(blank.token.as_deref());
        let moved = blank.cleared
            || self.departed(at)
            || account.is_some_and(|account| Some(account) != self.user(at));
        if !held || taken || binned || left || moved {
            return Ok(());
        }
        let inserted = [
            page.and_then(|page| self.pages[page].id.as_str()),
            space.as_str(),
        ];
        let refused = self.world.socket.rejected()?.iter().any(|record| {
            (record["inserts"].as_array().into_iter().flatten())
                .any(|row| row.as_str().is_some() && inserted.contains(&row.as_str()))
        });
        if refused {
            return Ok(());
        }
        let reach = if self.reached(at) {
            "reaching the deployment"
        } else {
            "out of the deployment's reach"
        };
        self.failed.push((
            "opened",
            format!(
                "a view's watch showed {} for a row its device holds or made\n  device {at} {reach}, {} of {} (page {page:?}): {message}",
                code.as_deref().unwrap_or("null"),
                blank.name,
                id.and_then(Value::as_str).unwrap_or_default(),
            ),
        ));
        Ok(())
    }

    /// Whether `delivery`'s device showed its watch `row` under this identity only until an answer
    /// took it back, which none after shows again: answers the outbox held, handed just ahead of
    /// the one that takes the row back (docs/spec/runtime/kernel.yaml, Released). The watch must
    /// have shown the row before the step, and is read to the step's end; a row `account` itself
    /// last wrote may be its first answer of it, held past the step, and is read to the latest.
    fn retracted(&self, delivery: &Delivered, account: Option<&str>, row: &Value) -> bool {
        let Some(published) =
            (self.world.peers.get(delivery.at)).and_then(|peer| peer.driven.published.as_deref())
        else {
            return false;
        };
        let own = account
            .is_some_and(|account| row.get("editedBy").and_then(Value::as_str) == Some(account));
        let upto = if own { published.len() } else { delivery.upto };
        let (Some(before), Some(step)) = (
            published.get(..delivery.since),
            published.get(delivery.since..upto),
        ) else {
            return false;
        };
        let watched = |publication: &&Publication| {
            publication.identity == delivery.identity
                && publication.recipients.iter().any(|(made, name, args)| {
                    *made == delivery.made && *name == delivery.name && *args == delivery.args
                })
        };
        // A row by what it says ([`rowed`]): its landed copy restamps `_creationTime`.
        let mut said = BTreeMap::new();
        rowed(row, &mut said);
        let holds = |publication: &Publication| {
            let Some(CoreAnswer::Returned { value }) = &publication.answer else {
                return false;
            };
            let mut shown = BTreeMap::new();
            if let Ok(value) = Value::decode(value) {
                rowed(&value, &mut shown);
            }
            said.keys().any(|row| shown.contains_key(row))
        };
        let mut rest = (step.iter().filter(watched)).skip_while(|publication| holds(publication));
        (own || before.iter().rev().find(watched).is_some_and(holds))
            && rest.next().is_some()
            && rest.all(|publication| !holds(publication))
    }

    /// `value` with each id a device minted spelled as the deployment's id of the row carrying it
    /// as its lineage (docs/spec/fields/lineage.yaml, Inline), each table's rows read once into
    /// `lineages`: one naming no row the deployment holds as written where `quiet`, else `None`.
    fn hosting(
        &mut self,
        value: &Value,
        lineages: &mut BTreeMap<String, BTreeMap<String, String>>,
        quiet: bool,
    ) -> Result<Option<Value>, String> {
        Ok(match value {
            Value::String(text) if id(text) => match text.split_once('|') {
                Some((table, _)) => {
                    if !lineages.contains_key(table) {
                        let rows = self.world.socket.rows(table)?;
                        let named = rows
                            .iter()
                            .filter_map(|row| {
                                Some((
                                    row["embedded"]["lineage"].as_str()?.to_owned(),
                                    row["_id"].as_str()?.to_owned(),
                                ))
                            })
                            .collect();
                        lineages.insert(table.to_owned(), named);
                    }
                    let hosted = lineages.get(table).and_then(|named| named.get(text));
                    match hosted {
                        Some(hosted) => Some(Value::String(hosted.clone())),
                        None => quiet.then(|| value.clone()),
                    }
                }
                None => Some(value.clone()),
            },
            Value::Array(items) => {
                let mut hosted = Vec::with_capacity(items.len());
                for item in items {
                    let Some(item) = self.hosting(item, lineages, quiet)? else {
                        return Ok(None);
                    };
                    hosted.push(item);
                }
                Some(Value::Array(hosted))
            }
            Value::Object(fields) => {
                let mut hosted = Object::new();
                for (key, field) in fields.iter() {
                    let Some(field) = self.hosting(field, lineages, quiet)? else {
                        return Ok(None);
                    };
                    hosted.insert(key, field);
                }
                Some(Value::Object(hosted))
            }
            other => Some(other.clone()),
        })
    }

    /// The rows the deployment answers `account` asking `name` of `args`, each by what it says
    /// ([`rowed`]), read once a step: none where it answers no value.
    fn readable(
        &mut self,
        read: &mut Readable,
        account: Option<&'static str>,
        name: &str,
        args: &[u8],
    ) -> Result<BTreeSet<Vec<u8>>, String> {
        let key = (account, name.to_owned(), args.to_owned());
        if let Some(ids) = read.get(&key) {
            return Ok(ids.clone());
        }
        let asked = Value::decode(args).map_err(|refusal| format!("{refusal:?}"))?;
        let mut answered = BTreeMap::new();
        let token = account.map(super::token);
        if let (Some(value), _) = self.read_as(token.as_deref(), name, &asked)? {
            rowed(&value, &mut answered);
        }
        let answered: BTreeSet<Vec<u8>> = answered.into_keys().collect();
        read.insert(key, answered.clone());
        Ok(answered)
    }

    /// Whether each view, at the end of every core turn the step took, agreed (**landed**): a
    /// transition's pages land in one turn and a held field of a landed row a turn later, so a
    /// release between them shows one transition at two versions (docs/spec/queries.yaml,
    /// Together). What it found where one did not.
    fn landed(&mut self) -> Option<String> {
        for at in 0..DEVICES {
            let turns = self
                .world
                .peers
                .get_mut(at)
                .and_then(|peer| peer.driven.turns.as_mut())
                .map_or_else(Vec::new, std::mem::take);
            for (upto, online) in turns {
                self.unkept(at, upto);
                for page in 0..self.pages.len() {
                    if let Some(found) = self
                        .agreed(at, page, upto)
                        .or_else(|| self.vanished(at, page, upto, online))
                    {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    /// Forgets, at device `at`'s releases past an emptying of its store, its first `upto`
    /// publications out, each block its views listed that the emptying keeps nowhere, until
    /// every page it views has published since and so shows no answer from before it: the outbox
    /// holds what the device made and its pages bring back what the deployment held, so one from a
    /// co-member's frame alone leaves with the store (docs/spec/storage/outbox.md, Kept).
    fn unkept(&mut self, at: usize, upto: usize) {
        let Some(peer) = self.world.peers.get_mut(at) else {
            return;
        };
        let published = peer.driven.published.as_deref().unwrap_or_default();
        let published = published.get(..upto).unwrap_or(published);
        let watches: Vec<u32> = (self.pages.iter())
            .filter_map(|made| made.views.get(at)?.as_ref())
            .flat_map(|view| {
                view.levels
                    .iter()
                    .flat_map(|(_, pages)| pages.iter().copied())
            })
            .collect();
        // The publications out as the oldest answer a view still shows went out.
        let shown = (watches.iter())
            .map(|watch| {
                (published.iter())
                    .rposition(|publication| publication.subscribers.contains(watch))
                    .unwrap_or(0)
            })
            .min()
            .unwrap_or(usize::MAX);
        let met = peer
            .emptied
            .iter()
            .take_while(|emptied| emptied.published < upto)
            .count();
        for super::Emptied { blocks, .. } in peer.emptied.iter().take(met) {
            for block in &mut self.blocks {
                if let Some(made) = block.made.as_mut().filter(|made| made.by == at) {
                    made.replayed = !blocks.contains(&block.key);
                }
            }
            for made in &mut self.pages {
                if let Some(Some(view)) = made.views.get_mut(at) {
                    view.listed.retain(|key| {
                        blocks.contains(key)
                            || self.blocks.iter().any(|block| {
                                block.key == *key
                                    && block.made.as_ref().is_some_and(|made| made.by == at)
                            })
                    });
                }
            }
        }
        let past = peer
            .emptied
            .iter()
            .take(met)
            .take_while(|emptied| emptied.published <= shown)
            .count();
        peer.emptied.drain(..past);
    }

    /// The first of the blocks `left` a release dropped that the deployment holds and no
    /// unanswered revert deletes ([`Self::reverting`]).
    fn missed(&mut self, left: &[String]) -> Result<Option<String>, String> {
        let held = (self.world.socket.rows("blocks"))
            .map_err(|error| format!("the deployment's blocks could not be read: {error}"))?;
        let saved = self.snapshots()?;
        for key in left {
            let stands = held
                .iter()
                .any(|row| row["key"].as_str() == Some(key.as_str()));
            let made = self.blocks.iter().position(|made| made.key == *key);
            if stands && !made.map_or(Ok(false), |made| self.reverting(made, &saved))? {
                return Ok(Some(key.clone()));
            }
        }
        Ok(None)
    }

    /// Whether a block device `at`'s view of `page` listed at its last release is listed at this
    /// one, its first `upto` publications out and every page it lists answered, unless the world
    /// took it away (its removal asked or answered, a revert deleting it unanswered
    /// ([`Self::reverting`]), or the deployment no longer holding it): a block a release showed
    /// leaves only once a release shows its removal or its move, never while one page of a
    /// transition has landed and another stands at the version before (principles.Deterministic;
    /// docs/spec/queries.yaml, Together), or, out of the deployment's reach, the block is
    /// one the device's emptied store replays (docs/spec/storage/outbox.md, Hidden). What it found
    /// where one vanished.
    fn vanished(&mut self, at: usize, page: usize, upto: usize, online: bool) -> Option<String> {
        let view = self.pages.get(page)?.views.get(at)?.as_ref()?;
        if view
            .levels
            .iter()
            .flat_map(|(_, pages)| pages)
            .any(|watch| self.answered_page(at, *watch, upto).is_none())
        {
            return None;
        }
        let listed: BTreeSet<String> = self
            .levels(at, page, upto)?
            .iter()
            .flat_map(|level| &level.rows)
            .filter_map(|row| match row {
                Value::Object(row) => match row.get("key") {
                    Some(Value::String(key)) => Some(key.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let view = self.pages.get_mut(page)?.views.get_mut(at)?.as_mut()?;
        let was = std::mem::replace(&mut view.listed, listed);
        let view = self.pages.get(page)?.views.get(at)?.as_ref()?;
        let left: Vec<String> = was
            .difference(&view.listed)
            .filter(|key| {
                self.blocks
                    .iter()
                    .position(|made| made.key == **key)
                    .is_some_and(|block| {
                        !self.away(block)
                            && (online
                                || !self.blocks[block]
                                    .made
                                    .as_ref()
                                    .is_some_and(|made| made.by == at && made.replayed))
                            && !self.pending.iter().any(|pending| {
                                matches!(pending.then, Then::Remove { block: removing } if removing == block)
                            })
                    })
            })
            .cloned()
            .collect();
        if left.is_empty() {
            return None;
        }
        let gone = match self.missed(&left) {
            Ok(gone) => gone?,
            Err(error) => return Some(error),
        };
        let reach = if self.reached(at) {
            "reaching the deployment"
        } else {
            "out of the deployment's reach"
        };
        Some(format!(
            "device {at} {reach} drops a block of page {page} between two releases that show neither its removal nor its move\n  {gone} of {was:?}"
        ))
    }
}

use value::Object;

/// A `pages:blocks` page of page `page`'s level under `parent`, from `cursor` to `end` (null,
/// where its read stops), reading at most `rows` rows where some: the request the demo's editor
/// watches it with.
fn blocked(
    page: &Value,
    parent: &Value,
    (cursor, end): (&Value, &Value),
    rows: Option<f64>,
) -> CallRequest {
    let mut opts = vec![
        ("numItems", Value::Float64(PAGED)),
        ("cursor", cursor.clone()),
    ];
    if *end != Value::Null {
        opts.push(("endCursor", end.clone()));
    }
    if let Some(rows) = rows {
        opts.push(("maximumRowsRead", Value::Float64(rows)));
    }
    request(
        CallKind::Query,
        "pages:blocks",
        &object(&[
            ("id", page.clone()),
            ("parent", parent.clone()),
            ("paginationOpts", object(&opts)),
        ]),
    )
}

/// A sample page and its blocks' keys and texts.
type Sample = (Page, Vec<(String, String, Value)>);

/// A table's rows, each its `_id` and its cells' texts (`blocks.table`).
type TableRows = Vec<(String, Vec<String>)>;

/// Alice's sample pages, the deployment's plain writes no device recorded: the first few,
/// each with its blocks, as her editor finds them.
/// `table`'s rows, as a view lists them.
fn rows(table: &Value) -> TableRows {
    let Value::Array(rows) = table else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let id = match row.get("_id") {
                Some(Value::String(id)) => id.clone(),
                _ => String::new(),
            };
            let Some(Value::Array(cells)) = row.get("cells") else {
                return None;
            };
            Some((
                id,
                cells
                    .iter()
                    .map(|cell| cell.as_str().unwrap_or_default().to_owned())
                    .collect(),
            ))
        })
        .collect()
}

/// Alice's sample pages the world opens, the next to open last: the first [`SAMPLES`] and the
/// first holding a table where neither of those does. That one opens first, so [`Act::Cell`], the
/// one write of a nested field, has a table in every history that opens a sample.
fn samples(socket: &mut Socket, space: &Value) -> Result<Vec<Sample>, String> {
    let rows = socket.rows("blocks")?;
    let mut samples = Vec::new();
    let mut tabled = None;
    for row in socket.rows("pages")? {
        if super::json(space) == Some(row["space"].clone())
            || row.get("trashedAt").is_some_and(|at| !at.is_null())
        {
            continue;
        }
        let table = rows.iter().any(|block| {
            block["page"] == row["_id"] && block["table"].as_array().is_some_and(|t| !t.is_empty())
        });
        if samples.len() >= SAMPLES && (tabled.is_some() || !table) {
            continue;
        }
        let (Some(id), Some(at), Some(title)) = (
            row["_id"].as_str(),
            row["space"].as_str(),
            row["title"].as_str(),
        ) else {
            continue;
        };
        let blocks = rows
            .iter()
            .filter(|block| block["page"] == row["_id"])
            .filter_map(|block| {
                Some((
                    block["key"].as_str()?.to_owned(),
                    block["text"].as_str()?.to_owned(),
                    Value::String(lineage(block)?.to_owned()),
                ))
            })
            .collect();
        if table {
            tabled.get_or_insert(samples.len());
        }
        samples.push((
            Page {
                id: Value::String(id.to_owned()),
                by: 0,
                space: Value::String(at.to_owned()),
                alone: Some(0),
                views: Default::default(),
                title: std::array::from_fn(|at| {
                    if at == 0 {
                        title.to_owned()
                    } else {
                        String::new()
                    }
                }),
                seen: [false; DEVICES],
                bin: Bin::Out,
                pasted: false,
                titled: Some(title.chars().count()),
                sample: true,
            },
            blocks,
        ));
    }
    if let Some(at) = tabled {
        let first = samples.remove(at);
        samples.insert(0, first);
    }
    samples.reverse();
    Ok(samples)
}

/// `value` canonically encoded with each id renamed by the order it first appears in, so two
/// values that differ only by a one-to-one map of ids encode the same: a device names the rows it
/// made by the ids it minted (`table|hex`), the deployment by hosted ones, until final-ids
/// (T-01a27736) makes them one.
fn renamed(value: &Value) -> Vec<u8> {
    fn walk(value: &Value, seen: &mut BTreeMap<String, usize>) -> Value {
        match value {
            Value::String(text) if id(text) => {
                let next = seen.len();
                Value::String(format!("#{}", *seen.entry(text.clone()).or_insert(next)))
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| walk(item, seen)).collect())
            }
            Value::Object(fields) => {
                let mut renamed = Object::new();
                for (key, field) in fields.iter() {
                    renamed.insert(key, walk(field, seen));
                }
                Value::Object(renamed)
            }
            other => other.clone(),
        }
    }
    walk(value, &mut BTreeMap::new()).encode()
}

/// A device's minted id (`table|hex`) or a hosted one as Convex spells it
/// (docs/spec/storage/ids.md, Spelled).
fn id(text: &str) -> bool {
    match text.split_once('|') {
        Some((table, hex)) => {
            !table.is_empty() && !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit())
        }
        None => value::Hosted::decode(text).is_some(),
    }
}

/// Whether `revision` is the `rejected` revision of block `row` under `key`, holding its whole
/// after-image (docs/spec/mutations/revisions.yaml, Archive, `AfterImage`).
fn archived(revision: &Value, row: &str, key: &str) -> bool {
    rejected(revision).is_some()
        && revision.get("table").and_then(Value::as_str) == Some("blocks")
        && revision.get("rowId").and_then(Value::as_str) == Some(row)
        && revision
            .get("value")
            .and_then(|value| value.get("key"))
            .and_then(Value::as_str)
            == Some(key)
}

/// What a refusal the deployment lists says: its message, else its reason.
fn said(refused: &serde_json::Value) -> &str {
    refused["message"]
        .as_str()
        .or_else(|| refused["reason"].as_str())
        .unwrap_or_default()
}

/// The id devices name a deployment row by: its lineage, the id its first device gave it
/// (docs/spec/storage/ids.md, First).
fn lineage(row: &serde_json::Value) -> Option<&str> {
    row["embedded"]["lineage"]
        .as_str()
        .or_else(|| row["_id"].as_str())
}

/// Whether `revision` is the `rejected` revision of block `row`, keyed `key`, a split's patch of it
/// left: the block's landed copy with what the split wrote over it, so its key is the landed
/// copy's where its device could hold one and absent where the deployment held none, never a value
/// another account's write rendered (docs/spec/mutations/revisions.yaml, Archive;
/// principles.Reach).
fn patched(revision: &Value, row: &str, (key, landed): (&str, Landed)) -> bool {
    let kept = revision.get("value").and_then(|value| value.get("key"));
    rejected(revision).is_some()
        && revision.get("table").and_then(Value::as_str) == Some("blocks")
        && revision.get("rowId").and_then(Value::as_str) == Some(row)
        && match (kept, landed) {
            (None, _) => true,
            (Some(kept), Landed::Maybe) => kept.as_str() == Some(key),
            (Some(_), Landed::Never) => false,
        }
}

/// A kept revision as the app's list reads it: the store keeps its row value encoded.
fn decoded(revision: &Value) -> Value {
    let mut read = revision.clone();
    if let (Value::Object(fields), Some(Value::Bytes(row))) = (&mut read, revision.get("value"))
        && let Ok(row) = Value::decode(row)
    {
        fields.insert("value", row);
    }
    read
}

fn created(revision: &Value) -> f64 {
    match revision.get("createdAt") {
        Some(Value::Float64(at)) => *at,
        _ => f64::NAN,
    }
}

/// A revision's refusal code, where it is the `rejected` revision of a write the deployment
/// refused (docs/spec/mutations/revisions.yaml, Archive, Origin).
pub(super) fn rejected(revision: &Value) -> Option<String> {
    (revision.get("origin").and_then(Value::as_str) == Some("rejected")).then(|| {
        revision
            .get("data")
            .and_then(|data| data.get("code"))
            .and_then(Value::as_str)
            .or_else(|| revision.get("code").and_then(Value::as_str))
            .unwrap_or("no code")
            .to_owned()
    })
}

/// The link an inbox input travels on.
fn carried(input: &CoreInput<'_>) -> Option<u32> {
    match *input {
        CoreInput::Received { link, .. }
        | CoreInput::Linked { link, .. }
        | CoreInput::Unlinked { link, .. } => Some(link),
        _ => None,
    }
}

/// The indices of the inputs in `inbox` that may arrive next: each link's first, a link being one
/// stream (docs/spec/sync/peers.yaml, Room). An input on no link keeps its place among every
/// other.
fn heads(inbox: &[CoreInput<'static>]) -> impl Iterator<Item = usize> {
    (0..inbox.len()).filter(move |&at| {
        let ours = inbox.get(at).and_then(carried);
        inbox
            .iter()
            .take(at)
            .all(|before| matches!((carried(before), ours), (Some(link), Some(on)) if link != on))
    })
}

/// The object in `value` whose `key` is `key`.
/// A block a level lists: its key, text and id.
type Listed = (Option<String>, Option<String>, Option<String>);

/// A page's body under `parent` (the top level for `None`) in reading order into `out`: each
/// block at its `depth` by its key and text, its children after it, as `level` lists them.
fn body(
    out: &mut Vec<(usize, Option<String>, Option<String>)>,
    (depth, parent): (usize, Option<&str>),
    level: &dyn Fn(Option<&str>) -> Vec<Listed>,
) {
    for (key, text, id) in level(parent) {
        out.push((depth, key, text));
        if let Some(id) = id {
            body(out, (depth + 1, Some(&id)), level);
        }
    }
}

fn keyed<'a>(value: &'a Value, key: &str) -> Option<&'a Object> {
    match value {
        Value::Object(fields) => {
            if matches!(fields.get("key"), Some(Value::String(found)) if found == key) {
                return Some(fields);
            }
            fields.values().find_map(|field| keyed(field, key))
        }
        Value::Array(items) => items.iter().find_map(|item| keyed(item, key)),
        _ => None,
    }
}

/// Where the histories run: the notes pack, the socket program and a directory each
/// history's stores go under.
#[derive(Clone)]
pub(super) struct Notes {
    pub(super) pack: String,
    pub(super) program: String,
    pub(super) dir: PathBuf,
}

impl Notes {
    /// A fresh world, its deployment drawing from `entropy`.
    pub(super) fn open(&self, entropy: u64) -> Result<Rooms, String> {
        Rooms::open(&self.pack, &self.program, &self.dir, entropy)
    }
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program), Some(dir)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!(
            "usage: bench-core scale oracle <notes pack> <socket.mjs> <dir> [<n> <first seed> | replay <steps> [<entropy>]]"
        );
        return ExitCode::FAILURE;
    };
    let notes = Notes {
        pack: pack.clone(),
        program: program.clone(),
        dir: PathBuf::from(dir),
    };
    tape::run(&notes, args.get(3..).unwrap_or_default())
}

/// The store at `path` and its outbox copied to their backup beside them, or, `restore`, put back
/// from it over theirs: every file the store's name begins.
pub(super) fn backup(path: &Path, restore: bool) -> Result<(), String> {
    let (Some(dir), Some(name)) = (
        path.parent(),
        path.file_name().and_then(|name| name.to_str()),
    ) else {
        return Err("a store path names no file".to_owned());
    };
    let saved = dir.join(format!("{name}.backup"));
    let (from, to) = if restore {
        (saved.as_path(), dir)
    } else {
        drop(std::fs::remove_dir_all(&saved));
        std::fs::create_dir_all(&saved).map_err(|error| error.to_string())?;
        (dir, saved.as_path())
    };
    if restore {
        for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|file| file.starts_with(name))
            {
                std::fs::remove_file(entry.path()).map_err(|error| error.to_string())?;
            }
        }
    }
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        if entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .file_name()
                .to_str()
                .is_some_and(|file| file.starts_with(name))
        {
            std::fs::copy(entry.path(), to.join(entry.file_name()))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

/// `request` made as `provider`, as a host makes a watch of its client's
/// (docs/spec/runtime/kernel.yaml, Subscribed).
fn stood(provider: u32, request: CallRequest) -> CallRequest {
    CallRequest {
        stand: Stand::Provider { provider },
        ..request
    }
}

/// The token reads `peer`'s core still waits on, taken from the world and answered with the token
/// its tab or its account holds now (docs/spec/runtime/kernel.yaml, Admitted).
fn reads(peer: &mut super::Peer) -> Vec<CoreInput<'static>> {
    let mut asked = Vec::new();
    if let Some(heard) = peer.driven.heard.as_mut() {
        heard.retain(|effect| match effect {
            CoreEffect::Auth { op, provider, .. } => {
                asked.push((*op, *provider));
                false
            }
            _ => true,
        });
    }
    asked
        .into_iter()
        .map(|(op, provider)| peer.answer(op, provider, None))
        .collect()
}

/// The rows an answer holds, each by what it says ([`rowed`]), with its text.
type Rowed = BTreeMap<Vec<u8>, String>;

/// The rows an answer a device's core published to a watch made as one of its providers showed,
/// with the token that provider's last admission before it came from (**disclosed**).
#[derive(Clone)]
struct Delivered {
    at: usize,
    /// Its provider's `clear` had settled, so no answer it held from before can remain.
    cleared: bool,
    /// The publications its device had out before the step that read it, and with it.
    since: usize,
    upto: usize,
    identity: usize,
    token: Option<String>,
    made: u32,
    name: String,
    args: Vec<u8>,
    rows: Vec<Value>,
}

/// A failure or `null` a device's core published to a watch made as one of its providers, with the
/// token that provider's last admission before it came from (**opened**).
struct Blank {
    at: usize,
    cleared: bool,
    token: Option<String>,
    name: String,
    args: Vec<u8>,
    failure: Option<binding::Failure>,
}

/// The outermost rows `value` holds at any depth: each object naming an `_id`.
fn held_rows(value: &Value, into: &mut Vec<Value>) {
    match value {
        Value::Object(fields) if matches!(fields.get("_id"), Some(Value::String(text)) if id(text)) =>
        {
            into.push(value.clone());
        }
        Value::Object(fields) => {
            for (_, field) in fields.iter() {
                held_rows(field, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                held_rows(item, into);
            }
        }
        _ => {}
    }
}

/// The rows the deployment answered each account asking a function of its arguments in one step.
type Readable = BTreeMap<(Option<&'static str>, String, Vec<u8>), BTreeSet<Vec<u8>>>;

/// Every row `value` holds at any depth, each by what it says: its fields with its
/// `_creationTime` left out, a device's own until its insert settles; each with its text.
fn rowed(value: &Value, into: &mut Rowed) {
    fn said(value: &Value) -> Value {
        match value {
            Value::Array(items) => Value::Array(items.iter().map(said).collect()),
            Value::Object(fields) => {
                let mut said_fields = Object::new();
                for (key, field) in fields.iter().filter(|(key, _)| *key != "_creationTime") {
                    said_fields.insert(key, said(field));
                }
                Value::Object(said_fields)
            }
            other => other.clone(),
        }
    }
    match value {
        Value::Object(fields) => {
            if matches!(fields.get("_id"), Some(Value::String(text)) if id(text)) {
                into.insert(said(value).encode(), storage::json::text(value));
            }
            for (_, field) in fields.iter() {
                rowed(field, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                rowed(item, into);
            }
        }
        _ => {}
    }
}

/// What a private space's keyrings hold where none is current and keyed: none at all, one staged
/// whose first `Key` never landed, or only reaped or keyless ones (docs/spec/sync/keys.yaml,
/// Headed).
fn unkeyed(found: &[&serde_json::Value]) -> Option<&'static str> {
    if found.iter().any(|ring| ring["status"]["kind"] == "keyed") {
        None
    } else if found.is_empty() {
        Some("no keyring of private space {}")
    } else if found.iter().any(|ring| ring["status"]["kind"] == "staged") {
        Some("the keyring of private space {} with no Key once the world is quiet")
    } else {
        Some("no current keyed keyring of private space {}")
    }
}

/// A JSON value as the key its rows are indexed by: a string's text, anything else's JSON.
fn text(value: &serde_json::Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// Whether a standing's pending removal joined the log: the first logged entry at or past its
/// `from` names, as the run it joined after, one of the standing's staged runs
/// (docs/spec/sync/keys.yaml, Staged; `Named.removed`).
fn removed(standing: &serde_json::Value, log: Option<&BTreeMap<i64, &serde_json::Value>>) -> bool {
    let pending = &standing["pending"];
    let (Some(from), Some(runs), Some(log)) =
        (pending["from"].as_f64(), pending["runs"].as_array(), log)
    else {
        return false;
    };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a log position is an integer"
    )]
    let from = from as i64;
    let Some((&at, next)) = log.range(from..).next() else {
        return false;
    };
    let after = &next["after"];
    at != from
        && !after.is_null()
        && runs
            .iter()
            .any(|run| run["key"] == after["staged"] && run["run"] == after["run"])
}
