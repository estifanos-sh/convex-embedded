//! `spaced <notes pack> <socket> [dir]`: what one keystroke costs the deployment in the notes
//! demo's own workload, where every page table names its space's audience (rooms, held text, sealed
//! rows): real kernel cores over the demo's pack, its deployment's own functions in process
//! (`socket.mjs notes`, `packages/embedded/bench/oracle/socket.ts`, `APPLICATIONS`), and links
//! played in process as `paired.rs` plays them. Alice signs in, creates a shared space
//! (`spaces:create`) with a page (`pages:create`) and invites to it by link
//! (`_embedded/keys:invite`); Bob unlocks the link, and Alice adds him (`members:create`), which
//! the link pins. The demo's own link row (`invites:create`, `spaces:join`) is not taken: the
//! oracle's store holds the application's tables and the component's under one name each, and the
//! component's `invites` row of the token reads as the link already taken. Each watches the page as
//! the demo's page view does and inserts a block of their own (`blocks:insert`). Both go offline,
//! each types `depth` keystrokes into their own block as the demo's editor sends them
//! (`blocks:type`, its whole input with the text it showed), and both return together, their pushes
//! interleaved on one deployment. Each first types one keystroke and returns, that push measured
//! apart as its block's first, then types the depth's offline as above. At depths 1, 19 and 1,000,
//! each in a fresh world.
//!
//! Per push and per settle (the `_settle` jobs a push schedules): the component calls by name, the
//! documents read and written by table, the conflicts Convex's OCC check would find, by pair and
//! `table.index[fields]` read, and the push answer's `trace` segments (docs/spec/sync/status.yaml,
//! Hosted), wall time in process, reported and never gated. Gated, each by the rule it holds:
//! each warm push of `n` records over `f` held fields reads and writes at most each table's
//! [`FLOOR`] (principles.Cost), and no other table; no write conflict of any kind
//! (fields/log.yaml, Root, Spelled; owner rulings 11-03 and 11-14); exactly one application call of
//! the component a push and a settle, a component function's own nested calls reported beside it
//! (mutations/replay.yaml, Admitted; owner ruling 11-09); and every keystroke landed.
//!
//! T1, in a fresh world: a tag Bob adds while both are away shows on Alice's page view and leaves it
//! as she alone returns, her answer unchanged. `spaced switched` runs it alone.
//!
//! F1, in a fresh world at text lengths 200 and 2,000: Alice types into her block online, one
//! keystroke landed before the next, while Bob, who typed into it once, follows it; the bytes the
//! deployment hands Bob a keystroke by the request's kind, gated on the held field's landings
//! (`chunks`, `status`, `markers`, `follow`) flat at 10x the text (principles.Cost).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::Value;

use super::{
    App, Cut, Dies, Driven, Peer, Severs, Socket, URL, World, object, page_rows, paginated,
    request, token,
};
use crate::scale::scratch;

const DEPTHS: [u64; 3] = [1, 19, 1_000];
/// The rounds of the two part, each both members typing at once.
const TWO: u32 = 12;
/// A part run alone: its faults, none when it holds.
type Part = fn(&str, &str, &Path) -> Result<Vec<String>, String>;
/// The behind part's verdict text.
const BEHIND_RED: &str = "a member types into the text they are shown while an earlier write waits for their device's keys, and another member's mark lands before the keystroke runs, their app closed and opened between or not: the deployment keeps that mark, and keeps the keystroke or their device its refusal (storage/outbox.md, Parked; fields/base.yaml, Landed, Restart; principles.yaml, NoLoss)";
/// The emptied part's verdict text.
const EMPTIED_RED: &str = "a member types into the text they are shown while an earlier write waits for their device's keys, another member's mark lands on their device, and their app empties its store, as it opens or in place before it closes and opens again: the deployment keeps that mark, and keeps the keystroke or their device its refusal (fields/base.yaml, Landed, Restart; storage/outbox.md, Crossed; principles.yaml, NoLoss)";
/// The pinned part's verdict text.
const PINNED_RED: &str = "a member writes a row's text and its nested list offline while another member's mark lands in the text, and returns, their link dropping again after any frame that brings the row or none: once everything settles their page shows both marks (fields/log.yaml, Unrendered; fields/merge.yaml, Holds; principles.yaml, Events)";
/// The respanned part's verdict text.
const RESPANNED_RED: &str = "a member types twice while another member's mark stands in the row and not in the chunks their device holds, their core opened again between: the second, typed into the fold as the first was, lands (fields/base.yaml, Trailed, Restart; principles.yaml, NoLoss)";
/// The begun part's verdict text.
const BEGUN_RED: &str = "a member who only read a text, empty or not, types their first mark into the text their page showed, from the landing it was handed with it, after their device took none, one or each of the frames that bring another member's first or later mark: the deployment and both devices hold every mark once, or, their app reopened between, the call is refused to them and the other's marks stand (fields/base.yaml, Device, Landed, Restart; principles.yaml, NoLoss)";
/// The lagging part's verdict text.
const LAGGING_RED: &str = "two tabs of one device show a text another member's mark moved between them, and each types into the one it shows, in either order, the first call pushed before the second or not: the first typed lands, the second is refused EMBEDDED_REJECTED to its tab, and the deployment and both devices hold every other mark once (fields/base.yaml, Trailed, Unwritten; principles.yaml, NoLoss)";
/// The away part's verdict text.
const AWAY_RED: &str = "a tab that read a text suspends, or its leader's process ends, while another member types 20 and 200 marks into it: the device keeps one text for it whichever the count, none once its client ends, and the tab, back and typing into the text it still shows, lands its mark beside every other, or, its core never told it showed the text, is refused, though its worker departs again first (runtime/kernel.yaml, Acked; fields/base.yaml, Unwritten; principles.yaml, NoLoss, Cost)";
/// The idle part's verdict text.
const IDLE_RED: &str = "a member only reads a text while another types 20 and 60 marks into it: their device keeps at most one text their page no longer shows, whichever the count (runtime/kernel.yaml, Acked; fields/base.yaml, Unwritten; principles.yaml, Cost)";
/// The raced part's verdict text.
const RACED_RED: &str = "a member types their own mark after their device took none, one or each of the frames that bring another member's mark, their app open or reopened, their link dropped or not: typed into the text their page shows, the call runs on their device, and typed into the one the row held before its chunks landed it is the deployment's, and the deployment holds every mark once (fields/base.yaml, Trailed; queries/watches.yaml, Late; principles.yaml, NoLoss)";
/// The holder part's verdict text.
const HOLDER_RED: &str = "a member whose device was handed a text field's document types their own mark into their own paragraph of the text they were shown, their call forwarded after another member's mark landed there: the deployment compiles the forwarded call from the view its capability names and keeps both marks (fields/disclosure.yaml, Capability; sync/push.yaml, Forward; principles.yaml, NoLoss)";
/// The projection part's verdict text.
const PROJECTION_RED: &str = "a member shown a text only through a query that returns its value, not its document, writes it whole: the deployment's text is the plain twin's, the later write alone (fields/merge.yaml, Turn; principles.yaml, Convex)";
/// The reopened part's verdict text.
const REOPENED_RED: &str = "a member whose page was handed a landing before another member's mark landed on their device types their own mark into the text that page shows after their core reopens: the keystroke is refused EMBEDDED_REJECTED to the caller, who hears it, the next, typed into the text the page then shows, lands, and the deployment keeps every mark (fields/base.yaml, Restart; principles.yaml, NoLoss)";
/// The reoffline part's verdict text.
const REOFFLINE_RED: &str = "the reopened part with the member's core reopened offline: the keystroke is refused EMBEDDED_REJECTED, the next lands offline, and once back the deployment keeps every mark (fields/base.yaml, Restart; principles.yaml, NoLoss)";
/// The alone part's verdict text.
const ALONE_RED: &str = "a member types their own mark from the landing their page was handed after their core reopens with no landing past it: the keystroke lands and keeps every mark (fields/base.yaml, Restart)";
/// The own part's verdict text.
const OWN_RED: &str = "a member's own mark lands from the landing their page was handed, their core reopens, and they type again from that landing: the keystroke lands and keeps every mark (fields/base.yaml, Restart)";
/// The parked part's verdict text.
const PARKED_RED: &str = "a page attached to a member's reopened core types their mark from a landing before another member's, its call parked until the core can run it, and its worker goes first: the call is refused EMBEDDED_REJECTED with no caller left and the device keeps exactly one rejected revision of it, which its live watch of the revisions shows (fields/base.yaml, Restart; mutations/revisions.yaml, Called; principles.yaml, NoLoss)";
/// The mixed part's verdict text.
const MIXED_RED: &str = "a member types their own mark offline while another member's lands, both land on their device together once back, their core reopens, and they type again from the landing their page held before: the keystroke is refused EMBEDDED_REJECTED, the next lands, and the deployment keeps every mark (fields/base.yaml, Restart; principles.yaml, NoLoss)";
/// The newer part's verdict text.
const NEWER_RED: &str = "a member types their own mark after their core reopens, from the landing their page was handed with another member's mark: the keystroke lands and keeps every mark (fields/base.yaml, Restart)";
/// The older part's verdict text.
const OLDER_RED: &str = "a member's app reopens, and another member's mark lands on their device after it: their next mark, typed into the text their page then shows, lands and keeps every mark; typed from the landing their page held before that mark, their app open since or reopened once more, it is refused EMBEDDED_REJECTED to them and their next lands (fields/base.yaml, Device, Restart; principles.yaml, NoLoss)";
/// The stayed part's verdict text.
const STAYED_RED: &str = "a member whose page was handed a landing before another member's mark landed on their device types their own mark into the text that page shows, their core open throughout: the deployment keeps both marks (fields/base.yaml, Landed; principles.yaml, NoLoss)";
/// The cleared part's verdict text.
const CLEARED_RED: &str = "a member who only read a text clears their data, and another member's mark lands after it: a keystroke they typed before the clear, made after it or waiting since, is refused to the page that typed it, which types it again and it lands, or, that page gone, kept with its text across a reopen, and one typed a landing behind since lands, the deployment keeping every other mark once (sync/auth/partitions.yaml, Clear; runtime/kernel.yaml, Acked; fields/base.yaml, Restart; principles.yaml, NoLoss)";
/// The passed part's verdict text.
const PASSED_RED: &str = "a member who only reads a text types a keystroke into one their page moved past, or read before they cleared their data, and it waits, their app reopened or not: it is refused to the page that typed it, or, the app reopened, kept with its text, and the deployment keeps the other member's every mark (runtime/kernel.yaml, Acked; fields/base.yaml, Restart; sync/auth/partitions.yaml, Clear; principles.yaml, NoLoss)";
/// The removed part's verdict text.
const REMOVED_RED: &str = "a member makes a sealed memo in their own vault that waits for their device's keys, and clears their data, which removes the vault's rows: the memo, run over a store that no longer holds them, is refused EMBEDDED_UNHELD, never answered that they are no member (storage/outbox.md, Crossed; mutations/online.yaml, Crossed; principles.yaml, NoLoss)";
/// The seeded part's verdict text.
const SEEDED_RED: &str = "a member reads a text, goes offline, and types their own mark into the text they were shown while another member's mark lands: once back, the deployment and both devices keep both marks (fields/log.yaml, Unlanded; principles.yaml, NoLoss)";
/// The outside part's verdict text.
const OUTSIDE_RED: &str = "a member reads a text, goes offline, and types their own mark into the text they were shown while a plain write outside any device puts another mark into it: once back, the deployment and the member's device keep both marks (fields/log.yaml, Unlanded; principles.yaml, NoLoss)";
/// The unshown part's verdict text.
const UNSHOWN_RED: &str = "a member reads a text, goes offline and types their own mark into it while another member's mark lands, and once back no open query returns the row with its text: a page they closed merges both marks, though one still open returns the row without it, a row that left the query, or whose query now throws, is refused and kept as one rejected revision over the other's text, and a note they make next lands, their core open throughout or ended and opened again after any frame of their return, as a device an earlier version left waiting is, or their app opening another query before the last is answered, or closing one and opening it again while it waits, or having paged another list while away whose first page stands or is refused, or beside a page whose last answer was read again; where the capability they held was dropped, or the deployment refuses it, the same holds, the other's text never replaced; and where a query that returns the row opens beside the wait, the write merges if that query opened before the wait began, or is answered while the wait is owed another answer or in one transition with the last, and is otherwise refused before that query answers, whichever way the capability was lost (fields/log.yaml, Unshown; principles.yaml, NoLoss, Events)";
/// The unanchored part's verdict text.
const UNANCHORED_RED: &str = "a member pages a list offline past its first page, whose first page is then closed, left with one row, or answers no row whole, and types into a text no open query returns once they are back: the write is merged or refused as it is beside no list, a note they make next lands, and where the first page was closed the second is refused (sync/remote.yaml, Later, Orphaned; fields/log.yaml, Unshown; principles.yaml, NoLoss, Events)";
/// The continued part's verdict text.
const CONTINUED_RED: &str = "a member opens a list's second page offline from the end their first page shows, that page landed before they went and ending on rows its answer withholds, or opened offline itself and landed since at the row its end names, or landed under that row as its asked end, or landed so and answered again since, their core open throughout or relaunched: once back the second page shows its rows and the next write to one, never refused, save where the first page's answer carried no whole row and its end is still the device's own: there the second page is refused InvalidCursor, and the list started again from its first page shows both, nothing refused again (sync/remote.yaml, Later, Restarted; sync/pages.yaml, Stand; queries/pagination.yaml, Cursors)";
/// The relaunched part's verdict text.
const RELAUNCHED_RED: &str = "a member makes a note offline and types into it, relaunches online without opening it, types into it again offline and relaunches online the same way, no other member writing it: the deployment holds both marks and their device keeps no rejected revision (fields/log.yaml, Unshown; principles.yaml, NoLoss)";
/// The corrected part's verdict text.
const CORRECTED_RED: &str = "a member types into a text offline while the note is set loud outside, and back online the deployment's run of their call writes other letters of the same length, the page answer of its commit handed before the push's answer: their device shows the deployment's text (fields/log.yaml, Follow)";

/// The unwritten part's verdict text.
const UNWRITTEN_RED: &str = "a member types into a text offline while the note is locked outside, and back online the deployment's run of their call leaves the text unwritten, the page answer of its commit handed before the push's answer: their device shows the deployment's text, without the keystroke (fields/log.yaml, Follow)";
/// The unwatched part's verdict text.
const UNWATCHED_RED: &str = "a member types into a text they watch offline and drops the watch before they are back, so no page answer of their keystroke's fold is handed them: their device reads the fold once, no watch opened again (sync/link.yaml, Folded)";
/// The departed part's verdict text.
const DEPARTED_RED: &str = "a member reads a text, goes offline and types their own mark into it, edited in place or written whole, while another member moves its row out of the query and leaves the text alone, the text typed into before or still its seed, the query closed first or open: once back, no page returning the row, the deployment holds the row moved with their mark in it, a note they make next lands, and their device keeps no rejected revision, their core open throughout, or ended and opened again offline or after any frame of their return (fields/disclosure.yaml, Capability; fields/log.yaml, Unshown; principles.yaml, NoLoss)";
/// The excluded part's verdict text.
const EXCLUDED_RED: &str = "a member types into a text offline, the application's query stops returning the note to them meanwhile, and they come back, their text landed without a read at the version their last keystroke issued, or still at the version they were handed: either way the deployment keeps the keystroke, their watch answers null once they are back, their device reads the keystroke's fold once and keeps no revision rejected, and it ends the same (fields/log.yaml, Issued; fields/feeds.yaml, Renewed)";
/// The issued part's verdict text.
const ISSUED_RED: &str = "a member alone in a text, whose device made another row before, types six keystrokes, each settled before the next: the deployment draws no version of the text at random, and their device reads none of its own folds back (fields/log.yaml, Issued)";
/// The together part's verdict text.
const TOGETHER_RED: &str = "a member alone in a text types three keystrokes offline and comes back, one push carrying all three, in a text of one chunk and at both ends of one of chunks apart: the deployment folds them in one fold, draws no version of the text at random, keeps all three, and their device reads none of its own folds back (fields/log.yaml, Issued)";
/// The frozen part's verdict text.
const FROZEN_RED: &str = "a member online types three keystrokes into a text, each the text their watch shows with one mark more, the second and third before the deployment answers anything the first asked: their watch shows each keystroke once it was typed, before the next is typed, and the deployment keeps all three (queries/watches.yaml, OwnWrites; fields/base.yaml, Device; principles.yaml, NoLoss)";
/// The obliged part's verdict text.
const OBLIGED_RED: &str = "a member types into 10, 100 and 1,000 texts offline whose rows leave every query meanwhile, beside as many settled queries and as many closed: once back each text is refused in turn, a note they make last lands, and what their device counts of the answers it is owed grows at most twofold a text from each size to the next (sync/driver.yaml, Follow; principles.yaml, Cost)";
/// The unnamed part's verdict text.
const UNNAMED_RED: &str = "a device whose notes, each disclosed by its own watch, were retitled and settled so none wants a name, keeps no follow of any once every watch is dropped, at 10, 100 and 1,000 notes, and the seeks that find whether a row keeps an active discloser grow at most twofold a note (sync/driver.yaml, Follow; principles.yaml, Cost)";
/// The backlog part's verdict text.
const BACKLOG_RED: &str = "a member types a backlog of 1, 5, 20, 100 and 1,000 keystrokes offline into one text while another member's keystroke lands in it first, then returns, the other member done or landing one keystroke between each of its pushes and that push's answer until the backlog drains, or the socket closing before the first answer is heard, or the member having typed first into a second text where another's keystroke landed too: one stale answer prepares every keystroke into its text, a push stops at one and files the keystrokes before it, each push after it files keystrokes until its transaction holds no more and commits what it filed, none failing whole, so 20 file in one push, the deployment keeps every mark, and the round trips, crossings, documents, index ranges and bytes read and wire bytes until the last record files grow at most twofold a record from each backlog of 20 or more to the next (sync/push.yaml, Batch, Resent; fields/log.yaml, Prepared; principles.yaml, Cost)";
/// The blamed part's verdict text.
const BLAMED_RED: &str = "a member types three keystrokes offline into one text while another member's keystroke lands in it, and once back their socket closes 1011 naming a limit, as a query's error closes one, before the deployment runs a record they send prepared: each keystroke still lands, none refused for a close it did not cause (sync/push.yaml, Resent; principles.yaml, NoLoss)";
/// The split part's verdict text.
const SPLIT_RED: &str = "a member offline makes a sheet whose list starts empty, or a row whose list names a row made with it, then 1,000 rows each added to that list, or 20 of 900,000 characters, and returns: a push that files the listing row and stops before a later write of it, for the transaction's room or for the bytes a call holds, leaves the rest to the next, no push fails whole, none of the member's writes is kept refused, and the deployment and the device list each row once in the order it was made (fields/merge.yaml, Assigned; sync/push.yaml, Batch; principles.yaml, NoLoss)";
/// The undeleted part's verdict text.
const UNDELETED_RED: &str = "a member types into their own block offline, a co-member offline beside them removes it, and the deployment refuses the removal once the co-member returns: the member's device, still offline, shows the block again with the text they typed (sync/peers.yaml, Released; principles.yaml, NoLoss)";
/// The unnamed part's first watch, one a note.
const UNNAMED: u32 = 1_000;
/// The two part's watch of the block row.
const TYPED: u32 = 41;
/// The two part's verdict text.
const TWO_RED: &str = "two members each typing their own mark into their own paragraph of one block, both at once, for 12 rounds: at quiet after each round both devices show one text holding every mark typed so far, and a fresh device loads that text from the deployment (fields/log.yaml, Follow; principles.yaml, NoLoss)";
/// The rounds of every device's turn the return may take before the world is called stalled.
const ROUNDS: usize = 100_000;
/// The application's settle module, whose jobs a push schedules.
const SETTLE: &str = "_embedded/transport/_settle:";
pub(super) const SPACE: u32 = 11;
pub(super) const PAGE: u32 = 12;
pub(super) const BLOCKS: u32 = 13;
const MEMBERS: u32 = 15;
const LISTED: u32 = 16;
const SPACES: u32 = 18;
const COMMENTS: u32 = 19;
/// The watches of W1's lists past its first.
const CROWDED: u32 = 2_000;
/// The lists of the row W1's crowded worlds hold.
const CROWDS: [u32; 2] = [8, 32];
/// The lists of the memo W2's grown worlds hold, and the bytes of the pad it lands with: both axes
/// from one base.
const GROWN: [(u32, usize); 3] = [(8, 1_000), (32, 1_000), (8, 10_000)];
/// The lists of one comment T1 holds while their answers are awaited.
const LISTS: u32 = 8;
const PINNED: u32 = 20;
/// The drafts C1 keeps of one comment before relaunching, one a keystroke.
const DRAFTS: usize = 19;
/// The held fields each push folds: the block's `content`, `text` and `seen`.
const HELD: u64 = 3;
/// The most documents a warm push of `n` records over `f` held fields reads and writes of each
/// table, each `a n + b f + c` as `[a, b, c]`, by the rule that names them; none of any other.
/// Each push's records write one block, whose units (its plain cells and each held field) a push
/// renders once however many of its records write them (sync/peers.yaml, Housed), and each record's
/// sealed arguments check their space once (fields/sealed.yaml, Audience). Each record reads its
/// block once and each write reads the row it rewrites, as Convex's patch does, and the push reads
/// each row its records name once before any record runs, its `S`: the one block row here, `r` = 1
/// (fields/log.yaml, Hold; mutations/nested.yaml, Snapshot). A push reads its writer's admission and
/// each held field's head and body once in its own transaction, and the patch of each reads it
/// again, as the block's does (fields/log.yaml, Snapshot). Each held field's fold keeps its
/// records and how far it folded its writer in the head it writes (fields/merge.yaml, Floor;
/// sync/peers.yaml, Placed), and writes a name only for another device it takes the head from
/// (sync/peers.yaml, Indexed).
const FLOOR: [(&str, [u64; 3], [u64; 3], &str); 12] = [
    (
        "blocks",
        [2, 0, 1],
        [1, 0, 0],
        "principles.yaml, Convex; fields/log.yaml, Hold; mutations/nested.yaml, Snapshot",
    ),
    ("members", [1, 0, 0], [0, 0, 0], "principles.yaml, Convex"),
    ("meta", [1, 0, 0], [0, 0, 0], "principles.yaml, Convex"),
    (
        "spaces",
        [1, 0, 0],
        [0, 0, 0],
        "fields/sealed.yaml, Audience",
    ),
    (
        "chunkHeads",
        [0, 2, 0],
        [0, 1, 0],
        "fields/log.yaml, Snapshot, Control",
    ),
    (
        "chunkBodies",
        [0, 0, 2],
        [0, 0, 1],
        "fields/log.yaml, Snapshot, Parted",
    ),
    (
        "admissions",
        [0, 0, 2],
        [0, 0, 1],
        "mutations/admission.yaml, Counter, Clock; fields/log.yaml, Snapshot",
    ),
    (
        "receipts",
        [0, 0, 2],
        [0, 0, 2],
        "mutations/admission.yaml, Resend, Retired",
    ),
    ("contracts", [0, 0, 1], [0, 0, 0], "sync/reset.md, Pushed"),
    ("passes", [0, 0, 0], [0, 0, 1], "fields/log.yaml, Collected"),
    (
        "keyrings",
        [0, 0, 3],
        [0, 0, 0],
        "sync/peers.yaml, Room; sync/keys.yaml, Held; fields/sealed.yaml, Rooted",
    ),
    (
        "entries",
        [0, 0, 3],
        [0, 0, 0],
        "sync/peers.yaml, Room; sync/keys.yaml, Held",
    ),
];

/// The most splits each member makes offline after a depth's keystrokes: a line split patches its
/// block, inserts a sibling and rewrites the page's order row, so its push writes several rows.
const SPLITS: u64 = 19;
/// The page's room tables a split writes.
const ROOMED: [&str; 2] = ["blocks", "orders"];

/// F1: the text lengths a member types into while another follows, one tenfold the other.
const LENGTHS: [usize; 2] = [200, 2_000];
/// The keystrokes typed at each length, one a turn, each landed before the next.
const FOLLOWED: usize = 10;
/// The seat the follower's session holds on the deployment (`Peer::new`).
pub(super) const BOB: u32 = 2;
/// The reads a held field's landings travel by; a page's `rows` carry the row as Convex renders it.
const LANDINGS: [&str; 4] = ["chunks", "status", "markers", "follow"];
const FOLLOWS: &str = "F1: the bytes a follower is handed a remote keystroke into a held text, at 10x the text within 1.6x of 1x (principles.Cost)";

const UNFLOORED: &str = "a warm push reads and writes no table without a floor at depths 1, 19 and 1000 (principles.Cost)";
const SPLIT: &str = "a split push of n records writing r room rows writes its room tables at most 3n + r times and reads them at most twice that: each record's own three writes and each row's units rendered once into its reserved field, however many records write it, after 1, 19 and 19 splits a member (runtime/schema.yaml, Versioned; sync/peers.yaml, Ranked)";
const CONFLICTS: &str = "two members' pushes and their settles meet no write conflict at depths 1, 19 and 1000 (fields/log.yaml, Root, Spelled; owner rulings 11-03, 11-14)";
const CALLS: &str = "a push and a settle each make exactly one component call (mutations/replay.yaml, Admitted; owner ruling 11-09)";
const CUT: &str = "F3: a member whose socket the deployment refuses while its network stays up shows a co-member's new page in its watched page list, from its store (sync/status.yaml, States; queries/watches.yaml, Connected)";
const SEALED: &str = "a private space's name, a page's title and a block's text each reach the deployment sealed from the one mutation that writes it, and its creator's other device reads the title (fields/sealed.yaml, Call, Blind, Opened)";
const STOOD: &str = "a device whose socket opens in the turn a peer frame reruns its watch over a sealed title runs that watch, and every job and watch of the turn its socket ended, under the stance reach left (sync/sealer.yaml, Needed; runtime/kernel.yaml, Turn)";
const LANDED: &str = "every keystroke of both members lands at depths 1, 19 and 1000";
const ARGUED: &str = "S1: an insert carrying a sealed argument (comments:create, its body sealed to the space its space argument names) makes exactly one component call a push: the push names that audience's root by lineage, so the run asks none (fields/sealed.yaml, Rooted; mutations/replay.yaml, Admitted)";
const COMMENTED: &str = "C1: a member's reaction to a comment, a write through the comments package, makes exactly one component call a push and a settle, as the same write inline does, and the deployment counts every member's; a draft kept offline through the package's device half survives a relaunch, pushes nothing, and its send pushes once with one component call and leaves none (storage/component/tables.md, Crossed; runtime/local.yaml, Device)";
const NESTED: &str = "R1: a member's writes to a block a removal the deployment ran dropped with its parent, after that removal ran on the device and left the block, are refused and each kept as a rejected revision of the block in its page, the last carrying the text it wrote, no earlier settlement taking the block's held field from a later write (mutations/revisions.yaml, Archive, Scope; fields/log.yaml, Collected; principles.NoLoss)";
const ARCHIVED: &str = "R2: one refused write over n room rows, a removal of n blocks whose page a co-member locked while its member was away, decodes its written images within 20x of n at 10x the rows, never once a row (mutations/revisions.yaml, Archive; principles.Cost)";
/// The blocks R2's removal names, at `n` and `10n`.
const REMOVED: (usize, usize) = (10, 100);
/// What Alice writes in one world of the waited part, and what then ends her wait.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waits {
    /// A run that reads no cell of Bob's, which waits on nothing.
    Unread,
    /// A run that reads his move, until her answers land.
    Answered,
    /// The same, until the deployment refuses his move, her answers still held.
    Refused,
    /// The same, the page he moved in the deployment's trash before she returned, so each of her
    /// lists answers without it.
    Dropped,
}

/// The waited part's verdict text.
const WAITED: &str = "W1: a member away moves a page after a co-member's page, the order its run reads the co-member's move made away and shown by its frame, and returns alone: it does not push that move before its reconnect's answers land (sync/peers.yaml, Waited, Released)";
/// The dismissed part's verdict text.
const DISMISSED: &str = "a member another member removes from a shared space he joined by its link, his device online or back online after, reads of his removal: his device holds the room's log through his removal and no entry after it, and keeps no record of her frames there, only those of its own (sync/keys.yaml, Appended, Invited; sync/peers.yaml, Room)";
/// The observed part's verdict text.
const OBSERVED: &str = "a device whose app shows who is here and its keys keeps hearing both once its store ends and its core reopens it, a failed sync's end or a corrupt one: each report comes again, and names the room she makes next (runtime/kernel.yaml, Reported, Reopened; sync/peers.yaml, Observed; sync/keys.yaml, Observed)";
/// The refused part's verdict text.
const REFUSED: &str = "R1: a member away types a keystroke and writes a sealed value, both return, their store is emptied by a reset, and the deployment refuses both replays: the device keeps each call once, on its row's revision in its maker's partition, the keystroke with its text and the sealed one with its envelope, and one card at its row's place shows it (storage/outbox.md, Rejected; mutations/revisions.yaml, Called, Refused; fields/sealed.yaml, Quoted; principles.yaml, NoLoss)";
/// The projected watch part's verdict text.
const TITLED: &str = "V1: a watch whose query returns a field's value and never its row shows each write another caller lands on that row, collaborative or plain, whoever made the row, landed while its device is online or away (queries/watches.yaml, Holds, Unreturned; sync/pages.yaml, Unreturned; principles.yaml, Deterministic)";
/// The unseen part's verdict text.
const UNSEEN: &str = "W2: a member away whose run finds a row a co-member deleted gone, or writes one the co-member wrote with no read of it, and who returns alone does not push that write before its reconnect's answers land (sync/peers.yaml, Waited)";
/// The noticed part's verdict text.
const NOTICED: &str = "N1: two members typing at one place of one block at once have every keystroke applied, one of them rewritten where the handler's run at head wrote another text than its device showed: neither device's list of refused writes names it (mutations/revisions.yaml, Refused, Archive; fields/log.yaml, Prepared)";
const BARRED: &str = "B1: a member removed from a space, whose edit of its page the deployment refused before, reads that page's refusals as they read its block's revisions, refused the same, online and offline; their one card stays, holding its code and no value of the row (principles.yaml, Authorization, NoLoss; mutations/revisions.yaml, Refused)";
const PLACED: &str = "P1: a member's write to a co-member's block waits for the block's held field, never pushed keyed on a seed while no answer reached it, and lands merged once one does (storage/ids.md, Settled; fields/log.yaml, Unlanded)";

const SWITCHED: &str = "T1: a page row whose only foreign write is a co-member's collaborative field made offline shows the deployment's copy once this end's unchanged answer lands, the co-member still away, and that write again once it lands (sync/peers.yaml, Released; sync/pages.yaml, Rewritten)";

/// What T1 holds with this end back before the co-member writes.
const RETURNED: &str = "T1: a page row whose only foreign write is a co-member's collaborative field made offline after this end's unchanged answer landed shows the deployment's copy, the co-member still away, and that write once it lands (sync/peers.yaml, Released)";

/// What T1 holds of a page the reconnect answers as it stood.
const REACTED: &str = "T1: a comment list whose first answer after this end's reconnect is the one it held shows the deployment's count, the reactions the co-member made away before that answer, and one it makes after, unshown until they land (sync/peers.yaml, Released; sync/link.yaml, Results)";

/// What T1 holds of a row nothing stood on when its answer landed.
const UNSTOOD: &str = "T1: a comment no co-member's write stood on when this end's answer landed shows the deployment's count, a reaction the co-member then makes away unshown until it lands (sync/peers.yaml, Released)";

/// What T1 holds in each order a frame, an answer, a lost page and a lost connection come in.
const ORDERED: &str = "T1: a comment shows a co-member's undecided reaction while this end is offline and the deployment's count while a page of this connection answers it, through each reconnect and a page let go and opened again, and leaves the list its answer returns without it (sync/peers.yaml, Released)";

/// What placing a frame reads to decide its row's switch.
const PAGED: &str = "T1: the first reaction placed on a comment reads the pages holding it alone, and the next reads none, whether those pages have answered on this connection or have yet to (sync/peers.yaml, Released; principles.Cost)";
/// The gate of T1 where an app opens again on a comment's reaction it kept.
const REOPENED: &str = "T1: an app opened again online, a co-member's reaction kept, shows the deployment's count once its list answers (sync/peers.yaml, Released)";

/// What T1 holds of a switch that changes no value.
const CANCELLED: &str = "T1: that reconnect runs no watch more where two reactions the co-member made offline, one up and one down, stand on the comment than where none does (sync/peers.yaml, Released; principles.Cost)";

/// When Alice returns in T1.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Return {
    /// After Bob's write, his frame placed while she was away.
    After,
    /// Before Bob's write, his frame reaching her online.
    Before,
}

/// One depth's pushes and settles, summed.
#[derive(Default)]
struct Spaced {
    depth: u64,
    pushes: u64,
    settles: u64,
    sent: u64,
    read: u64,
    written: u64,
    /// The documents the settles read and wrote.
    settled: (u64, u64),
    tables: BTreeMap<String, (u64, u64)>,
    /// The most documents one push read and wrote of each table.
    most_tables: BTreeMap<String, (u64, u64)>,
    beyond: BTreeMap<String, Beyond>,
    /// The split round's pushes: their count, those past the per-row floor, the
    /// furthest past as its room rows written, room tables read and written, and floor read and
    /// written, and those its OCC check met.
    split: Split,
    /// The first keystroke's pushes: their count, and their tables' most a push.
    cold: (u64, BTreeMap<String, (u64, u64)>),
    settle_tables: BTreeMap<String, (u64, u64)>,
    /// Component calls by name, a push's and a settle's, its own nested calls included.
    components: BTreeMap<String, u64>,
    settle_components: BTreeMap<String, u64>,
    /// The application's calls of the component by name, a push's and a settle's, and the most
    /// and fewest one made: the crossings the owner's one call an operation counts (11-09).
    crossed: BTreeMap<String, u64>,
    settle_crossed: BTreeMap<String, u64>,
    most: (u64, u64),
    fewest: (u64, u64),
    /// The documents each function called read, those it called included, a push's and a
    /// settle's.
    reads: BTreeMap<String, u64>,
    settle_reads: BTreeMap<String, u64>,
    /// Every scheduled job run, by name.
    jobs: BTreeMap<String, u64>,
    /// Each conflict, `pair table.index[fields]`, and the pushes it met.
    conflicts: BTreeMap<String, u64>,
    conflicted: u64,
    segments: BTreeMap<String, f64>,
    failures: Vec<String>,
}

/// The split round's pushes against the per-row floor of their room tables.
#[derive(Default)]
struct Split {
    splits: u64,
    pushes: u64,
    past: u64,
    furthest: Option<[u64; 5]>,
    /// The push that read the most room-table documents, as `furthest`.
    largest: [u64; 5],
    conflicted: u64,
    /// Each conflict a split push met, `pair table.index[fields]`, and the pushes it met.
    conflicts: BTreeMap<String, u64>,
}

impl Split {
    /// The split round's `pushes` of `splits` splits a member, each against its floor.
    fn measure(&mut self, splits: u64, pushes: &[serde_json::Value]) {
        self.splits = splits;
        for push in pushes {
            self.pushes += 1;
            let mut met = false;
            for (pair, kind) in [("push-push", "push"), ("push-settle", "settle")] {
                for read in push[kind].as_array().into_iter().flatten() {
                    met = true;
                    *self
                        .conflicts
                        .entry(format!("{pair} {}", read.as_str().unwrap_or("?")))
                        .or_default() += 1;
                }
            }
            self.conflicted += u64::from(met);
            let measured = rendered(&push["tabled"], count(&push["sent"]));
            if measured[1] > self.largest[1] {
                self.largest = measured;
            }
            let [_, read, written, floor_read, floor_written] = measured;
            if read > floor_read || written > floor_written {
                self.past += 1;
                let gap = |[_, r, w, fr, fw]: [u64; 5]| r.saturating_sub(fr) + w.saturating_sub(fw);
                if self.furthest.is_none_or(|held| gap(measured) > gap(held)) {
                    self.furthest = Some(measured);
                }
            }
        }
    }
}

/// The writes a split record makes of the room tables itself: its block patched, its sibling
/// inserted and the page's order row rewritten.
const SPLIT_WRITES: u64 = 3;

/// A split push's room rows written, its room tables' documents read and written, and their floor
/// for its `records`: each record's own writes, and each room row it wrote rendered once more, its
/// plain unit and each held field into its reserved field however many records write it; each
/// write read at most twice, by its record and by the patch that rewrites it, as Convex's patch
/// reads (runtime/schema.yaml, Versioned; sync/peers.yaml, Housed).
fn rendered(tabled: &serde_json::Value, records: u64) -> [u64; 5] {
    let (mut rows, mut read, mut written) = (0, 0, 0);
    for table in ROOMED {
        rows += count(&tabled["rows"][table]);
        read += count(&tabled["read"][table]);
        written += count(&tabled["written"][table]);
    }
    let floor = SPLIT_WRITES * records + rows;
    [rows, read, written, 2 * floor, floor]
}

/// A table some warm push passed its [`FLOOR`] in: the pushes that did, the most documents one
/// passed it by, and that push's records, reads and writes.
#[derive(Default)]
struct Beyond {
    pushes: u64,
    past: u64,
    furthest: [u64; 3],
}

fn count(value: &serde_json::Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn tables(into: &mut BTreeMap<String, (u64, u64)>, tabled: &serde_json::Value) {
    for (kind, read) in [("read", true), ("written", false)] {
        for (table, n) in tabled[kind].as_object().into_iter().flatten() {
            let entry = into.entry(table.clone()).or_default();
            if read {
                entry.0 += count(n);
            } else {
                entry.1 += count(n);
            }
        }
    }
}

/// The [`FLOOR`] of `table` for a push of `records` records, and none of a table without one.
fn floor(table: &str, records: u64) -> (u64, u64) {
    FLOOR.iter().find(|(floored, ..)| *floored == table).map_or(
        (0, 0),
        |(_, [rn, rf, r1], [wn, wf, w1], _)| {
            (rn * records + rf * HELD + r1, wn * records + wf * HELD + w1)
        },
    )
}

/// Enters in `beyond` each table `tabled` read or wrote past its [`FLOOR`] for `records` records.
fn floored(beyond: &mut BTreeMap<String, Beyond>, tabled: &serde_json::Value, records: u64) {
    let mut one = BTreeMap::new();
    tables(&mut one, tabled);
    for (table, (read, written)) in one {
        let (most_read, most_written) = floor(&table, records);
        let past = read.saturating_sub(most_read) + written.saturating_sub(most_written);
        if past == 0 {
            continue;
        }
        let held = beyond.entry(table).or_default();
        held.pushes += 1;
        if past > held.past {
            held.past = past;
            held.furthest = [records, read, written];
        }
    }
}

fn most(into: &mut BTreeMap<String, (u64, u64)>, tabled: &serde_json::Value) {
    let mut one = BTreeMap::new();
    tables(&mut one, tabled);
    for (table, (read, written)) in one {
        let held = into.entry(table).or_default();
        held.0 = held.0.max(read);
        held.1 = held.1.max(written);
    }
}

fn components(into: &mut BTreeMap<String, u64>, called: &serde_json::Value) -> u64 {
    let mut total = 0;
    for (name, n) in called.as_object().into_iter().flatten() {
        *into.entry(name.clone()).or_default() += count(n);
        total += count(n);
    }
    total
}

/// Each of `ops`' component calls, and all of them by name.
fn crossings(ops: &[serde_json::Value]) -> (Vec<u64>, BTreeMap<String, u64>) {
    let mut crossed = BTreeMap::new();
    let each = ops
        .iter()
        .map(|op| components(&mut crossed, &op["crossed"]))
        .collect();
    (each, crossed)
}

/// The first row of `table` whose `field` names `id`.
pub(super) fn within(
    socket: &mut Socket,
    table: &str,
    field: &str,
    id: &Value,
) -> Result<Value, String> {
    socket
        .rows(table)?
        .iter()
        .find(|row| Some(row[field].clone()) == json(id))
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or_else(|| format!("the deployment holds no {table} row of {id:?}"))
}

/// An id as the deployment's JSON writes it.
pub(super) fn json(id: &Value) -> Option<serde_json::Value> {
    match id {
        Value::String(id) => Some(serde_json::Value::String(id.clone())),
        _ => None,
    }
}

pub(super) fn id(socket: &mut Socket, table: &str, at: usize) -> Result<Value, String> {
    socket
        .rows(table)?
        .get(at)
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or_else(|| format!("the deployment holds no {table} row {at}"))
}

/// [`showing`], the world settled after it.
pub(super) fn watch(
    world: &mut World,
    at: usize,
    space: &Value,
    page: &Value,
) -> Result<(), String> {
    showing(world, at, space, page)?;
    world.settle()
}

/// The demo's page view on device `at`: the space, the page and its blocks.
pub(super) fn showing(
    world: &mut World,
    at: usize,
    space: &Value,
    page: &Value,
) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
    let watches = [
        (SPACE, "spaces:get", object(&[("id", space.clone())])),
        (PAGE, "pages:get", object(&[("id", page.clone())])),
        (
            BLOCKS,
            "pages:blocks",
            object(&[
                ("id", page.clone()),
                ("parent", Value::Null),
                ("paginationOpts", opts),
            ]),
        ),
    ];
    peer.driven.drive(
        watches
            .into_iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, &args),
                hosted: true,
            })
            .collect(),
    )
}

/// Alice's shared space with Bob joined by link, each holding its page and a block of their own:
/// the world and each member's block.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the space, its invite, its member and their blocks"
)]
pub(super) fn space(
    pack: &str,
    program: &str,
    dir: &Path,
    entropy: u64,
) -> Result<(World, Value, [Value; 2]), String> {
    let mut world = World::on(Socket::serving(program, "notes", entropy)?);
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    // Alice signed up as the demo seeds every account (`seed.ts`, `run`): her sample workspace,
    // written plain by the deployment's own code, before any space of hers. The socket stores no
    // file, so the showcase image names a stand-in id.
    world.socket.write(
        "samples:workspace",
        &serde_json::json!({
            "user": "alice",
            "name": "alice",
            "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
        }),
    )?;
    let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    let space = world
        .socket
        .rows("spaces")?
        .into_iter()
        .find(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no room")?;
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(String::new())),
        ]),
    )?;
    let page = within(&mut world.socket, "pages", "space", &space)?;
    let invited = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", space.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    if invited.get("token").and_then(Value::as_str).is_none() {
        return Err("the invite answered no token".to_owned());
    }
    let text = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    let alice = world.peers.first_mut().ok_or("no such device")?;
    let provider = alice.provider;
    alice.driven.drive(vec![CoreInput::Watch {
        watch: MEMBERS,
        provider,
        request: request(
            CallKind::Query,
            "members:list",
            &paginated(&[("space", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "members:create",
        &object(&[
            ("space", space.clone()),
            ("user", Value::String("bob".to_owned())),
            ("name", Value::String("bob".to_owned())),
            ("role", Value::String("editor".to_owned())),
        ]),
    )?;
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let fingerprint = state
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or("bob's keys show no fingerprint")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(fingerprint))]),
    )?;
    world.settle()?;
    for at in 0..2 {
        watch(&mut world, at, &space, &page)?;
    }
    for at in 0..2 {
        world.call(
            at,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", page.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("key", Value::String(format!("block-{at}"))),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String(String::new())),
            ]),
        )?;
    }
    let mut blocks: Vec<serde_json::Value> = world.socket.rows("blocks")?;
    blocks.retain(|row| Some(row["page"].clone()) == json(&page));
    blocks.sort_by(|a, b| {
        a["_creationTime"]
            .as_f64()
            .partial_cmp(&b["_creationTime"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let block = |at: usize| -> Result<Value, String> {
        blocks
            .get(at)
            .and_then(|row| row["key"].as_str())
            .map(|id| Value::String(id.to_owned()))
            .ok_or_else(|| format!("the deployment holds {} blocks", blocks.len()))
    };
    let held = [block(0)?, block(1)?];
    Ok((world, space, held))
}

/// Each member types their own mark into their own paragraph of one block, both at once, for
/// [`TWO`] rounds: at quiet after each round both devices show one text holding every mark typed so
/// far, and once the rounds end a fresh device of Alice's loads that text from the deployment. The
/// faults, none when both writers' edits stand everywhere.
fn two(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, space, [block, _]) = space(pack, program, &dir.join("two"), 0)?;
    let id = world
        .socket
        .rows("blocks")?
        .into_iter()
        .find(|row| row["key"].as_str() == block.as_str())
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no row for the block")?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    let typing = |text: &str, base: &str| {
        object(&[
            ("space", space.clone()),
            ("block", block.clone()),
            ("text", Value::String(text.to_owned())),
            ("base", Value::String(base.to_owned())),
        ])
    };
    for at in 0..2 {
        hold(&mut world, at, &id)?;
    }
    world.settle_within(ROUNDS)?;
    world
        .peers
        .first_mut()
        .ok_or("no alice")?
        .driven
        .call(CallKind::Mutation, "blocks:type", &typing(&seed, ""))
        .map_err(|error| format!("the seed: {error}"))?;
    world.settle_within(ROUNDS)?;
    let mut faults = Vec::new();
    for round in 1..=TWO {
        for by in 0..2 {
            let base = texted(&mut world, by)?;
            let text = marked(&base, by, round).ok_or_else(|| {
                format!("round {round}: writer {by}'s text {base:?} has no paragraph to mark")
            })?;
            world
                .peers
                .get_mut(by)
                .ok_or("no such device")?
                .driven
                .call(CallKind::Mutation, "blocks:type", &typing(&text, &base))
                .map_err(|error| format!("round {round}: writer {by}'s type: {error}"))?;
        }
        world.settle_within(ROUNDS)?;
        let texts = [texted(&mut world, 0)?, texted(&mut world, 1)?];
        for (by, text) in texts.iter().enumerate() {
            let missing: Vec<String> = (1..=round)
                .flat_map(|at| (0..2).map(move |writer| format!("[w{writer}r{at}]")))
                .filter(|mark| !text.contains(mark.as_str()))
                .collect();
            if !missing.is_empty() {
                faults.push(format!(
                    "round {round}: device {by} lacks {missing:?}: {text:?}"
                ));
            }
        }
        if texts[0] != texts[1] {
            faults.push(format!(
                "round {round}: the devices part: {:?} and {:?}",
                texts[0], texts[1]
            ));
        }
        if !faults.is_empty() {
            break;
        }
    }
    let mut fresh = Peer::new(
        "alice",
        3,
        Driven::apart(pack, &dir.join("two-fresh"))?.late(),
    );
    fresh.token = token("alice");
    fresh.boot()?;
    world.peers.push(fresh);
    world.settle_within(ROUNDS)?;
    hold(&mut world, 2, &id)?;
    world.settle_within(ROUNDS)?;
    let loaded = texted(&mut world, 2)?;
    let held = texted(&mut world, 0)?;
    if loaded != held {
        faults.push(format!(
            "the deployment's text {loaded:?} is not the devices' {held:?}"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// Bob types twice while the row stands ahead of his chunks, his core opened again between: his first
/// write ends that standing, and his page, handed nothing since, names the landing before it again.
/// `Err` where the refused keystroke is lost: his page `stays` and hears no refusal, or left and his
/// device keeps no rejected revision holding its text. The fault, while the fold it was typed into
/// still stands, is the refusal.
fn respanned(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for stays in [true, false] {
        let dir = dir.join(format!("respanned-{stays}"));
        let (mut world, note, _, _) = marked_past(pack, program, &dir)?;
        let retitle =
            |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
        let hers = marked(&shown_text(&world, 0)?, 0, 2).ok_or("no paragraph to mark")?;
        let landed = world.peer(0)?.driven.landed;
        retitled(&mut world, 0, &retitle(hers), landed)?;
        while stepped(&mut world, 0)? {}
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        world.socket.seat(bob.session);
        world.socket.moved(&mut bob.driven)?;
        let landed = bob.driven.landed;
        let first = marked(&shown_text(&world, 1)?, 1, 2).ok_or("no paragraph to mark")?;
        let second = marked(&first, 1, 3).ok_or("no paragraph to mark")?;
        retitled(&mut world, 1, &retitle(first), landed)?;
        world.relaunched(1, true, &mut |mut driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
        let bob = world.peer_mut(1)?;
        let attach = bob.driven.next_call();
        bob.driven.drive(vec![CoreInput::Attach {
            call: attach,
            worker: "page".to_owned(),
            client: "page".to_owned(),
            generation: 1,
            hosted: false,
            carries: false,
            held: false,
            reset: false,
            landed: None,
            carried: Vec::new(),
        }])?;
        let Some(CoreAnswer::Attached { provider, .. }) = bob.driven.settled(attach) else {
            return Err("the page attached as no provider".to_owned());
        };
        let call = bob.driven.next_call();
        bob.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand: Stand::Provider { provider },
                landed,
                ..request(CallKind::Mutation, "notes:retitle", &retitle(second))
            },
        }])?;
        let mut answer = bob.driven.settled(call);
        if !stays {
            bob.driven.drive(vec![CoreInput::Gone {
                worker: "page".to_owned(),
            }])?;
        }
        world.settle_within(ROUNDS)?;
        if answer.is_none() {
            answer = world.peer_mut(1)?.driven.settled(call);
        }
        let deployment = deployed(&mut world, &note)?;
        let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
        world.socket.close();
        let kept = format!("{called:?}").contains("[w1r3]");
        let heard = answer.as_ref().map(kind_of);
        if deployment.contains("[w1r3]") {
            continue;
        }
        if !(kept || stays && heard.as_deref().is_some_and(|heard| heard != "returned")) {
            return Err(format!(
                "his second keystroke is lost: his page (stays: {stays}) heard {heard:?} and his device keeps no text of it: {called:?}"
            ));
        }
        faults.push(format!(
            "his page (stays: {stays}) heard {heard:?} of his second keystroke, kept as a revision: {kept}"
        ));
    }
    Ok(faults)
}

/// Which text Bob types into while another member's mark is on its way to his device.
#[derive(Clone, Copy, Debug)]
enum Raced {
    /// The one his page shows once his device took this many of the frames that bring the mark.
    Shown(usize),
    /// The one his page showed, its landing kept, after the frame that puts the mark in the row and
    /// his app reopened offline.
    Reopened,
    /// The one his page shows once his link dropped after that frame and a call of another note
    /// answered him.
    Dropped,
    /// The row's, from the landing it went ahead of its chunks at.
    Page,
    /// The row's, from that landing, once its chunks landed too.
    Passed,
}

/// Alice's mark lands on the deployment, Bob's device takes some of the frames that bring it, and
/// he types his mark into the text `raced` names, from the landing he was handed with it. The
/// faults, none when the deployment holds every mark once and his device sent the call to the
/// deployment only where it held no fold of the text he typed into (fields/base.yaml, Trailed).
fn raced_by(pack: &str, program: &str, dir: &Path, raced: Raced) -> Result<Vec<String>, String> {
    let (mut world, note, _, _) = marked_past(pack, program, dir)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let hers = marked(&shown_text(&world, 0)?, 0, 2).ok_or("the text has no paragraph to mark")?;
    let landed = world.peer(0)?.driven.landed;
    retitled(&mut world, 0, &retitle(hers), landed)?;
    while stepped(&mut world, 0)? {}
    let frames = match raced {
        Raced::Shown(frames) => frames,
        Raced::Reopened | Raced::Dropped | Raced::Page | Raced::Passed => 1,
    };
    if frames > 0 {
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        world.socket.seat(bob.session);
        world.socket.moved(&mut bob.driven)?;
    }
    for _ in 1..frames {
        stepped(&mut world, 1)?;
    }
    let mut since = 0;
    (world.peer(1)?.driven.core)
        .store_held(&mut |store| {
            since = store.fields().landed()?;
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    let since = i64::try_from(since).ok();
    if matches!(raced, Raced::Dropped) {
        world.network(1, false)?;
        world.call(1, CallKind::Mutation, "notes:create", &object(&[]))?;
    }
    let (base, landed) = match raced {
        Raced::Shown(_) | Raced::Reopened | Raced::Dropped => {
            (shown_text(&world, 1)?, world.peer(1)?.driven.landed)
        }
        Raced::Page | Raced::Passed => (shown_text(&world, 0)?, since),
    };
    if matches!(raced, Raced::Dropped) && !base.contains("[w0r2]") && landed >= since {
        return Err(format!(
            "his page shows the text before alice's mark from landing {landed:?}, the row ahead since {since:?}"
        ));
    }
    match raced {
        Raced::Shown(_) | Raced::Dropped | Raced::Page => {}
        Raced::Reopened => {
            world.restart_between(1, false, &|_| Ok(()))?;
            read_text(&mut world, 1, &note)?;
        }
        Raced::Passed => while stepped(&mut world, 1)? {},
    }
    let his = marked(&base, 1, 2).ok_or("the text has no paragraph to mark")?;
    let from = wire(&mut world)?.len();
    let answered = retitled(&mut world, 1, &retitle(his), landed)?;
    let forwarded = wire(&mut world)?.iter().skip(from).any(|effect| {
        matches!(effect, CoreEffect::Send { message, .. } if message.contains(r#""kind":"forward""#))
    });
    world.settle_within(ROUNDS)?;
    if matches!(raced, Raced::Reopened | Raced::Dropped) {
        world.network(1, true)?;
        world.settle_within(ROUNDS)?;
    }
    let deployment = deployed(&mut world, &note)?;
    let mut faults = parted(&world, &deployment, &["alice", "bob"]);
    world.socket.close();
    for mark in ["[w0r0]", "[w1r0]", "[w1r1]", "[w0r2]", "[w1r2]"] {
        let times = deployment.matches(mark).count();
        if times != 1 {
            faults.push(format!(
                "{raced:?}: the deployment holds {mark} {times} times, his call {answered}: {deployment:?}"
            ));
        }
    }
    if forwarded != matches!(raced, Raced::Page | Raced::Passed) {
        faults.push(format!(
            "{raced:?}: his device sent the call as a forward: {forwarded}"
        ));
    }
    Ok(faults)
}

fn raced(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for raced in [
        Raced::Shown(0),
        Raced::Shown(1),
        Raced::Shown(2),
        Raced::Shown(3),
        Raced::Reopened,
        Raced::Dropped,
        Raced::Page,
        Raced::Passed,
    ] {
        let dir = dir.join(format!("raced-{raced:?}"));
        faults.extend(raced_by(pack, program, &dir, raced)?);
    }
    Ok(faults)
}

/// How far the other member's mark is when a member who only read the text types into it.
#[derive(Clone, Copy, Debug)]
struct Begun {
    /// The marks of hers his page showed before the one on its way.
    read: u32,
    /// The frames that bring that one his device took.
    frames: usize,
    /// Whether his app closed and opened again offline between them and his call.
    reopened: bool,
}

/// Alice and Bob are shown a note's text, `seed`, into which he never typed; `begun.read` marks of
/// hers reach his page, one more lands, and once his device took `begun.frames` of the frames that
/// bring it he types his into the text he was shown before them, from the landing he was handed with
/// it. The faults, none when the deployment and both devices hold each mark once, his refused to him
/// allowed where his app reopened (fields/base.yaml, Restart).
fn begun_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (seed, begun): (&str, Begun),
) -> Result<Vec<String>, String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id.as_str().ok_or("the create returned no id")?.to_owned());
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    let typed = |text: &str, by: usize, round: u32| {
        let title = marked(text, by, round).unwrap_or_else(|| format!("{text}[w{by}r{round}]"));
        object(&[("id", note.clone()), ("title", Value::String(title))])
    };
    for round in 0..begun.read {
        let hers = typed(&shown_text(&world, 0)?, 0, round);
        let landed = world.peer(0)?.driven.landed;
        retitled(&mut world, 0, &hers, landed)?;
        world.settle_within(ROUNDS)?;
    }
    let (shown, handed) = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    if shown.matches("[w0r").count() != usize::try_from(begun.read).unwrap_or_default() {
        return Err(format!("{begun:?}: bob's page shows {shown:?}"));
    }
    let hers = typed(&shown_text(&world, 0)?, 0, begun.read);
    let landed = world.peer(0)?.driven.landed;
    retitled(&mut world, 0, &hers, landed)?;
    while stepped(&mut world, 0)? {}
    if begun.frames > 0 {
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        world.socket.seat(bob.session);
        world.socket.moved(&mut bob.driven)?;
    }
    for _ in 1..begun.frames {
        stepped(&mut world, 1)?;
    }
    if begun.reopened {
        world.restart_between(1, false, &|_| Ok(()))?;
        read_text(&mut world, 1, &note)?;
    }
    let stands = world.peer(1)?.driven.landed;
    let answered = retitled(&mut world, 1, &typed(&shown, 1, 0), handed)?;
    world.settle_within(ROUNDS)?;
    if begun.reopened {
        world.network(1, true)?;
        world.settle_within(ROUNDS)?;
    }
    let deployment = deployed(&mut world, &note)?;
    let refused = begun.reopened && answered.starts_with("EMBEDDED_REJECTED");
    eprintln!(
        "{}",
        serde_json::json!({ "bytes": seed.len(), "begun": format!("{begun:?}"), "handed": handed, "stands": stands, "answered": answered.split(' ').next() })
    );
    let mut faults = parted(&world, &deployment, &["alice", "bob"]);
    world.socket.close();
    let hers = (0..=begun.read).map(|round| (format!("[w0r{round}]"), 1));
    for (mark, times) in hers.chain([("[w1r0]".to_owned(), usize::from(!refused))]) {
        let held = deployment.matches(&mark).count();
        if held != times {
            faults.push(format!(
                "{begun:?}, a text of {} bytes: the deployment holds {mark} {held} times, his call {answered}: {deployment:?}",
                seed.len()
            ));
        }
    }
    Ok(faults)
}

fn begun(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let paragraphs = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    for seed in ["", paragraphs.as_str()] {
        for read in 0..3 {
            for (frames, reopened) in [(0, false), (1, false), (2, false), (3, false), (1, true)] {
                let begun = Begun {
                    read,
                    frames,
                    reopened,
                };
                let dir = dir.join(format!("begun-{}-{read}-{frames}-{reopened}", seed.len()));
                faults.extend(begun_by(pack, program, &dir, (seed, begun))?);
            }
        }
    }
    Ok(faults)
}

/// Bob only reads a text while Alice types `marks` marks into it, each landed on his device before
/// the next: how many of the texts his page no longer shows his store still keeps, his page telling
/// it each landing it applied or none, and how many once his app is opened again
/// (runtime/kernel.yaml, Acked).
fn idle_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (marks, applies): (u32, bool),
) -> Result<[usize; 2], String> {
    let (mut world, note) = read_by_two(pack, program, dir, ("", applies))?;
    for round in 0..marks {
        let hers = ended(&note, &shown_text(&world, 0)?, 0, round);
        let landed = world.peer(0)?.driven.landed;
        retitled(&mut world, 0, &hers, landed)?;
        world.settle_within(ROUNDS)?;
    }
    let shown = shown_text(&world, 1)?;
    if !shown.contains(&format!("[w0r{}]", marks - 1)) {
        return Err(format!("bob's page never showed the last mark: {shown:?}"));
    }
    let kept = replaced(&world, 1)?;
    world.restart_between(1, true, &|_| Ok(()))?;
    world.settle_within(ROUNDS)?;
    let reopened = replaced(&world, 1)?;
    world.socket.close();
    Ok([kept, reopened])
}

fn idle(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for (marks, applies) in [(20, true), (60, true), (20, false)] {
        let dir = dir.join(format!("idle-{marks}-{applies}"));
        let [kept, reopened] = idle_by(pack, program, &dir, (marks, applies))?;
        eprintln!(
            "{}",
            serde_json::json!({ "marks": marks, "applies": applies, "texts kept": kept, "reopened": reopened })
        );
        if reopened != 0 {
            faults.push(format!(
                "opened again after {marks} marks his store keeps {reopened} texts no page names"
            ));
        }
        if applies && kept > 1 {
            faults.push(format!(
                "after {marks} marks his store keeps {kept} texts his page no longer shows"
            ));
        }
        if !applies && kept != usize::try_from(marks).unwrap_or_default() {
            return Err(format!(
                "a page that applied none keeps {kept} of {marks} texts, so the count reads nothing"
            ));
        }
    }
    Ok(faults)
}

/// Alice and Bob on a note's text `seed`, neither device ever having written it.
fn read_by_two(
    pack: &str,
    program: &str,
    dir: &Path,
    (seed, applies): (&str, bool),
) -> Result<(World, Value), String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let driven = Driven::apart(pack, &dir.join(user))?;
        let driven = if applies { driven } else { driven.late() };
        let mut peer = Peer::new(user, session, driven);
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id.as_str().ok_or("the create returned no id")?.to_owned());
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    Ok((world, note))
}

/// `text` with writer `by`'s mark for `round` typed at its end.
fn ended(note: &Value, text: &str, by: usize, round: u32) -> Value {
    let title = format!("{text}[w{by}r{round}]");
    object(&[("id", note.clone()), ("title", Value::String(title))])
}

/// What the deployment holds amiss of `marks`, each beside how often it should.
fn miscounted(deployment: &str, marks: &[(String, usize)]) -> Vec<String> {
    marks
        .iter()
        .filter_map(|(mark, times)| {
            let held = deployment.matches(mark.as_str()).count();
            (held != *times).then(|| {
                format!("the deployment holds {mark} {held} times, not {times}: {deployment:?}")
            })
        })
        .collect()
}

/// One landing of Bob's device behind the other, a call typed into the text each shows, by two tabs
/// or by one client (fields/base.yaml, Restart): the one behind first or last, the first call
/// pushed before the second or not.
fn lagging_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (seed, tabs, behind_first, pushed): (&str, bool, bool, bool),
) -> Result<Vec<String>, String> {
    let (mut world, note) = read_by_two(pack, program, dir, (seed, tabs))?;
    let ahead = world.peer(1)?.provider;
    let behind = if tabs {
        tabbed(&mut world.peer_mut(1)?.driven, &note, (1, None))?
    } else {
        ahead
    };
    world.settle_within(ROUNDS)?;
    let (older, handed) = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    let hers = ended(&note, &shown_text(&world, 0)?, 0, 0);
    let landed = world.peer(0)?.driven.landed;
    retitled(&mut world, 0, &hers, landed)?;
    world.settle_within(ROUNDS)?;
    let (newer, stands) = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    let mut calls = [
        (behind, ended(&note, &older, 1, 0), handed),
        (ahead, ended(&note, &newer, 1, 1), stands),
    ];
    if !behind_first {
        calls.reverse();
    }
    let [(first, typed, at_first), (second, after, at_second)] = calls;
    let retitle = "notes:retitle";
    let (_, landed) = called_as(&mut world, (1, first), retitle, &typed, at_first)?;
    if pushed {
        world.settle_within(ROUNDS)?;
    }
    let (_, refused) = called_as(&mut world, (1, second), retitle, &after, at_second)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    let mut faults = parted(&world, &deployment, &["alice", "bob"]);
    world.socket.close();
    let world = format!(
        "two tabs {tabs}, behind first {behind_first}, pushed {pushed}, {} bytes",
        seed.len()
    );
    eprintln!(
        "{}",
        serde_json::json!({ "world": world, "first": landed, "second": refused.split(' ').next() })
    );
    if landed != "returned" || !refused.starts_with("EMBEDDED_REJECTED") {
        faults.push(format!(
            "the first call answered {landed}, the second {refused}"
        ));
    }
    let (kept, left) = if behind_first { (0, 1) } else { (1, 0) };
    faults.extend(miscounted(
        &deployment,
        &[
            ("[w0r0]".to_owned(), 1),
            (format!("[w1r{kept}]"), 1),
            (format!("[w1r{left}]"), 0),
        ],
    ));
    Ok(faults
        .into_iter()
        .map(|fault| format!("{world}: {fault}"))
        .collect())
}

fn lagging(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for seed in ["", "lorem ipsum dolor sit amet"] {
        for (tabs, behind_first) in [(true, true), (true, false), (false, false)] {
            for pushed in [true, false] {
                let named = format!("lagging-{}-{tabs}-{behind_first}-{pushed}", seed.len());
                let world = (seed, tabs, behind_first, pushed);
                faults.extend(lagging_by(pack, program, &dir.join(named), world)?);
            }
        }
    }
    Ok(faults)
}

/// Clears the data of the member at `at` (sync/auth/partitions.yaml, Clear).
fn reset(world: &mut World, at: usize) -> Result<(), String> {
    let driven = &mut world.peer_mut(at)?.driven;
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Reset { call }]).map(drop)
}

fn code_of(answer: &str) -> String {
    answer.split(' ').next().unwrap_or_default().to_owned()
}

/// What is amiss once the member at `at`, told his keystroke was refused, types it again into the
/// text his page shows now: it lands beside every mark there.
fn again(world: &mut World, at: usize, note: &Value) -> Result<Vec<String>, String> {
    let (shown, landed) = (shown_text(world, at)?, world.peer(at)?.driven.landed);
    let answered = retitled(world, at, &ended(note, &shown, 1, 9), landed)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(world, note)?;
    Ok(if deployment == format!("{shown}[w1r9]") {
        Vec::new()
    } else {
        vec![format!(
            "typed again his keystroke answered {answered}, and the deployment holds {deployment:?}"
        )]
    })
}

/// What is amiss with what device `at` keeps of the refused keystroke `typed`, whose maker is gone,
/// once its app reopens: one refusal, holding the arguments as he typed them
/// (docs/spec/mutations/revisions.yaml, Called).
fn unkept(world: &mut World, at: usize, typed: &Value) -> Result<Vec<String>, String> {
    world.restart_between(at, true, &|_| Ok(()))?;
    world.settle_within(ROUNDS)?;
    let page = world.call(at, CallKind::Query, "vaults:called", &object(&[]))?;
    let kept: Vec<Value> = revisions_of(&page, "code", "EMBEDDED_REJECTED")
        .iter()
        .filter_map(|revision| super::oracle::call_of(revision)?.1.cloned())
        .collect();
    Ok(if matches!(&kept[..], [args] if args == typed) {
        Vec::new()
    } else {
        vec![format!(
            "his device keeps {kept:?} of the keystroke, not its text once"
        )]
    })
}

/// Bob reads a text over `read` landings, then clears his data; Alice's mark lands, his page shows it,
/// and a call his client typed before the clear, or one landing behind since, reaches his core: what
/// it answered, and what is amiss (sync/auth/partitions.yaml, Clear; runtime/kernel.yaml, Acked).
fn cleared_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (read, before): (u32, bool),
) -> Result<Vec<String>, String> {
    let (mut world, note) = read_by_two(pack, program, dir, ("lorem", true))?;
    let alice = |world: &mut World, round: u32| -> Result<(), String> {
        let hers = ended(&note, &shown_text(world, 0)?, 0, round);
        let landed = world.peer(0)?.driven.landed;
        retitled(world, 0, &hers, landed)?;
        world.settle_within(ROUNDS)?;
        Ok(())
    };
    for round in 0..read {
        alice(&mut world, round)?;
    }
    let mut stood = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    reset(&mut world, 1)?;
    world.settle_within(ROUNDS)?;
    if !before {
        stood = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    }
    world.peer_mut(1)?.driven.applies = false;
    alice(&mut world, read)?;
    let stands = world.peer(1)?.driven.landed;
    let answered = retitled(&mut world, 1, &ended(&note, &stood.0, 1, 0), stood.1)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    let mut faults = if before {
        again(&mut world, 1, &note)?
    } else {
        Vec::new()
    };
    world.socket.close();
    let world = format!("{read} marks read, typed before the clear {before}");
    eprintln!(
        "{}",
        serde_json::json!({ "world": world, "handed": stood.1, "stands": stands, "answered": code_of(&answered) })
    );
    if before != answered.starts_with("EMBEDDED_REJECTED") {
        faults.push(format!("his call answered {answered}"));
    }
    let mut counted: Vec<_> = (0..=read)
        .map(|round| (format!("[w0r{round}]"), 1))
        .collect();
    counted.push(("[w1r0]".to_owned(), usize::from(!before)));
    faults.extend(miscounted(&deployment, &counted));
    Ok(faults
        .into_iter()
        .map(|fault| format!("{world}: {fault}"))
        .collect())
}

fn cleared(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for read in [0, 5] {
        for before in [true, false] {
            let dir = dir.join(format!("cleared-{read}-{before}"));
            faults.extend(cleared_by(pack, program, &dir, (read, before))?);
        }
    }
    for queued in [Queued::Nothing, Queued::Apart, Queued::Same] {
        for maker in [Maker::Stays, Maker::Leaves, Maker::Reopens] {
            let dir = dir.join(format!("cleared-waiting-{queued:?}-{maker:?}"));
            let by = Relaunch::Cleared { queued, maker };
            faults.extend(waited_by(pack, program, &dir, by)?);
        }
    }
    Ok(faults)
}

/// How a tab is away while the other member types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Away {
    /// Its worker departed, its page still showing the text (runtime/tabs.yaml, Suspended).
    Suspended,
    /// Its leader's process ended under it once its device kept the text it shows.
    Crashed,
    /// Its worker departed and then its client ended (runtime/tabs.yaml, Carried).
    Ended,
    /// Its leader's process ended under it, and the next leader heard its client had ended.
    Lost,
    /// Its worker departed once the page showed another mark, before the core heard it did.
    Unheard,
    /// As [`Self::Unheard`], and the worker it came back with departed before it typed.
    Twice,
    /// As [`Self::Unheard`], and the end of its first worker was heard once it was back.
    Outlived,
}

impl Away {
    /// The page shows a landing the core never heard it applied.
    const fn unheard(self) -> bool {
        matches!(self, Self::Unheard | Self::Twice | Self::Outlived)
    }
}

/// Attaches the tab's `generation`th worker, standing at `landed`, as a provider that watches the
/// note and tells the core of no landing it applied since.
fn tabbed(
    driven: &mut Driven,
    note: &Value,
    (generation, landed): (i64, Option<i64>),
) -> Result<u32, String> {
    let attach = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call: attach,
        worker: format!("tab-{generation}"),
        client: "tab".to_owned(),
        generation,
        hosted: false,
        carries: true,
        held: false,
        reset: false,
        landed,
        carried: Vec::new(),
    }])?;
    let Some(CoreAnswer::Attached { provider, .. }) = driven.settled(attach) else {
        return Err("the tab attached as no provider".to_owned());
    };
    let args = object(&[("id", note.clone())]);
    driven.drive(vec![CoreInput::Watch {
        watch: TABBED + u32::try_from(generation).unwrap_or_default(),
        provider,
        request: request(CallKind::Query, "notes:whole", &args),
        hosted: false,
    }])?;
    driven.clients.remove(&provider);
    Ok(provider)
}

const TABBED: u32 = TYPED + 300;

fn away_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (marks, away): (u32, Away),
) -> Result<Vec<String>, String> {
    let (mut world, note) = read_by_two(pack, program, dir, ("lorem", true))?;
    let bob = world.peer_mut(1)?;
    tabbed(&mut bob.driven, &note, (1, None))?;
    world.settle_within(ROUNDS)?;
    let typed = |world: &mut World, round: u32| -> Result<(), String> {
        let hers = ended(&note, &shown_text(world, 0)?, 0, round);
        let landed = world.peer(0)?.driven.landed;
        retitled(world, 0, &hers, landed)?;
        world.settle_within(ROUNDS)?;
        Ok(())
    };
    let first = u32::from(away.unheard());
    for round in 0..first {
        typed(&mut world, round)?;
    }
    let (shown, stands) = (shown_text(&world, 1)?, world.peer(1)?.driven.landed);
    let gone = CoreInput::Gone {
        worker: "tab-1".to_owned(),
    };
    let crashes = matches!(away, Away::Crashed | Away::Lost);
    if !crashes {
        world.peer_mut(1)?.driven.drive(vec![gone])?;
    }
    for round in first..marks {
        if round == 1 && crashes {
            world.peer_mut(1)?.driven.attended.clear();
            world.restart_between(1, true, &|_| Ok(()))?;
            if !world.peer(1)?.driven.attended.contains("tab") {
                return Err(
                    "the reopened core attends no end of the tab it keeps a text for".to_owned(),
                );
            }
            read_text(&mut world, 1, &note)?;
            world.settle_within(ROUNDS)?;
        }
        typed(&mut world, round)?;
    }
    let lands = matches!(away, Away::Suspended | Away::Crashed);
    if matches!(away, Away::Ended | Away::Lost) {
        world.peer_mut(1)?.driven.drive(vec![CoreInput::Ended {
            client: "tab".to_owned(),
        }])?;
        world.settle_within(ROUNDS)?;
    }
    let kept = replaced(&world, 1)?;
    let mut provider = tabbed(&mut world.peer_mut(1)?.driven, &note, (2, stands))?;
    match away {
        Away::Twice => {
            world.settle_within(ROUNDS)?;
            let driven = &mut world.peer_mut(1)?.driven;
            driven.drive(vec![CoreInput::Gone {
                worker: "tab-2".to_owned(),
            }])?;
            provider = tabbed(driven, &note, (3, stands))?;
        }
        Away::Outlived => {
            world.settle_within(ROUNDS)?;
            world.peer_mut(1)?.driven.drive(vec![CoreInput::Ended {
                client: "tab".to_owned(),
            }])?;
        }
        Away::Suspended | Away::Crashed | Away::Ended | Away::Lost | Away::Unheard => {}
    }
    let typed = ended(&note, &shown, 1, 0);
    let (call, at_once) = called_as(&mut world, (1, provider), "notes:retitle", &typed, stands)?;
    world.settle_within(ROUNDS)?;
    let answered = (world.peer_mut(1)?.driven)
        .settled(call)
        .map_or(at_once, |answer| kind_of(&answer));
    let deployment = deployed(&mut world, &note)?;
    world.socket.close();
    eprintln!(
        "{}",
        serde_json::json!({ "away": format!("{away:?}"), "marks": marks, "texts kept": kept, "stands": stands, "answered": answered.split(' ').next() })
    );
    let mut faults = Vec::new();
    if kept != usize::from(lands || away.unheard()) {
        faults.push(format!("his device keeps {kept} texts for it"));
    }
    if lands != (answered == "returned") {
        faults.push(format!("its keystroke answered {answered}"));
    }
    let mut counted: Vec<_> = (0..marks)
        .map(|round| (format!("[w0r{round}]"), 1))
        .collect();
    counted.push(("[w1r0]".to_owned(), usize::from(lands)));
    faults.extend(miscounted(&deployment, &counted));
    Ok(faults
        .into_iter()
        .map(|fault| format!("{away:?} over {marks} marks: {fault}"))
        .collect())
}

/// The replaced texts the store of device `at` keeps.
fn replaced(world: &World, at: usize) -> Result<usize, String> {
    let mut kept = 0;
    (world.peer(at)?.driven.core)
        .store_held(&mut |store| {
            kept = store.fields().replaced()?;
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(kept)
}

fn away(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for away in [
        Away::Suspended,
        Away::Crashed,
        Away::Ended,
        Away::Lost,
        Away::Unheard,
        Away::Twice,
        Away::Outlived,
    ] {
        for marks in [20, 200] {
            let dir = dir.join(format!("away-{away:?}-{marks}"));
            faults.extend(away_by(pack, program, &dir, (marks, away))?);
        }
    }
    Ok(faults)
}

/// A row holding a text beside a nested list, each device following the list by its log and the text
/// by its chunks, so the row renders both together (docs/spec/fields/log.yaml, Unrendered). Bob is
/// the member whose device the rows below watch.
struct Beside {
    world: World,
    row: Value,
    note: Value,
    items: u8,
}

/// The watch of the note a call of the row reads.
const NAMED: u32 = 43;

impl Beside {
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let mut world = World::open(program)?;
        for (user, session) in [("alice", 1), ("bob", 2)] {
            let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
            peer.token = token(user);
            peer.boot()?;
            world.peers.push(peer);
        }
        world.settle_within(ROUNDS)?;
        let ids = (world.socket).write("kinds:own", &serde_json::json!({ "run": "beside" }))?;
        let id = |name: &str| ids[name].as_str().map(|id| Value::String(id.to_owned()));
        let (row, note) = (id("row").zip(id("first"))).ok_or("kinds:own returned no ids")?;
        for at in 0..2 {
            let peer = world.peer_mut(at)?;
            let provider = peer.provider;
            peer.driven.published = Some(Vec::new());
            let watch = |watch, name, args: &Value| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, args),
                hosted: true,
            };
            let run = object(&[("run", Value::String("beside".to_owned()))]);
            peer.driven.drive(vec![
                watch(TYPED, "kinds:get", &run),
                watch(NAMED, "notes:whole", &object(&[("id", note.clone())])),
            ])?;
        }
        world.settle_within(ROUNDS)?;
        let mut beside = Self {
            world,
            row,
            note,
            items: 0,
        };
        let seed = (0..4)
            .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
            .collect::<Vec<_>>()
            .join("\n\n");
        beside.put(0, Some(seed), true)?;
        beside.world.settle_within(ROUNDS)?;
        for by in 0..2 {
            let text = beside.marked(by, 1)?;
            beside.put(by, Some(text), true)?;
            beside.world.settle_within(ROUNDS)?;
        }
        Ok(beside)
    }

    fn marked(&self, by: usize, round: u32) -> Result<String, String> {
        marked(&shown_text(&self.world, by)?, by, round)
            .ok_or_else(|| "no paragraph to mark".to_owned())
    }

    /// Device `by` writes the row's text, its nested list grown by one item, or both, as one call.
    fn put(&mut self, by: usize, text: Option<String>, grows: bool) -> Result<String, String> {
        let mut fields = vec![("id", self.row.clone()), ("by", self.note.clone())];
        fields.extend(text.map(|text| ("text", Value::String(text))));
        if grows {
            self.items += 1;
            let items = (0..self.items).map(|n| object(&[("n", Value::Float64(f64::from(n)))]));
            fields.push(("deep", object(&[("items", Value::Array(items.collect()))])));
        }
        let landed = self.world.peer(by)?.driven.landed;
        let (_, answered) = called(&mut self.world, by, "kinds:put", &object(&fields), landed)?;
        Ok(answered)
    }

    /// The faults, none when the deployment's text holds each of `marks` once and both devices show it.
    fn faults(&mut self, world: &str, marks: &[&str]) -> Result<Vec<String>, String> {
        let kept = json(&self.row).ok_or("the row's id is no JSON")?;
        let deployment = (self.world.socket.rows("kinds")?.into_iter())
            .find(|held| held["_id"] == kept)
            .and_then(|held| held["text"].as_str().map(str::to_owned))
            .ok_or("the deployment holds no text of the row")?;
        let mut faults = parted(&self.world, &deployment, &["alice", "bob"]);
        for mark in marks {
            let times = deployment.matches(mark).count();
            if times != 1 {
                faults.push(format!(
                    "the deployment holds {mark} {times} times: {deployment:?}"
                ));
            }
        }
        Ok(faults
            .into_iter()
            .map(|fault| format!("{world}: {fault}"))
            .collect())
    }
}

/// Bob writes a [`Beside`] row's text and list offline while Alice's mark lands in the text, and his
/// device takes up to [`BROUGHT`] frames of his return before his link drops once more: once all
/// settles his page shows both marks.
fn pinned(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for frames in 0..=BROUGHT {
        let mut beside = Beside::open(pack, program, &dir.join(format!("pinned-{frames}")))?;
        beside.world.network(1, false)?;
        let hers = beside.marked(0, 2)?;
        beside.put(0, Some(hers), true)?;
        while stepped(&mut beside.world, 0)? {}
        let bob = beside.world.peer_mut(1)?;
        bob.online = true;
        (bob.driven).drive(vec![CoreInput::Network { online: true }])?;
        for _ in 0..frames {
            stepped(&mut beside.world, 1)?;
        }
        beside.world.network(1, false)?;
        let his = beside.marked(1, 2)?;
        beside.put(1, Some(his), true)?;
        beside.world.network(1, true)?;
        beside.world.settle_within(ROUNDS)?;
        let world = format!("{frames} frames");
        faults.extend(beside.faults(&world, &["[w0r1]", "[w1r1]", "[w0r2]", "[w1r2]"])?);
        beside.world.socket.close();
    }
    Ok(faults)
}

/// The most frames of a return the pinned part takes: the last brings the row's page.
const BROUGHT: usize = 6;

/// The faults of [`BARRED`]: Bob types after Alice's word offline, while she makes him a viewer, so
/// the deployment refuses it, and then she removes him.
fn barred(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, space, [key, _]) = space(pack, program, &dir.join("barred"), 0)?;
    let row = world
        .socket
        .rows("blocks")?
        .into_iter()
        .find(|row| row["key"].as_str() == key.as_str())
        .ok_or("the deployment holds no row for the block")?;
    let id = |field: &str| Value::String(row[field].as_str().unwrap_or_default().to_owned());
    let (block, page) = (id("_id"), id("page"));
    let typing = |text: &str, base: &str| {
        object(&[
            ("space", space.clone()),
            ("block", key.clone()),
            ("text", Value::String(text.to_owned())),
            ("base", Value::String(base.to_owned())),
        ])
    };
    world.call(0, CallKind::Mutation, "blocks:type", &typing("hers", ""))?;
    world.settle()?;
    world.network(1, false)?;
    world.call(
        1,
        CallKind::Mutation,
        "blocks:type",
        &typing("hers his", "hers"),
    )?;
    let member = world
        .socket
        .rows("members")?
        .into_iter()
        .find(|row| row["user"] == "bob" && row["space"].as_str() == space.as_str())
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no membership of bob's")?;
    world.call(
        0,
        CallKind::Mutation,
        "members:update",
        &object(&[
            ("id", member.clone()),
            ("role", Value::String("viewer".to_owned())),
        ]),
    )?;
    world.settle()?;
    world.network(1, true)?;
    world.settle()?;
    let refused = paginated(&[("id", page.clone())]);
    let kept = |listed: &Value, field: &str| {
        let listed = listed.get("page").and_then(Value::as_array);
        listed.map_or(0, |page| {
            let rows = page.iter().filter(|row| row.get(field).is_some());
            rows.count()
        })
    };
    let mine = world.call(1, CallKind::Query, "rev:refused", &refused)?;
    if kept(&mine, "value") != 1 {
        return Err(format!("a viewer's refused edit is not listed: {mine:?}"));
    }
    world.call(
        0,
        CallKind::Mutation,
        "members:remove",
        &object(&[("id", member)]),
    )?;
    world.settle()?;
    let mut faults = Vec::new();
    for online in [true, false] {
        world.network(1, online)?;
        let when = if online { "online" } else { "offline" };
        let mut said = |query: &str, args: &Value| {
            let answered = world.call(1, CallKind::Query, query, args);
            answered.map_err(|error| error.replace(query, "it"))
        };
        let block = said(
            "rev:block",
            &paginated(&[("id", page.clone()), ("block", block.clone())]),
        );
        let refused = said("rev:refused", &refused);
        if refused != block || block.is_ok() {
            faults.push(format!(
                "{when}: rev:refused answers {refused:?} where rev:block answers {block:?}"
            ));
        }
        let notice = said("rev:notice", &object(&[("id", page.clone())]));
        if notice != Ok(Value::Null) {
            faults.push(format!("{when}: rev:notice answers {notice:?}"));
        }
        let cards = world.call(1, CallKind::Query, "rev:unsaved", &paginated(&[]))?;
        if (kept(&cards, "code"), kept(&cards, "value")) != (1, 0) {
            faults.push(format!("{when}: rev:unsaved answers {cards:?}"));
        }
    }
    world.socket.close();
    Ok(faults)
}

/// Both members type at the end of one block at once, for [`TWO`] rounds. The faults, none when no
/// device lists a refused write, since the deployment refused none ([`NOTICED`]).
fn noticed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, space, [block, _]) = space(pack, program, &dir.join("noticed"), 0)?;
    let id = world
        .socket
        .rows("blocks")?
        .into_iter()
        .find(|row| row["key"].as_str() == block.as_str())
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no row for the block")?;
    for at in 0..2 {
        hold(&mut world, at, &id)?;
    }
    world.settle_within(ROUNDS)?;
    for round in 1..=TWO {
        for (by, letter) in ["a", "B"].into_iter().enumerate() {
            let base = texted(&mut world, by)?;
            let typed = object(&[
                ("space", space.clone()),
                ("block", block.clone()),
                ("text", Value::String(format!("{base}{letter}"))),
                ("base", Value::String(base)),
            ]);
            world
                .peers
                .get_mut(by)
                .ok_or("no such device")?
                .driven
                .call(CallKind::Mutation, "blocks:type", &typed)
                .map_err(|error| format!("round {round}: writer {by}'s type: {error}"))?;
        }
        world.settle_within(ROUNDS)?;
    }
    let refused = world.socket.rejected()?;
    if !refused.is_empty() {
        return Err(format!("the deployment refused {refused:?}"));
    }
    let mut faults = Vec::new();
    for at in 0..2 {
        let text = texted(&mut world, at)?;
        let listed = world.call(at, CallKind::Query, "rev:unsaved", &paginated(&[]))?;
        let listed = listed.get("page").and_then(Value::as_array);
        let listed = listed.ok_or("the list of refused writes is no page")?;
        eprintln!(
            "{}",
            serde_json::json!({ "device": at, "text": text, "cards": listed.len() })
        );
        faults.extend(listed.iter().map(|card| {
            let read = |field: &str| card.get(field).and_then(Value::as_str);
            format!(
                "device {at} lists a refused write of {:?}, origin {:?}, code {:?}, where the deployment refused none",
                read("table"),
                read("origin"),
                read("code"),
            )
        }));
    }
    world.socket.close();
    Ok(faults)
}

/// What showed Bob the note's text: `notes:whole`, which returns its document, so his device holds
/// its row (fields/disclosure.yaml, Capability), or `notes:text`, which returns its value alone.
#[derive(Clone, Copy)]
enum Shown {
    Holder,
    Projection,
}

fn holder(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    forwarded(pack, program, dir, Shown::Holder)
}

fn projection(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    forwarded(pack, program, dir, Shown::Projection)
}

/// Device `at` watches `notes:text` of `note`, whose answer is the text alone and discloses no
/// row, its answers kept in `published`.
fn projected(world: &mut World, at: usize, note: &Value) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.published = Some(Vec::new());
    peer.driven.drive(vec![CoreInput::Watch {
        watch: TYPED,
        provider,
        request: request(
            CallKind::Query,
            "notes:text",
            &object(&[("id", note.clone()), ("plain", Value::Boolean(true))]),
        ),
        hosted: true,
    }])
}

/// Alice holds a note's row and Bob is shown its seed as `shown` names; Alice's mark lands in her
/// paragraph while Bob's device is off the network, and once it is back, before it settles with
/// the deployment, Bob types his mark into his paragraph of the seed he was shown. His device cannot run
/// the call: as a holder his handler reads a note his device was never handed
/// (fields/disclosure.yaml, Withheld), and shown the value alone he holds no row. So the call is
/// forwarded. The faults, none when a holder's call keeps both marks and a projection's write
/// stands whole, as plain Convex's run of the same calls leaves it (fields/merge.yaml, Turn), and
/// both devices show the deployment's text.
fn forwarded(pack: &str, program: &str, dir: &Path, shown: Shown) -> Result<Vec<String>, String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    let other = world.socket.write("notes:create", &serde_json::json!({}))?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    read_text(&mut world, 0, &note)?;
    match shown {
        Shown::Holder => read_text(&mut world, 1, &note)?,
        Shown::Projection => projected(&mut world, 1, &note)?,
    }
    world.settle_within(ROUNDS)?;
    if shown_text(&world, 1)? != seed {
        return Err("bob was never shown the seed".to_owned());
    }
    world.network(1, false)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let hers = marked(&seed, 0, 1).ok_or("the seed has no paragraph to mark")?;
    let landed = world.peers.first().ok_or("no alice")?.driven.landed;
    let mut outcomes = vec![retitled(&mut world, 0, &retitle(hers), landed)?];
    world.settle_within(ROUNDS)?;
    if !deployed(&mut world, &note)?.contains("[w0r1]") {
        return Err("alice's mark never reached the deployment before bob's call".to_owned());
    }
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    bob.online = true;
    bob.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    let base = shown_text(&world, 1)?;
    if base != seed {
        return Err(format!(
            "bob was shown {base:?}, not the seed, when he typed"
        ));
    }
    let his = marked(&base, 1, 1).ok_or("the seed has no paragraph to mark")?;
    let landed = world.peers.get(1).ok_or("no bob")?.driven.landed;
    let (call, answered) = match shown {
        Shown::Holder => {
            let other = serde_json::from_value::<String>(other)
                .map_err(|_| "the other create returned no id")?;
            let mut args = retitle(his.clone());
            if let Value::Object(fields) = &mut args {
                fields.insert("other".to_owned(), Value::String(other));
            }
            called(&mut world, 1, "notes:retitleWith", &args, landed)?
        }
        Shown::Projection => called(
            &mut world,
            1,
            "notes:retitle",
            &retitle(his.clone()),
            landed,
        )?,
    };
    if answered != "waiting" {
        return Err(format!(
            "bob's device answered {answered:?} within its turn, so it never forwarded his call"
        ));
    }
    outcomes.push(answered);
    world.settle_within(ROUNDS)?;
    let ran = judged(&mut world, &note, shown, (call, &his), &outcomes);
    world.socket.close();
    ran
}

/// The verdict on [`forwarded`] once the world settled after Bob's call `call`, which typed `his`:
/// an error, outside the gate, where his call never returned, his mark never landed or a device
/// parts from the deployment; otherwise the gate's faults.
fn judged(
    world: &mut World,
    note: &Value,
    shown: Shown,
    (call, his): (u32, &str),
    outcomes: &[String],
) -> Result<Vec<String>, String> {
    let eventual = world.peers.get_mut(1).ok_or("no bob")?.driven.settled(call);
    if !matches!(eventual, Some(CoreAnswer::Returned { .. })) {
        return Err(format!(
            "bob's forwarded call never returned: {:?}",
            eventual.as_ref().map(kind_of)
        ));
    }
    let deployment = deployed(world, note)?;
    if !deployment.contains("[w1r1]") {
        return Err(format!(
            "the deployment's text lacks bob's [w1r1] once his call returned: {deployment:?}"
        ));
    }
    let parted = parted(world, &deployment, &["alice", "bob"]);
    if !parted.is_empty() {
        return Err(parted.join("; "));
    }
    let mut faults = Vec::new();
    match shown {
        Shown::Holder => {
            if !deployment.contains("[w0r1]") {
                faults.push(format!(
                    "the deployment's text lacks alice's [w0r1] once bob's forwarded call returned (the calls answered {outcomes:?} at once): {deployment:?}"
                ));
            }
        }
        Shown::Projection => {
            if deployment != his {
                faults.push(format!(
                    "the deployment's text {deployment:?} is not bob's write {his:?}, the plain twin's"
                ));
            }
        }
    }
    Ok(faults)
}

/// What happens between Alice's first mark landing and her keystroke from the landing her page was
/// handed then.
#[derive(Clone, Copy, Debug)]
enum Kept {
    /// Bob's mark lands on her device and her core reopens.
    Reopened,
    /// Bob's mark lands on her device and her core reopens offline; she comes back once she typed.
    Offline,
    /// Bob's mark lands on her device; her core stays open.
    Stayed,
    /// As `Stayed`, her core reopened before Bob's mark lands, so no write of hers since the reopen
    /// keeps the field in memory.
    Relaunched,
    /// As `Relaunched`, her keystroke typed into the text her page then shows, from the landing it
    /// was handed with it.
    Latest,
    /// As `Latest`, Bob's mark landing while her device is off the network and her core reopened.
    Away,
    /// As `Relaunched`, her core reopened again once Bob's mark landed.
    Twice,
    /// Her core reopens with no landing past hers.
    Alone,
    /// Her own mark lands, from that landing, and her core reopens.
    Own,
    /// She types her mark offline while Bob's lands, so her own record and his land on her device
    /// together once she is back, and her core reopens.
    Mixed,
    /// Bob's mark lands, her core reopens, and her page is handed the landing with it.
    Newer,
}

impl Kept {
    /// Whether her keystroke from the landing she was handed is refused as written from a state
    /// her reopened store no longer holds (fields/base.yaml, Restart).
    const fn refused(self) -> bool {
        matches!(
            self,
            Self::Reopened | Self::Offline | Self::Mixed | Self::Relaunched | Self::Twice
        )
    }
}

fn reopened(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Reopened)
}

fn reoffline(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Offline)
}

fn stayed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Stayed)
}

fn older(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for kept in [Kept::Relaunched, Kept::Twice, Kept::Latest, Kept::Away] {
        let found = restarted(pack, program, &dir.join(format!("{kept:?}")), kept)?;
        faults.extend(found.iter().map(|fault| format!("{kept:?}: {fault}")));
    }
    Ok(faults)
}

fn alone(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Alone)
}

fn own(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Own)
}

fn newer(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Newer)
}

fn mixed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    restarted(pack, program, dir, Kept::Mixed)
}

/// Device `at` watches `notes:whole` of `note`, which discloses the row, its answers kept in
/// `published`.
fn read_text(world: &mut World, at: usize, note: &Value) -> Result<(), String> {
    read_as(world, at, note, "notes:whole")
}

/// Device `at`'s watch of the note by the query `name`, its publications kept.
fn read_as(world: &mut World, at: usize, note: &Value, name: &str) -> Result<(), String> {
    read_under(world, at, note, name, TYPED)
}

/// [`read_as`] under the watch `watch`.
fn read_under(
    world: &mut World,
    at: usize,
    note: &Value,
    name: &str,
    watch: u32,
) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.published = Some(Vec::new());
    peer.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, &object(&[("id", note.clone())])),
        hosted: true,
    }])
}

/// The codes of the `rejected` revisions of `notes:retitle` device `at` keeps.
fn rejected(world: &mut World, at: usize) -> Result<Vec<String>, String> {
    let called = world.call(at, CallKind::Query, "vaults:called", &object(&[]))?;
    Ok(called
        .get("page")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |page| {
            page.iter()
                .filter(|revision| {
                    revision.get("path").and_then(Value::as_str) == Some("notes:retitle")
                })
                .filter_map(|revision| revision.get("code").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        }))
}

/// Alice and Bob hold a note's text and land their first marks. Alice's page keeps the landing it
/// was handed then, as a page keeps the last it was handed across a tab's failover; what `kept`
/// names happens, and she types her mark from the landing her page holds (fields/base.yaml,
/// Restart). Where that landing names a state her reopened store no longer holds, the keystroke is
/// refused `EMBEDDED_REJECTED` to her, who hears it, so no revision keeps it, and her next keystroke, typed into
/// the text her page now shows from the landing it was handed with it, lands. The faults, none when
/// the deployment keeps every mark that landed.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: its marks, its reopen, its refusal and its recovery"
)]
fn restarted(pack: &str, program: &str, dir: &Path, kept: Kept) -> Result<Vec<String>, String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let mut outcomes = Vec::new();
    for (at, by) in [(0, 0), (1, 1)] {
        let text = shown_text(&world, at)?;
        let first = marked(&text, by, 0).ok_or("the text has no paragraph to mark")?;
        let landed = world.peers.get(at).ok_or("no such device")?.driven.landed;
        outcomes.push(retitled(&mut world, at, &retitle(first), landed)?);
        world.settle_within(ROUNDS)?;
    }
    if matches!(kept, Kept::Relaunched | Kept::Latest | Kept::Twice) {
        world.restart_between(0, true, &|_| Ok(()))?;
        read_text(&mut world, 0, &note)?;
        world.settle_within(ROUNDS)?;
    }
    let shown = shown_text(&world, 0)?;
    if !shown.contains("[w0r0]") || !shown.contains("[w1r0]") {
        return Err(format!("the first marks never reached alice: {shown:?}"));
    }
    let handed = world.peers.first().ok_or("no alice")?.driven.landed;
    let mut marks = vec!["[w0r0]", "[w1r0]"];
    let mut base = shown.clone();
    match kept {
        Kept::Alone => {}
        Kept::Own => {
            let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
            outcomes.push(retitled(&mut world, 0, &retitle(hers), handed)?);
            world.settle_within(ROUNDS)?;
            base = shown_text(&world, 0)?;
            if !base.contains("[w0r1]") {
                return Err(format!("alice's own mark never landed: {base:?}"));
            }
            marks.push("[w0r1]");
        }
        Kept::Mixed => {
            world.network(0, false)?;
            let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
            outcomes.push(retitled(&mut world, 0, &retitle(hers.clone()), handed)?);
            let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
            let landed = world.peers.get(1).ok_or("no bob")?.driven.landed;
            outcomes.push(retitled(&mut world, 1, &retitle(his), landed)?);
            world.settle_within(ROUNDS)?;
            world.network(0, true)?;
            world.settle_within(ROUNDS)?;
            let both = shown_text(&world, 0)?;
            if !both.contains("[w0r1]") || !both.contains("[w1r1]") {
                return Err(format!("the r1 marks never both reached alice: {both:?}"));
            }
            base = hers;
            marks.extend(["[w0r1]", "[w1r1]"]);
        }
        Kept::Reopened
        | Kept::Offline
        | Kept::Stayed
        | Kept::Relaunched
        | Kept::Latest
        | Kept::Away
        | Kept::Twice
        | Kept::Newer => {
            if matches!(kept, Kept::Away) {
                world.network(0, false)?;
            }
            let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
            let landed = world.peers.get(1).ok_or("no bob")?.driven.landed;
            outcomes.push(retitled(&mut world, 1, &retitle(his), landed)?);
            world.settle_within(ROUNDS)?;
            if matches!(kept, Kept::Away) {
                world.restart_between(0, false, &|_| Ok(()))?;
                read_text(&mut world, 0, &note)?;
                world.settle_within(ROUNDS)?;
                if shown_text(&world, 0)?.contains("[w1r1]") {
                    return Err("bob's mark reached alice off the network".to_owned());
                }
                world.network(0, true)?;
                world.settle_within(ROUNDS)?;
            }
            if !shown_text(&world, 0)?.contains("[w1r1]") {
                return Err("bob's mark never reached alice".to_owned());
            }
            let later = world.peers.first().ok_or("no alice")?.driven.landed;
            if handed
                .zip(later)
                .is_none_or(|(handed, later)| handed >= later)
            {
                return Err(format!(
                    "alice's landing never moved past {handed:?} with bob's mark (her store's last {later:?})"
                ));
            }
            marks.push("[w1r1]");
        }
    }
    match kept {
        Kept::Stayed | Kept::Relaunched | Kept::Latest | Kept::Away => {}
        Kept::Offline => {
            world.network(0, false)?;
            world.restart_between(0, false, &|_| Ok(()))?;
        }
        Kept::Reopened | Kept::Alone | Kept::Own | Kept::Mixed | Kept::Twice | Kept::Newer => {
            world.restart_between(0, true, &|_| Ok(()))?;
        }
    }
    if !matches!(kept, Kept::Relaunched | Kept::Latest | Kept::Away) {
        read_text(&mut world, 0, &note)?;
        world.settle_within(ROUNDS)?;
    }
    let pushed = world.socket.pushes()?.len();
    let round = if matches!(kept, Kept::Own | Kept::Mixed) {
        2
    } else {
        1
    };
    let (text, from) = match kept {
        Kept::Newer | Kept::Latest | Kept::Away => (
            shown_text(&world, 0)?,
            world.peers.first().ok_or("no alice")?.driven.landed,
        ),
        _ => (base, handed),
    };
    let hers = marked(&text, 0, round).ok_or("the text has no paragraph to mark")?;
    let answered = retitled(&mut world, 0, &retitle(hers), from)?;
    outcomes.push(answered.clone());
    world.settle_within(ROUNDS)?;
    let mut faults = Vec::new();
    let codes = rejected(&mut world, 0)?;
    if kept.refused() {
        if !answered.starts_with("EMBEDDED_REJECTED") {
            faults.push(format!(
                "alice's keystroke from landing {handed:?} answered {answered:?}, not EMBEDDED_REJECTED"
            ));
        }
        if !codes.is_empty() {
            faults.push(format!(
                "alice's device keeps the rejected revisions {codes:?} of a call she heard refused"
            ));
        }
        let current = shown_text(&world, 0)?;
        let landed = world.peers.first().ok_or("no alice")?.driven.landed;
        let again = marked(&current, 0, round).ok_or("the text has no paragraph to mark")?;
        let recovered = retitled(&mut world, 0, &retitle(again), landed)?;
        if recovered != "returned" {
            faults.push(format!(
                "alice's next keystroke, from landing {landed:?} with the text her page shows, answered {recovered:?}"
            ));
        }
        outcomes.push(recovered);
        world.settle_within(ROUNDS)?;
    } else {
        if answered != "returned" {
            faults.push(format!(
                "alice's keystroke from landing {from:?} answered {answered:?} within its turn, not run on her device"
            ));
        }
        if !codes.is_empty() {
            faults.push(format!(
                "alice's device keeps the rejected revisions {codes:?}"
            ));
        }
    }
    marks.push(if round == 2 { "[w0r2]" } else { "[w0r1]" });
    if matches!(kept, Kept::Offline) {
        world.network(0, true)?;
        world.settle_within(ROUNDS)?;
    }
    let frames = sent(&mut world, pushed)?;
    let deployment = deployed(&mut world, &note)?;
    let missing: Vec<&str> = marks
        .iter()
        .copied()
        .filter(|mark| !deployment.contains(mark))
        .collect();
    faults.extend(parted(&world, &deployment, &["alice", "bob"]));
    world.socket.close();
    eprintln!(
        "{}",
        serde_json::json!({ "handed": handed, "outcomes": outcomes, "rejected": codes, "last pushes": frames })
    );
    if !missing.is_empty() {
        faults.push(format!(
            "the deployment's text lacks {missing:?} (alice typed from landing {from:?}; the calls answered {outcomes:?} at once): {deployment:?}"
        ));
    }
    Ok(faults)
}

/// When Bob's app relaunches while his keystroke waits for his second device's keys.
#[derive(Clone, Copy, Debug)]
enum Relaunch {
    /// Alice's mark lands on his device, which stays open.
    Open,
    /// His app closes and opens again, then Alice's mark lands on his device.
    Before,
    /// Alice's mark lands on his device, then his app closes and opens again.
    After,
    /// Alice's mark lands on his device, then his app closes and opens again on a store whose layout
    /// it cannot read, which it empties (docs/spec/storage/layout.md, Emptied).
    Emptied,
    /// Alice's mark lands on his device, the deployment's contract moves, so his app empties its
    /// store in place, and then his app closes and opens again (docs/spec/sync/reset.md, Epoch).
    Rotated,
    /// He clears his data, a write of his own unsent or none, then Alice's mark lands on his device
    /// (docs/spec/sync/auth/partitions.yaml, Clear).
    Cleared { queued: Queued, maker: Maker },
}

/// The write of his own unsent when he clears his data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Queued {
    Nothing,
    /// Another note.
    Apart,
    /// The same text, whose held state its record keeps past the clear.
    Same,
}

/// Where the page that typed a waiting keystroke is once its refusal comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Maker {
    Stays,
    /// A tab of an app still open, which ends.
    Leaves,
    /// His app closed and opened again.
    Reopens,
}

/// The faults of `by` in the note's text the deployment ends with, none when it keeps both marks
/// or, where his app closed after her mark landed, his device keeps the refused keystroke
/// (fields/base.yaml, Restart), or, where he cleared his data in an app still open, it is refused to
/// him (fields/base.yaml, Restart).
fn kept_both(by: Relaunch, deployment: &str, codes: &[String]) -> Vec<String> {
    let mut faults = Vec::new();
    if !deployment.contains("[w0r1]") {
        faults.push(format!(
            "{by:?}: the deployment's text lacks alice's [w0r1]: {deployment:?}"
        ));
    }
    let kept = !matches!(by, Relaunch::Open | Relaunch::Before) && codes == ["EMBEDDED_REJECTED"];
    if !deployment.contains("[w1r1]") && !kept {
        faults.push(format!(
            "{by:?}: bob's [w1r1] is neither the deployment's nor kept as refused ({codes:?}): {deployment:?}"
        ));
    }
    faults
}

/// The second device of [`waited_by`]'s world.
const FRESH: usize = 2;

/// Alice and Bob's second device, each reading a note's text, and the note.
fn unapproved(pack: &str, program: &str, dir: &Path) -> Result<(World, Value), String> {
    let mut world = super::parked::booted(pack, program, dir)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    let mut fresh = Peer::new(
        "bob",
        3,
        Driven::apart(pack, &dir.join("bob-fresh"))?.late(),
    );
    fresh.token = token("bob");
    fresh.boot()?;
    world.peers.push(fresh);
    for at in [0, FRESH] {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    Ok((world, note))
}

/// Alice and Bob's second device hold a note's text, and that device holds no key of his account
/// until his first approves it (docs/spec/sync/keys.yaml, Unlocked). On it Bob makes a sealed vault
/// and then types his mark into the text he is shown, so both calls wait in order
/// (runtime/kernel.yaml, Loaded; storage/outbox.md, Parked). Alice's mark lands on his device as
/// `by` names, and his first device approves the second. The faults, none when the deployment keeps
/// both marks or, where his app closed after her mark landed, his device keeps the refused
/// keystroke (fields/base.yaml, Restart).
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: its calls, what befalls his app, its refusal and what is kept of it"
)]
fn waited_by(pack: &str, program: &str, dir: &Path, by: Relaunch) -> Result<Vec<String>, String> {
    let (mut world, note) = unapproved(pack, program, dir)?;
    for (at, by) in [(0, 0), (FRESH, 1)] {
        let first =
            marked(&shown_text(&world, at)?, by, 0).ok_or("the text has no paragraph to mark")?;
        let landed = world.peers.get(at).ok_or("no such device")?.driven.landed;
        retitled(&mut world, at, &titled(&note, first), landed)?;
        world.settle_within(ROUNDS)?;
    }
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let queued = match by {
        Relaunch::Cleared { queued, .. } => queued,
        _ => Queued::Nothing,
    };
    let landed = world.peer(FRESH)?.driven.landed;
    let made = match queued {
        Queued::Nothing => "returned".to_owned(),
        Queued::Apart => called(&mut world, FRESH, "notes:create", &object(&[]), landed)?.1,
        Queued::Same => {
            let shown = shown_text(&world, FRESH)?;
            called(
                &mut world,
                FRESH,
                "notes:retitle",
                &ended(&note, &shown, 1, 2),
                landed,
            )?
            .1
        }
    };
    if made != "returned" {
        return Err(format!("{by:?}: his unsent write answered {made:?}"));
    }
    let shown = shown_text(&world, FRESH)?;
    let landed = world.peer(FRESH)?.driven.landed;
    let made = vaulted(&mut world, landed)?;
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let leaves = matches!(
        by,
        Relaunch::Cleared {
            maker: Maker::Leaves,
            ..
        }
    );
    let bob = world.peer_mut(FRESH)?;
    let maker = if leaves {
        tabbed(&mut bob.driven, &note, (1, landed))?
    } else {
        bob.provider
    };
    let keystroke = retitle(his);
    let (call, typed) = called_as(
        &mut world,
        (FRESH, maker),
        "notes:retitle",
        &keystroke,
        landed,
    )?;
    if [made.as_str(), typed.as_str()] != ["waiting", "waiting"] {
        return Err(format!(
            "{by:?}: the calls answered {made:?} and {typed:?}, not waiting"
        ));
    }
    world.peer_mut(FRESH)?.driven.applies = true;
    if matches!(by, Relaunch::Before) {
        world.restart_between(FRESH, true, &|_| Ok(()))?;
        read_text(&mut world, FRESH, &note)?;
        world.settle_within(ROUNDS)?;
    }
    if matches!(by, Relaunch::Cleared { .. }) {
        reset(&mut world, FRESH)?;
        world.settle_within(ROUNDS)?;
    }
    let hers = marked(&shown_text(&world, 0)?, 0, 1).ok_or("the text has no paragraph to mark")?;
    let from = world.peers.first().ok_or("no alice")?.driven.landed;
    retitled(&mut world, 0, &retitle(hers), from)?;
    world.settle_within(ROUNDS)?;
    let waits = shown_text(&world, FRESH)?;
    if !waits.contains("[w0r1]") || waits.contains("[w1r1]") && !matches!(by, Relaunch::Before) {
        return Err(format!(
            "{by:?}: bob's device shows {waits:?} while his keystroke waits"
        ));
    }
    if !matches!(
        by,
        Relaunch::Open
            | Relaunch::Before
            | Relaunch::Cleared {
                maker: Maker::Stays | Maker::Leaves,
                ..
            }
    ) {
        match by {
            Relaunch::Emptied => {
                let bob = world.peers.get(FRESH).ok_or("no fresh device")?;
                bob.driven.unlaid()?;
            }
            Relaunch::Rotated => {
                world.socket.rotate()?;
                world.settle_within(ROUNDS)?;
            }
            _ => {}
        }
        world.restart_between(FRESH, true, &|_| Ok(()))?;
        read_text(&mut world, FRESH, &note)?;
        world.settle_within(ROUNDS)?;
    }
    if leaves {
        world.peer_mut(FRESH)?.driven.drive(vec![
            CoreInput::Gone {
                worker: "tab-1".to_owned(),
            },
            CoreInput::Ended {
                client: "tab".to_owned(),
            },
        ])?;
    }
    super::reseated::unlocked(&mut world, FRESH, 1)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    let mut codes = rejected(&mut world, FRESH)?;
    let mut faults = parted(&world, &deployment, &["alice"]);
    if let Relaunch::Cleared { maker, .. } = by {
        faults.extend(match maker {
            Maker::Stays => {
                let heard = world.peer_mut(FRESH)?.driven.settled(call);
                codes.extend(heard.map(|answer| code_of(&kind_of(&answer))));
                again(&mut world, FRESH, &note)?
            }
            Maker::Leaves | Maker::Reopens if queued == Queued::Same && codes.is_empty() => {
                Vec::new()
            }
            Maker::Leaves | Maker::Reopens => unkept(&mut world, FRESH, &keystroke)?,
        });
        faults.extend(miscounted(
            &deployment,
            &[("[w1r2]".to_owned(), usize::from(queued == Queued::Same))],
        ));
    }
    world.socket.close();
    let (alice, bob) = (deployment.contains("[w0r1]"), deployment.contains("[w1r1]"));
    eprintln!(
        "{}",
        serde_json::json!({ "waited": format!("{by:?}"), "from": landed, "alice": alice, "bob": bob, "rejected": codes, "faults": faults })
    );
    faults.extend(kept_both(by, &deployment, &codes));
    Ok(faults)
}

/// A sealed vault Bob makes on his second device, which waits for its keys: what it answered.
fn vaulted(world: &mut World, landed: Option<i64>) -> Result<String, String> {
    let vault = object(&[
        ("run", Value::String("waited".to_owned())),
        (
            "pay",
            object(&[
                ("owner", Value::String("bob".to_owned())),
                ("salary", Value::Float64(1.0)),
            ]),
        ),
    ]);
    Ok(called(world, FRESH, "vaults:create", &vault, landed)?.1)
}

/// Bob's second device only reads a text; Alice's marks land there and his page moves past the text
/// it first showed, so nothing names that landing. A keystroke typed into that text then waits
/// behind a sealed call, his app closing and opening again or not (fields/base.yaml, Restart).
/// Or he clears his data before her last mark, which lets that landing go too
/// (sync/auth/partitions.yaml, Clear).
fn passed_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (marks, clears, reopens): (u32, bool, bool),
) -> Result<Vec<String>, String> {
    let (mut world, note) = unapproved(pack, program, dir)?;
    world.peer_mut(FRESH)?.driven.applies = true;
    let (shown, stood) = (shown_text(&world, FRESH)?, world.peer(FRESH)?.driven.landed);
    for round in 0..marks {
        if clears && round + 1 == marks {
            reset(&mut world, FRESH)?;
            world.settle_within(ROUNDS)?;
        }
        let hers = ended(&note, &shown_text(&world, 0)?, 0, round);
        let landed = world.peer(0)?.driven.landed;
        retitled(&mut world, 0, &hers, landed)?;
        world.settle_within(ROUNDS)?;
    }
    let stands = world.peer(FRESH)?.driven.landed;
    let made = vaulted(&mut world, stands)?;
    let typed = ended(&note, &shown, 1, 0);
    let (call, waits) = called(&mut world, FRESH, "notes:retitle", &typed, stood)?;
    if [made.as_str(), waits.as_str()] != ["waiting", "waiting"] {
        return Err(format!(
            "the calls answered {made:?} and {waits:?}, not waiting"
        ));
    }
    if reopens {
        world.restart_between(FRESH, true, &|_| Ok(()))?;
        read_text(&mut world, FRESH, &note)?;
        world.settle_within(ROUNDS)?;
    }
    super::reseated::unlocked(&mut world, FRESH, 1)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    let heard = world.peer_mut(FRESH)?.driven.settled(call);
    let heard = heard.map(|answer| code_of(&kind_of(&answer)));
    let kept = rejected(&mut world, FRESH)?;
    let mut faults = if reopens {
        unkept(&mut world, FRESH, &typed)?
    } else {
        again(&mut world, FRESH, &note)?
    };
    world.socket.close();
    let world = format!("{marks} marks landed, clears {clears}, reopens {reopens}");
    eprintln!(
        "{}",
        serde_json::json!({ "passed": world, "named": stood, "stands": stands, "heard": heard, "kept": kept })
    );
    if !reopens && heard.as_deref() != Some("EMBEDDED_REJECTED") {
        faults.push(format!("his keystroke answered {heard:?}"));
    }
    let mut counted: Vec<_> = (0..marks)
        .map(|round| (format!("[w0r{round}]"), 1))
        .collect();
    counted.push(("[w1r0]".to_owned(), 0));
    faults.extend(miscounted(&deployment, &counted));
    Ok(faults
        .into_iter()
        .map(|fault| format!("{world}: {fault}"))
        .collect())
}

fn passed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for marks in [1, 3] {
        for (clears, reopens) in [(false, false), (false, true), (true, false), (true, true)] {
            let dir = dir.join(format!("passed-{marks}-{clears}-{reopens}"));
            faults.extend(passed_by(pack, program, &dir, (marks, clears, reopens))?);
        }
    }
    Ok(faults)
}

/// Bob makes a vault, and his network drops and comes back, so a sealed memo he makes in it waits for
/// his keys. He clears his data or not, which removes the vault's rows, before his keys are answered.
fn removed_by(pack: &str, program: &str, dir: &Path, clears: bool) -> Result<Vec<String>, String> {
    let mut world = super::parked::booted(pack, program, dir)?;
    let (vault, _) = super::parked::seated(&mut world)?;
    let memo = object(&[
        ("vault", vault),
        ("n", Value::Float64(0.0)),
        ("text", Value::String("memo".to_owned())),
    ]);
    let (call, waits) = called(&mut world, 1, "vaults:memo", &memo, None)?;
    if waits != "waiting" {
        return Err(format!("his memo answered {waits:?}, not waiting"));
    }
    if clears {
        reset(&mut world, 1)?;
    }
    world.settle_within(ROUNDS)?;
    let heard = world.peer_mut(1)?.driven.settled(call);
    let heard = heard.map(|answer| kind_of(&answer));
    let memos = world.socket.rows("memos")?.len();
    world.socket.close();
    eprintln!(
        "{}",
        serde_json::json!({ "removed": clears, "heard": heard, "memos": memos })
    );
    let wanted = if clears {
        "EMBEDDED_UNHELD"
    } else {
        "returned"
    };
    let told = heard.as_deref().map(code_of).as_deref() == Some(wanted);
    Ok(if told && memos == usize::from(!clears) {
        Vec::new()
    } else {
        vec![format!(
            "clears {clears}: his memo answered {heard:?}, and the deployment holds {memos} memos"
        )]
    })
}

fn removed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for clears in [false, true] {
        let dir = dir.join(format!("removed-{clears}"));
        faults.extend(removed_by(pack, program, &dir, clears)?);
    }
    Ok(faults)
}

fn behind(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for by in [Relaunch::Open, Relaunch::Before, Relaunch::After] {
        faults.extend(waited_by(pack, program, &dir.join(format!("{by:?}")), by)?);
    }
    Ok(faults)
}

fn emptied(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for by in [Relaunch::Emptied, Relaunch::Rotated] {
        faults.extend(waited_by(pack, program, &dir.join(format!("{by:?}")), by)?);
    }
    Ok(faults)
}

/// The revisions a page of them lists whose `field` is `value`.
fn revisions_of(page: &Value, field: &str, value: &str) -> Vec<Value> {
    page.get("page")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |page| {
            page.iter()
                .filter(|revision| revision.get(field).and_then(Value::as_str) == Some(value))
                .cloned()
                .collect()
        })
}

/// What is wrong with the revision `kept` that keeps the sealed call: its pay is no envelope, its
/// bytes quote the value, or its code is another.
fn quoted(kept: &Value, owner: &str) -> Vec<String> {
    let mut faults = Vec::new();
    let pay = super::oracle::call_of(kept).and_then(|(_, args)| args?.get("pay"));
    if !matches!(pay, Some(Value::Bytes(envelope)) if !envelope.is_empty()) {
        faults.push(format!(
            "the sealed call keeps its pay as {pay:?}, no envelope"
        ));
    }
    if kept.get("subject").and_then(Value::as_str) != Some("row") {
        faults.push("the sealed call is kept beside its row's revision".to_owned());
    }
    let bytes = kept.encode();
    if bytes.windows(owner.len()).any(|at| at == owner.as_bytes()) {
        faults.push("the sealed call's revision holds its value in the clear".to_owned());
    }
    let code = kept.get("code").and_then(Value::as_str);
    if code != Some("EMBEDDED_REJECTED") {
        faults.push(format!(
            "the sealed call keeps its refusal's code as {code:?}"
        ));
    }
    faults
}

/// What is wrong with what `peer`'s ticks and spans say of the sealed call's refusal: one holds a
/// text of `quotes`, which its failure may, or no tick states its code in its message's place.
fn stated(peer: &Peer, quotes: &[&str]) -> Vec<String> {
    let records = || peer.unpushed.iter().chain(&peer.traces);
    let mut faults: Vec<String> = records()
        .filter(|record| quotes.iter().any(|quote| record.contains(quote)))
        .map(|record| format!("a tick or span quotes the sealed call's failure: {record}"))
        .collect();
    if !peer
        .unpushed
        .iter()
        .any(|record| record.contains("message: \"EMBEDDED_REJECTED\""))
    {
        faults.push(format!(
            "no tick states the sealed call's refusal by its code alone: {:?}",
            peer.unpushed
        ));
    }
    faults
}

/// What is wrong with the one rejected revision of the sealed call's row in `history`: `place`, where
/// the call's card stands, is not that row's (docs/spec/mutations/revisions.yaml, Refused).
fn card_place(history: &Value, place: Option<&str>) -> Option<String> {
    let rows = revisions_of(history, "origin", "rejected");
    let places: Vec<_> = rows
        .iter()
        .map(|row| {
            row.get("scope")
                .or_else(|| row.get("rowId"))
                .and_then(Value::as_str)
        })
        .collect();
    (place.is_none() || places != [place])
        .then(|| format!("the sealed call's card stands at {place:?}, its row's at {places:?}"))
}

/// Whether Bob's device keeps the call of revision `kept` in his partition alone.
fn owned(world: &World, kept: &Value, path: &str) -> Result<bool, String> {
    let mutation = kept
        .get("mutationId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let core = &world.peers.get(1).ok_or("no bob")?.driven.core;
    let read = |error: storage::StorageError| error.to_string();
    let own = core
        .called_in(&core.standing(), mutation, path)
        .map_err(read)?;
    let leaked = core.called_signed_out(mutation, path).map_err(read)?;
    Ok(own.is_some() && leaked.is_none())
}

/// Has device `at` report its spans.
fn traced(world: &mut World, at: usize) -> Result<(), String> {
    world.peer_mut(at)?.driven.drive(vec![CoreInput::Observe {
        peers: false,
        keys: false,
        spans: true,
    }])
}

/// The fault of a kept `notes:retitle` call whose arguments hold another text than `typed`.
fn untyped(call: &Value, typed: &str) -> Option<String> {
    let text = super::oracle::call_of(call).and_then(|(_, args)| args?.get("title"));
    (text.and_then(Value::as_str) != Some(typed))
        .then(|| format!("notes:retitle: the call keeps the text {text:?}"))
}

/// Bob, away, types a keystroke and pays a sealed secret; both return. A reset empties his store as
/// he comes back, and the deployment refuses both replays. The faults, none when his device keeps
/// each call as [`REFUSED`] states.
fn refused(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    const OWNER: &str = "quoted-owner-of-the-pay";
    const TYPED_TEXT: &str = "the words only the call holds";
    const RUN: &str = "quoted-run-of-the-refusal";
    let mut world = super::parked::booted(pack, program, dir)?;
    let (vault, secret) = super::laid::vault(&mut world)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    world.socket.write(
        "notes:set",
        &serde_json::json!({ "id": id, "plain": "before" }),
    )?;
    let note = Value::String(id);
    read_text(&mut world, 1, &note)?;
    world.settle_within(ROUNDS)?;
    let landed = world.peers.get(1).ok_or("no bob")?.driven.landed;
    world.network(1, false)?;
    let typed = object(&[
        ("id", note.clone()),
        ("title", Value::String(TYPED_TEXT.to_owned())),
    ]);
    let pay = object(&[
        ("secret", secret.clone()),
        ("vault", vault),
        ("run", Value::String(RUN.to_owned())),
        (
            "pay",
            object(&[
                ("owner", Value::String(OWNER.to_owned())),
                ("salary", Value::Float64(7.0)),
            ]),
        ),
    ]);
    let answers = [
        retitled(&mut world, 1, &typed, landed)?,
        called(&mut world, 1, "vaults:repay", &pay, landed)?.1,
    ];
    if answers != ["returned", "returned"] {
        return Err(format!("the calls answered {answers:?} away, not returned"));
    }
    world
        .socket
        .write("notes:flag", &serde_json::json!({ "run": RUN }))?;
    world.socket.fail(Some("notes:retitle"))?;
    world.socket.rotate()?;
    traced(&mut world, 1)?;
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    let sent = world.socket.rejected()?;
    let calls = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
    let history = world.call(
        1,
        CallKind::Query,
        "vaults:history",
        &object(&[("secret", secret)]),
    )?;
    let cards = calls
        .get("page")
        .and_then(Value::as_array)
        .ok_or("the refused list is no page")?;
    let mut faults = stated(world.peer(1)?, &[OWNER, RUN]);
    // docs/spec/mutations/revisions.yaml, Refused
    if cards.len() != 2 {
        faults.push(format!(
            "the device lists {} cards for two refused calls",
            cards.len()
        ));
    }
    for path in ["notes:retitle", "vaults:repay"] {
        if !sent
            .iter()
            .any(|record| record["path"].as_str() == Some(path))
        {
            return Err(format!(
                "the deployment refused no push of {path}: {sent:?}"
            ));
        }
        let mut kept = cards
            .iter()
            .filter(|card| super::oracle::call_of(card).is_some_and(|(held, _)| held == path));
        let (Some(call), None) = (kept.next(), kept.next()) else {
            faults.push(format!("{path}: not one card shows the call of {cards:?}"));
            continue;
        };
        if !owned(&world, call, path)? {
            faults.push(format!(
                "{path}: the call is not kept in its maker's partition alone"
            ));
        }
        if path == "notes:retitle" {
            faults.extend(untyped(call, TYPED_TEXT));
            continue;
        }
        faults.extend(quoted(call, OWNER));
        let place = call.get("place").and_then(Value::as_str);
        faults.extend(card_place(&history, place));
    }
    world.socket.close();
    Ok(faults)
}

/// One world of the projected watch part.
struct Projection {
    named: &'static str,
    /// Whether Bob's device made the row, or a hosted write did.
    own: bool,
    /// Whether the query's field is collaborative, or plain.
    text: bool,
    /// Whether Bob's device also watches the rows whole.
    listed: bool,
}

/// Bob watches one field of a row through a query that returns its value alone, and hosted writes
/// change it online, away and to nothing. The faults: each write his watch does not show.
fn projections(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for projection in [
        Projection {
            named: "his text",
            own: true,
            text: true,
            listed: false,
        },
        Projection {
            named: "his text, rows watched",
            own: true,
            text: true,
            listed: true,
        },
        Projection {
            named: "hosted text",
            own: false,
            text: true,
            listed: false,
        },
        Projection {
            named: "his plain field",
            own: true,
            text: false,
            listed: false,
        },
        Projection {
            named: "hosted plain field",
            own: false,
            text: false,
            listed: false,
        },
    ] {
        let dir = dir.join(projection.named.replace([' ', ','], "-"));
        let found = projection.run(pack, program, &dir)?;
        faults.extend(
            found
                .into_iter()
                .map(|fault| format!("{}: {fault}", projection.named)),
        );
    }
    Ok(faults)
}

impl Projection {
    fn run(&self, pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
        const SHOWN: u32 = 1;
        let mut world = super::parked::booted(pack, program, dir)?;
        // `titles:labeled` returns the body of the run's control row alone.
        let (name, run) = if self.text {
            ("titles:titled", "v")
        } else {
            ("titles:labeled", "v:ctl")
        };
        watched(
            &mut world,
            SHOWN,
            name,
            &object(&[("run", Value::String("v".to_owned()))]),
        )?;
        world.settle()?;
        let heard = world.peer(1)?.driven.published.as_ref().map_or(0, Vec::len);
        if self.own {
            let seed = object(&[
                ("run", Value::String(run.to_owned())),
                ("n", Value::Float64(1.0)),
                ("title", Value::String("a".to_owned())),
            ]);
            world.call(1, CallKind::Mutation, "titles:seed", &seed)?;
        } else {
            let seed = serde_json::json!({ "run": run, "n": 1, "title": "a" });
            world.socket.write("titles:seed", &seed)?;
        }
        world.settle()?;
        let row = id(&mut world.socket, "titles", 0)?;
        if self.listed {
            watched(&mut world, SHOWN + 1, "titles:list", &object(&[]))?;
        }
        world.settle()?;
        let mut faults = Vec::new();
        // docs/spec/queries/watches.yaml, OwnWrites
        if self.own && self.text {
            let published = world.peer(1)?.driven.published.iter().flatten().skip(heard);
            let shown: Vec<_> = published
                .filter(|publication| publication.subscribers.contains(&SHOWN))
                .map(|publication| match &publication.answer {
                    Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
                    _ => None,
                })
                .collect();
            let made = Some(Value::String("a".to_owned()));
            if shown.is_empty() || shown.iter().any(|text| *text != made) {
                faults.push(format!(
                    "the watch open as he made the row showed {shown:?}"
                ));
            }
        }
        let mut before = 1;
        for (text, away) in [("abQ", false), ("abQR", true), ("", false)] {
            if away {
                world.network(1, false)?;
            }
            if self.text {
                let edit = serde_json::json!({ "id": json(&row), "pos": 0, "remove": before, "text": text });
                world.socket.write("titles:edit", &edit)?;
            } else {
                let note = serde_json::json!({ "id": json(&row), "body": text });
                world.socket.write("titles:annotate", &note)?;
            }
            before = text.len();
            if away {
                world.network(1, true)?;
            }
            world.settle()?;
            let shown = match answer(&world, SHOWN) {
                Some(CoreAnswer::Returned { value }) => {
                    Value::decode(value).map_err(|error| error.to_string())?
                }
                other => return Err(format!("{}: the watch answered {other:?}", self.named)),
            };
            let value = if self.text {
                Some(&shown)
            } else {
                shown.get("label")
            };
            if value.and_then(Value::as_str) != Some(text) {
                let when = if away { "away" } else { "online" };
                faults.push(format!(
                    "the watch shows {value:?} once a hosted write landed {text:?} {when}"
                ));
            }
        }
        world.socket.close();
        Ok(faults)
    }
}

/// The revision watch of the parked part.
const CALLED: u32 = 42;

/// Alice and Bob hold a note's text and land their first marks, and Bob's second lands on her
/// device: the world, the note, the text Alice was shown before Bob's second mark, and the landing
/// her page was handed with it.
fn marked_past(
    pack: &str,
    program: &str,
    dir: &Path,
) -> Result<(World, Value, String, Option<i64>), String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    for (at, by) in [(0, 0), (1, 1)] {
        let text = shown_text(&world, at)?;
        let first = marked(&text, by, 0).ok_or("the text has no paragraph to mark")?;
        let landed = world.peers.get(at).ok_or("no such device")?.driven.landed;
        retitled(&mut world, at, &retitle(first), landed)?;
        world.settle_within(ROUNDS)?;
    }
    let shown = shown_text(&world, 0)?;
    let handed = world.peers.first().ok_or("no alice")?.driven.landed;
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let landed = world.peers.get(1).ok_or("no bob")?.driven.landed;
    retitled(&mut world, 1, &retitle(his), landed)?;
    world.settle_within(ROUNDS)?;
    Ok((world, note, shown, handed))
}

/// Alice and Bob land their first marks and Bob's second lands on her device; her core reopens
/// online and, before it settles, a page attached to it as a client types her mark from the landing
/// she was handed before Bob's, and the page's worker goes before the call runs. The faults, none
/// when the call is refused with no caller left and her device keeps exactly one rejected revision
/// of it, which a fresh read and her live watch of the revisions both show.
fn parked(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note, shown, handed) = marked_past(pack, program, dir)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    world.relaunched(0, true, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    let alice = world.peers.first_mut().ok_or("no alice")?;
    let attach = alice.driven.next_call();
    alice.driven.drive(vec![CoreInput::Attach {
        call: attach,
        worker: "page".to_owned(),
        client: "page".to_owned(),
        generation: 1,
        hosted: false,
        carries: false,
        held: false,
        reset: false,
        landed: None,
        carried: Vec::new(),
    }])?;
    let Some(CoreAnswer::Attached { provider, .. }) = alice.driven.settled(attach) else {
        return Err("the page attached as no provider".to_owned());
    };
    let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
    let call = alice.driven.next_call();
    alice.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand: Stand::Provider { provider },
            landed: handed,
            ..request(CallKind::Mutation, "notes:retitle", &retitle(hers))
        },
    }])?;
    let at_once = alice
        .driven
        .settled(call)
        .map_or_else(|| "waiting".to_owned(), |answer| kind_of(&answer));
    alice.driven.drive(vec![CoreInput::Gone {
        worker: "page".to_owned(),
    }])?;
    let own = alice.provider;
    alice.driven.published = Some(Vec::new());
    alice.driven.drive(vec![CoreInput::Watch {
        watch: CALLED,
        provider: own,
        request: request(CallKind::Query, "vaults:called", &object(&[])),
        hosted: false,
    }])?;
    world.settle_within(ROUNDS)?;
    let codes = rejected(&mut world, 0)?;
    let watched = world
        .peers
        .first()
        .ok_or("no alice")?
        .driven
        .published
        .as_ref()
        .and_then(|published| {
            published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&CALLED))
        })
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .and_then(|called| {
            called
                .get("page")
                .and_then(Value::as_array)
                .map(<[Value]>::len)
        });
    world.socket.close();
    eprintln!(
        "{}",
        serde_json::json!({ "handed": handed, "at once": at_once, "rejected": codes, "watched": watched })
    );
    let mut faults = Vec::new();
    if at_once != "waiting" {
        faults.push(format!(
            "the page's keystroke answered {at_once:?} at once, not parked"
        ));
    }
    if codes != ["EMBEDDED_REJECTED"] {
        faults.push(format!(
            "alice's device keeps the rejected revisions {codes:?}, not one EMBEDDED_REJECTED"
        ));
    }
    if watched != Some(1) {
        faults.push(format!(
            "her live watch of the revisions shows {watched:?} of them, not 1"
        ));
    }
    Ok(faults)
}

/// Alice and Bob read a note's text; Bob goes offline, Alice's mark lands, and Bob types his own
/// mark into the text he was shown, so a record keyed on the seed he took reaches a control that
/// moved past it (fields/log.yaml, Resolved). The faults, none when the deployment and both devices
/// keep both marks.
fn seeded(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    moved(pack, program, dir, Mover::Member)
}

fn outside(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    moved(pack, program, dir, Mover::Outside)
}

/// Who moves the field while Bob is offline: Alice's device, or a plain write of the whole text
/// outside any device.
#[derive(Clone, Copy)]
enum Mover {
    Member,
    Outside,
}

fn moved(pack: &str, program: &str, dir: &Path, mover: Mover) -> Result<Vec<String>, String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let id = id.as_str().ok_or("the create returned no id")?.to_owned();
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let mut outcomes = Vec::new();
    let shown = shown_text(&world, 1)?;
    world.network(1, false)?;
    let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
    match mover {
        Mover::Member => outcomes.push(retitled(&mut world, 0, &retitle(hers), None)?),
        Mover::Outside => {
            world.socket.write(
                "notes:set",
                &serde_json::json!({ "id": json(&note), "plain": hers }),
            )?;
        }
    }
    world.settle_within(ROUNDS)?;
    if !shown_text(&world, 0)?.contains("[w0r1]") {
        return Err("alice's mark never landed before bob's call".to_owned());
    }
    let pushed = world.socket.pushes()?.len();
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let offline = retitled(&mut world, 1, &retitle(his), None)?;
    if offline != "returned" {
        return Err(format!(
            "bob's offline write answered {offline} within its turn"
        ));
    }
    outcomes.push(offline);
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    let frames = sent(&mut world, pushed)?;
    eprintln!(
        "{}",
        serde_json::json!({ "outcomes": outcomes, "last pushes": frames })
    );
    let deployment = deployed(&mut world, &note)?;
    let mut faults = parted(&world, &deployment, &["alice", "bob"]);
    let missing: Vec<&str> = ["[w0r1]", "[w1r1]"]
        .into_iter()
        .filter(|mark| !deployment.contains(mark))
        .collect();
    if !missing.is_empty() {
        faults.push(format!(
            "the deployment's text lacks {missing:?} (the calls answered {outcomes:?} at once): {deployment:?}"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// Why no open query of Bob's returns the row once he is back online.
#[derive(Clone, Copy, Debug)]
enum Unshown {
    /// He dropped the query's watch before he went.
    Closed,
    /// He dropped it, and a query he kept returns the row with another value for its text, so it
    /// hands no capability of the field.
    Redacted,
    /// The row left the query while he was away.
    Left,
    /// He dropped it, and the query throws once he is back.
    Threw,
    /// He dropped it, and the capability he held was refused.
    Refused,
    /// The row left the query while he was away, and the capability he held was refused.
    Ungranted,
    /// The row left the query while he was away, and the deployment refuses the capability he holds.
    Revoked,
}

impl Unshown {
    /// Whether the row leaves the run his query reads while he is away.
    const fn leaves(self) -> bool {
        matches!(
            self,
            Self::Left | Self::Threw | Self::Ungranted | Self::Revoked
        )
    }

    /// Whether his query is the one he read the row by, open throughout.
    const fn open(self) -> bool {
        matches!(self, Self::Left | Self::Ungranted | Self::Revoked)
    }
}

/// How Bob comes back.
#[derive(Clone, Copy, Debug)]
enum Back {
    /// His core open throughout.
    Open,
    /// His core ended and opened again after so many frames.
    Reopened(usize),
    /// His app opening another query before the last one is answered, so one is always unanswered.
    Unrelated,
    /// His app opening two queries, then closing the second and opening it again unanswered, the row
    /// left, so no page is asked again for it.
    Swapped,
    /// Having paged another list while away, its first page then as named.
    Paged(First),
    /// His app opening a query that returns the row while his device is owed another's answer.
    Later(Later),
    /// His core open throughout, a page beside it having been read again: its last answer named a
    /// row it had let go of by its fingerprint alone (sync/pages.yaml, Known).
    Reread,
}

/// When [`Back::Later`]'s query opens and is answered beside the wait of Bob's write, which begins
/// once his device knows its capability lost: at his return where it was dropped, at the text's
/// answer where the deployment answers it `renew` or refuses it (sync/driver.yaml, Follow).
#[derive(Clone, Copy, Debug)]
enum Later {
    /// Opened before the wait began, so what the wait is owed includes it.
    Owed,
    /// Opened since, and answered while the wait is still owed the last page of a list he paged
    /// offline, each page of which opens once the one before it lands.
    Early,
    /// Opened since, and answered in one transition with the last answer the wait was owed.
    Together,
    /// Opened since, and answered after every answer the wait was owed.
    Behind,
}

/// What became of the first page of a list Bob paged offline, its second still open.
#[derive(Clone, Copy, Debug)]
enum First {
    /// Open throughout.
    Kept,
    /// Closed before he came back.
    Closed,
    /// Open, its query refused once he is back.
    Failed,
    /// Open, the list left with one row while he was away, so its page ends the list.
    Short,
    /// Open, its query answering no whole row, so the page's end names none.
    Projected,
}

/// The run Bob pages offline, and its rows.
const SCROLLED: (&str, usize) = ("paged", 4);
/// The first of the watches of [`SCROLLED`]'s rows, each its own.
const WHOLE: u32 = TYPED + 200;
/// The watches of [`SCROLLED`]: its first page and its second.
const PAGES: [u32; 2] = [TYPED + 100, TYPED + 101];

/// The watches of [`SCROLLED`] once its reader starts it again.
const AGAIN: [u32; 2] = [TYPED + 104, TYPED + 105];

/// The first of the watches of [`SCROLLED`] read a row a page.
const STRUNG: u32 = TYPED + 110;

/// The watch and the run of the page [`Back::Reread`] reads again.
const REREAD: (u32, &str) = (TYPED + 103, "reread");

/// The queries [`Back::Unrelated`] opens.
const OPENED: u32 = 60;

/// [`UNSHOWN_RED`] for each way the row goes unshown, its text started by Alice's first mark or
/// still its seed, and Bob's core open throughout, his app opening queries all the while, or his
/// core ended and opened again after each frame of his return, up to its rest: so once his page
/// landed without the row and before his write was refused, the store a device of an earlier
/// version stands stuck on.
fn unshown(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for started in [false, true] {
        for by in [
            Unshown::Closed,
            Unshown::Redacted,
            Unshown::Left,
            Unshown::Threw,
            Unshown::Refused,
            Unshown::Ungranted,
            Unshown::Revoked,
        ] {
            let mut back = Some(match by {
                Unshown::Left => Back::Swapped,
                _ => Back::Unrelated,
            });
            while let Some(how) = back {
                let named = format!("{by:?}, started {started}, {how:?}");
                let (found, rested) = apart(dir, "unshown", |dir| {
                    unshown_by(pack, program, dir, by, (started, how))
                })
                .map_err(|error| format!("{named}: {error}"))?;
                faults.extend(found.into_iter().map(|fault| format!("{named}: {fault}")));
                back = match how {
                    Back::Swapped => Some(Back::Unrelated),
                    Back::Unrelated => Some(Back::Paged(First::Kept)),
                    Back::Paged(First::Kept) => Some(Back::Paged(First::Failed)),
                    Back::Paged(_) if by.open() => Some(Back::Later(match by {
                        Unshown::Ungranted => Later::Early,
                        _ => Later::Owed,
                    })),
                    Back::Later(Later::Owed) => Some(Back::Later(Later::Early)),
                    Back::Later(Later::Early) => Some(Back::Later(Later::Together)),
                    Back::Later(Later::Together) => Some(Back::Later(Later::Behind)),
                    Back::Paged(_) | Back::Later(Later::Behind) => Some(Back::Reread),
                    Back::Reread => Some(Back::Open),
                    Back::Open => Some(Back::Reopened(1)),
                    Back::Reopened(frames) => (!rested).then_some(Back::Reopened(frames + 1)),
                };
            }
        }
    }
    Ok(faults)
}

/// What the first page of [`CONTINUED_RED`] was opened as, landed before Bob goes offline.
#[derive(Clone, Copy, Debug)]
enum Continued {
    /// Online, its answer withholding every row, so its end names a row the page does not hold.
    Withheld,
    /// Offline, landing at the row its offline run ended at.
    Offline,
    /// Asked to end at the row an offline run of the page before it ended at.
    Asked,
    /// As [`Self::Offline`], a row of it written while he was away, so it answers again as he comes
    /// back a second time.
    Again,
}

/// The faults of [`CONTINUED_RED`].
fn continued(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for by in [
        Continued::Withheld,
        Continued::Offline,
        Continued::Asked,
        Continued::Again,
    ] {
        for relaunches in [false, true] {
            for name in ["notes:rows", "notes:titled"] {
                let found = apart(dir, "continued", |dir| {
                    continued_by(pack, program, dir, (by, name), relaunches)
                })?;
                faults.extend(
                    found
                        .into_iter()
                        .map(|fault| format!("{by:?} {name}, relaunched {relaunches}: {fault}")),
                );
            }
        }
    }
    Ok(faults)
}

fn continued_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (by, name): (Continued, &str),
    relaunches: bool,
) -> Result<Vec<String>, String> {
    // A relaunch reads the first page with no pin, so its end is the deployment's own cursor.
    let restarts = name == "notes:titled"
        && match by {
            Continued::Withheld => false,
            Continued::Offline | Continued::Again => !relaunches,
            Continued::Asked => true,
        };
    let (mut world, _) = noted(program, pack, dir, ("shown", false))?;
    let ids = listed_run(&mut world)?;
    let half = SCROLLED.1 / 2;
    let first = paging(half, Value::Null);
    if !matches!(by, Continued::Withheld) {
        world.network(1, false)?;
    }
    watched(&mut world, PAGES[0], name, &first)?;
    world.settle_within(ROUNDS)?;
    let mut shown = PAGES[0];
    let mut read = first;
    if matches!(by, Continued::Asked) {
        let (_, end) = page_of(&world, shown).ok_or("bob's first page answered nothing")?;
        read = asking(half, Value::Null, Some(end));
        shown = PAGES[0] + 2;
        watched(&mut world, shown, name, &read)?;
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.driven
            .drive(vec![CoreInput::Unwatch { watch: PAGES[0] }])?;
    }
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    world.network(1, false)?;
    if relaunches {
        world.restart_between(1, false, &|_| Ok(()))?;
        watched(&mut world, shown, name, &read)?;
        world.settle_within(ROUNDS)?;
    }
    if matches!(by, Continued::Again) {
        world.socket.write(
            "notes:set",
            &serde_json::json!({ "id": ids.first(), "plain": "written away" }),
        )?;
        world.network(1, true)?;
        world.settle_within(ROUNDS)?;
        world.network(1, false)?;
    }
    let (_, end) = page_of(&world, shown).ok_or("bob's first page answered nothing")?;
    watched(&mut world, PAGES[1], name, &paging(half, end))?;
    world.settle_within(ROUNDS)?;
    if page_of(&world, PAGES[1]).map(|(rows, _)| rows) != Some(half) {
        return Err("bob's second page did not answer offline".to_owned());
    }
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    let last = ids.last().ok_or("the run holds no rows")?;
    world.socket.write(
        "notes:set",
        &serde_json::json!({ "id": last, "plain": "written since" }),
    )?;
    world.settle_within(ROUNDS)?;
    let mut faults = Vec::new();
    let mut text = last_text(&world, PAGES[1])?;
    let refused = text
        .as_deref()
        .is_some_and(|text| text.contains("InvalidCursor"));
    if refused != restarts {
        faults.push(format!("the second page was refused {refused}"));
    }
    if refused {
        // The reader's list starts again, as Convex's hook starts one again on this text.
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.driven.drive(vec![
            CoreInput::Unwatch { watch: shown },
            CoreInput::Unwatch { watch: PAGES[1] },
        ])?;
        watched(&mut world, AGAIN[0], name, &paging(half, Value::Null))?;
        world.settle_within(ROUNDS)?;
        let (_, end) = page_of(&world, AGAIN[0]).ok_or("the list started again shows nothing")?;
        watched(&mut world, AGAIN[1], name, &paging(half, end))?;
        world.settle_within(ROUNDS)?;
        text = last_text(&world, AGAIN[1])?;
    }
    if text.as_deref() != Some("written since") {
        faults.push(format!("the second page shows {text:?}"));
    }
    world.socket.close();
    Ok(faults)
}

/// The plain text of the last row Bob's page shows, or what refused it.
fn last_text(world: &World, watch: u32) -> Result<Option<String>, String> {
    Ok(match answer(world, watch) {
        Some(CoreAnswer::Returned { value }) => Value::decode(value)
            .map_err(|error| error.to_string())?
            .get("page")
            .and_then(Value::as_array)
            .and_then(|page| page.last()?.get("plain")?.as_str().map(str::to_owned)),
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
            Some(format!("refused: {}", failure.message))
        }
        _ => None,
    })
}

/// The faults of [`RELAUNCHED_RED`]: Bob's note, which no page of his ever returns, typed into
/// before each of two relaunches.
fn relaunched(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, _) = noted(program, pack, dir, ("shown", false))?;
    world.network(1, false)?;
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    let call = bob.driven.next_call();
    let made = CallRequest {
        stand: Stand::Provider {
            provider: bob.provider,
        },
        ..request(CallKind::Mutation, "notes:create", &object(&[]))
    };
    bob.driven.drive(vec![CoreInput::Call {
        call,
        request: made,
    }])?;
    let Some(CoreAnswer::Returned { value }) = bob.driven.settled(call) else {
        return Err("bob's create returned no id".to_owned());
    };
    let note = Value::decode(&value).map_err(|error| error.to_string())?;
    let mut text = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    for round in [1, 2] {
        world.network(1, false)?;
        read_text(&mut world, 1, &note)?;
        world.settle_within(ROUNDS)?;
        if round == 2 {
            text = shown_text(&world, 1)?;
        }
        let typed = marked(&text, 1, round).ok_or("the text has no paragraph to mark")?;
        retitled(&mut world, 1, &titled(&note, typed), None)?;
        world.restart_between(1, false, &|_| Ok(()))?;
        world.network(1, true)?;
        world.settle_within(ROUNDS)?;
    }
    let rows = world.socket.rows("notes")?;
    let texts: Vec<&str> = rows
        .iter()
        .filter_map(|row| row["plain"].as_str())
        .collect();
    let mut faults: Vec<String> = ["[w1r1]", "[w1r2]"]
        .into_iter()
        .filter(|mark| !texts.iter().any(|text| text.contains(mark)))
        .map(|mark| format!("the deployment holds no {mark}"))
        .collect();
    let refused = refusals(&mut world, 1, &note)?.len();
    if refused != 0 {
        faults.push(format!(
            "bob's device keeps {refused} rejected revisions of a note he alone wrote"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// The version the deployment's row names of the note's plain text.
fn versioned(world: &mut World, note: &Value) -> Result<serde_json::Value, String> {
    let id = json(note).ok_or("the note's id is no JSON")?;
    world
        .socket
        .rows("notes")?
        .into_iter()
        .find(|row| row["_id"] == id)
        .map(|row| row["embedded"]["versions"]["plain"].clone())
        .ok_or_else(|| "the deployment holds no such note".to_owned())
}

/// The faults of [`UNWRITTEN_RED`]: Alice's keystroke, written by her device's run of
/// `notes:retitleOpen` and left out by the deployment's, whose fold's page answer reaches her before
/// her push's answer does.
fn unwritten(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", true))?;
    world.network(0, false)?;
    world.socket.write(
        "notes:rerun",
        &serde_json::json!({ "id": json(&note), "run": "locked" }),
    )?;
    let typed = marked(&shown_text(&world, 0)?, 0, 1).ok_or("the text has no paragraph to mark")?;
    let offline = called(
        &mut world,
        0,
        "notes:retitleOpen",
        &titled(&note, typed),
        None,
    )?
    .1;
    if offline != "returned" {
        return Err(format!(
            "alice's offline write answered {offline} within its turn"
        ));
    }
    let pushed = world.socket.pushes()?.len();
    let before = versioned(&mut world, &note)?;
    let followed = world.socket.pulls("follow")?;
    world.late = Some((0, "push", Vec::new()));
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
    if kept.is_empty() {
        return Err("no answer of alice's push was held behind its page answer".to_owned());
    }
    if versioned(&mut world, &note)? == before {
        return Err(
            "the deployment's run of alice's call issued no version of the text".to_owned(),
        );
    }
    let ahead = shown_text(&world, 0)?.contains("[w0r1]");
    world
        .peers
        .get_mut(0)
        .ok_or("no alice")?
        .withheld
        .extend(kept);
    world.settle_within(ROUNDS)?;
    eprintln!(
        "{}",
        serde_json::json!({ "shown before the push's answer": ahead, "pushes": sent(&mut world, pushed)? })
    );
    let deployment = deployed(&mut world, &note)?;
    if deployment.contains("[w0r1]") {
        return Err(format!(
            "the deployment's run wrote the text it was to leave: {deployment:?}"
        ));
    }
    let mut faults = parted(&world, &deployment, &["alice"]);
    if world.socket.pulls("follow")?["runs"] == followed["runs"] {
        faults.push(
            "alice's device read nothing of the fold that left her keystroke out: it took the \
             page answer's version for her record's landing"
                .to_owned(),
        );
    }
    world.socket.close();
    Ok(faults)
}

/// The faults of [`FROZEN_RED`]: Alice, online, types each keystroke from the text her watch last
/// published and names the landing her client was last handed, as a page that writes its query's
/// answer does; no answer of the deployment is delivered until she typed all three.
fn frozen(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", false))?;
    let mut faults = Vec::new();
    for round in 1..=3 {
        let typed =
            marked(&shown_text(&world, 0)?, 0, round).ok_or("the text has no paragraph to mark")?;
        let landed = world.peer(0)?.driven.landed;
        let answered = retitled(&mut world, 0, &titled(&note, typed), landed)?;
        if answered != "returned" && answered != "waiting" {
            return Err(format!("alice's keystroke {round} answered {answered}"));
        }
        if !shown_text(&world, 0)?.contains(&format!("[w0r{round}]")) {
            faults.push(format!(
                "alice's watch does not show her keystroke {round} once it was typed, the \
                 deployment having answered nothing since her first"
            ));
        }
    }
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    for round in 1..=3 {
        if !deployment.contains(&format!("[w0r{round}]")) {
            faults.push(format!(
                "the deployment's text lacks alice's keystroke {round}: {deployment:?}"
            ));
        }
    }
    faults.extend(parted(&world, &deployment, &["alice"]));
    world.socket.close();
    Ok(faults)
}

/// The faults of [`CORRECTED_RED`]: Alice's keystroke, written as typed by her device's run of
/// `notes:retitleLoud` and in other letters of the same length by the deployment's, whose fold's
/// page answer reaches her before her push's answer does.
fn corrected(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", true))?;
    world.network(0, false)?;
    world.socket.write(
        "notes:rerun",
        &serde_json::json!({ "id": json(&note), "run": "loud" }),
    )?;
    let typed = marked(&shown_text(&world, 0)?, 0, 1).ok_or("the text has no paragraph to mark")?;
    let offline = called(
        &mut world,
        0,
        "notes:retitleLoud",
        &titled(&note, typed),
        None,
    )?
    .1;
    if offline != "returned" {
        return Err(format!(
            "alice's offline write answered {offline} within its turn"
        ));
    }
    let followed = world.socket.pulls("follow")?;
    world.late = Some((0, "push", Vec::new()));
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
    if kept.is_empty() {
        return Err("no answer of alice's push was held behind its page answer".to_owned());
    }
    world
        .peers
        .get_mut(0)
        .ok_or("no alice")?
        .withheld
        .extend(kept);
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    if !deployment.contains("[W0R1]") {
        return Err(format!(
            "the deployment's run wrote the text as typed: {deployment:?}"
        ));
    }
    let mut faults = parted(&world, &deployment, &["alice"]);
    if world.socket.pulls("follow")?["runs"] == followed["runs"] {
        faults.push(
            "alice's device read nothing of the fold that wrote other letters than hers: it took \
             the page answer's version for her record's landing"
                .to_owned(),
        );
    }
    world.socket.close();
    Ok(faults)
}

/// The faults of [`UNWATCHED_RED`]: Alice's keystroke, typed offline into a text she watches, whose
/// watch she drops before she is back, so no page answer of its fold is ever handed her.
fn unwatched(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", true))?;
    world.network(0, false)?;
    let typed = marked(&shown_text(&world, 0)?, 0, 1).ok_or("the text has no paragraph to mark")?;
    let offline = retitled(&mut world, 0, &titled(&note, typed), None)?;
    if offline != "returned" {
        return Err(format!(
            "alice's offline write answered {offline} within its turn"
        ));
    }
    let alice = world.peers.get_mut(0).ok_or("no alice")?;
    alice
        .driven
        .drive(vec![CoreInput::Unwatch { watch: TYPED }])?;
    let pushed = world.socket.pushes()?.len();
    let followed = world.socket.pulls("follow")?["runs"].as_u64();
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    if !deployed(&mut world, &note)?.contains("[w0r1]") {
        return Err("the deployment never ran alice's push".to_owned());
    }
    let read = world.socket.pulls("follow")?["runs"]
        .as_u64()
        .zip(followed)
        .map(|(now, before)| now - before);
    let follows = world.peers.first().ok_or("no alice")?.driven.core.follows();
    eprintln!(
        "{}",
        serde_json::json!({ "reads of the fold": read, "follows kept": follows, "pushes": sent(&mut world, pushed)? })
    );
    let mut faults = Vec::new();
    if read != Some(1) {
        faults.push(format!(
            "alice's device read the fold of her keystroke {read:?} times once no page listed its row, where it reads it once"
        ));
    }
    world.socket.close();
    Ok(faults)
}

/// When Bob's core, in [`DEPARTED_RED`], ends and opens again.
#[derive(Clone, Copy, Debug)]
enum Ended {
    Never,
    Offline,
    /// After so many frames of his return.
    After(usize),
}

/// The faults of [`DEPARTED_RED`]: Bob's write of a text only the capability he left with covers.
fn departed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for started in [false, true] {
        for by in [Unshown::Closed, Unshown::Left] {
            for write in ["notes:retitle", "notes:set"] {
                let mut ended = Some(Ended::Never);
                while let Some(when) = ended {
                    let named = format!("{by:?}, {write}, started {started}, {when:?}");
                    let (found, rested) = apart(dir, "departed", |dir| {
                        departed_by(pack, program, dir, (by, write), (started, when))
                    })
                    .map_err(|error| format!("{named}: {error}"))?;
                    faults.extend(found.into_iter().map(|fault| format!("{named}: {fault}")));
                    ended = match when {
                        Ended::Never => Some(Ended::Offline),
                        Ended::Offline => Some(Ended::After(1)),
                        Ended::After(ROUNDS) if !rested => {
                            faults.push(format!("{named}: bob's return never rests"));
                            None
                        }
                        Ended::After(frames) => (!rested).then_some(Ended::After(frames + 1)),
                    };
                }
            }
        }
    }
    Ok(faults)
}

/// One world of [`departed`]: its faults, and whether Bob rested before his core was opened again.
fn departed_by(
    pack: &str,
    program: &str,
    dir: &Path,
    (by, write): (Unshown, &str),
    (started, ended): (bool, Ended),
) -> Result<(Vec<String>, bool), String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", started))?;
    let run = object(&[("run", Value::String("shown".to_owned()))]);
    watched(&mut world, TYPED, "notes:first", &run)?;
    world.settle_within(ROUNDS)?;
    let shown = shown_text(&world, 1)?;
    if !by.open() {
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.driven
            .drive(vec![CoreInput::Unwatch { watch: TYPED }])?;
        world.settle_within(ROUNDS)?;
    }
    world.network(1, false)?;
    let away = object(&[
        ("id", note.clone()),
        ("run", Value::String("left".to_owned())),
    ]);
    world.call(0, CallKind::Mutation, "notes:rerun", &away)?;
    world.settle_within(ROUNDS)?;
    let listed = world.loaded(0, CallKind::Query, "notes:first", &run)?;
    if listed != Some(Value::Null) {
        return Err(format!(
            "notes:first still answers {listed:?} once the row left it"
        ));
    }
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let args = match write {
        "notes:set" => object(&[("id", note.clone()), ("plain", Value::String(his.clone()))]),
        _ => titled(&note, his.clone()),
    };
    let (_, offline) = called(&mut world, 1, write, &args, None)?;
    if offline != "returned" {
        return Err(format!(
            "bob's offline write answered {offline} within its turn"
        ));
    }
    let notes = world.socket.rows("notes")?.len();
    let mut rested = false;
    match ended {
        Ended::Never => {}
        Ended::Offline => world.restart_between(1, false, &|_| Ok(()))?,
        Ended::After(frames) => {
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            bob.online = true;
            bob.driven
                .drive(vec![CoreInput::Network { online: true }])?;
            for _ in 0..frames {
                if !stepped(&mut world, 1)? {
                    rested = true;
                    break;
                }
            }
            world.restart_between(1, true, &|_| Ok(()))?;
        }
    }
    if !matches!(ended, Ended::After(_)) {
        world.network(1, true)?;
    }
    world.settle_within(ROUNDS)?;
    world.call(1, CallKind::Mutation, "notes:create", &object(&[]))?;
    world.settle_within(ROUNDS)?;
    let rows = world.socket.rows("notes")?;
    let made = rows.len() - notes;
    let id = json(&note).ok_or("the note's id is no JSON")?;
    let row = rows.iter().find(|row| row["_id"] == id);
    let row = row.ok_or("the deployment holds no note")?;
    let mut faults = Vec::new();
    if made != 1 {
        faults.push(format!(
            "the deployment holds {made} of the 1 note bob made next"
        ));
    }
    if row["run"] != "left" || row["plain"] != his {
        faults.push(format!(
            "the deployment holds {:?} in run {}, not {his:?} in \"left\"",
            row["plain"], row["run"]
        ));
    }
    let refused = refusals(&mut world, 1, &note)?.len();
    if refused != 0 {
        faults.push(format!(
            "bob's device keeps {refused} rejected revisions of the note"
        ));
    }
    world.socket.close();
    Ok((faults, rested))
}

/// What Alice's device ends with once `notes:wholeOpen` answers her no more: how often it read the
/// fold of the keystroke she typed offline, the codes of the revisions it keeps rejected, whether
/// her watch's last answer is null, and the follows it keeps.
#[derive(Debug, PartialEq, Eq)]
struct Excluded {
    reads: Option<u64>,
    rejected: Vec<String>,
    gone: bool,
    follows: usize,
}

/// [`Excluded`] of one world: Alice's text at the version she was handed (`matched` false), or
/// landed with no read at the version a keystroke of hers issued, its page answer handed before
/// its push's (`matched`); then a keystroke typed offline, the note closed to her outside, and
/// her return.
fn excluded_at(pack: &str, program: &str, dir: &Path, matched: bool) -> Result<Excluded, String> {
    let (mut world, note) = noted_by(program, pack, dir, ("shown", true), "notes:wholeOpen")?;
    let mut round = 1;
    if matched {
        let typed =
            marked(&shown_text(&world, 0)?, 0, round).ok_or("the text has no paragraph to mark")?;
        let followed = world.socket.pulls("follow")?["runs"].clone();
        world.late = Some((0, "push", Vec::new()));
        let online = retitled(&mut world, 0, &titled(&note, typed), None)?;
        if online != "returned" {
            return Err(format!("alice's write answered {online} within its turn"));
        }
        world.settle_within(ROUNDS)?;
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        if kept.is_empty() {
            return Err("no answer of alice's push was held behind its page answer".to_owned());
        }
        world
            .peers
            .get_mut(0)
            .ok_or("no alice")?
            .withheld
            .extend(kept);
        world.settle_within(ROUNDS)?;
        if world.socket.pulls("follow")?["runs"] != followed {
            return Err(
                "alice's device read the fold of a keystroke it was to land unread".to_owned(),
            );
        }
        round += 1;
    }
    world.network(0, false)?;
    let typed =
        marked(&shown_text(&world, 0)?, 0, round).ok_or("the text has no paragraph to mark")?;
    let offline = retitled(&mut world, 0, &titled(&note, typed), None)?;
    if offline != "returned" {
        return Err(format!(
            "alice's offline write answered {offline} within its turn"
        ));
    }
    world.socket.write(
        "notes:rerun",
        &serde_json::json!({ "id": json(&note), "run": "closed" }),
    )?;
    let followed = world.socket.pulls("follow")?["runs"].as_u64();
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    let deployment = deployed(&mut world, &note)?;
    if !deployment.contains(&format!("[w0r{round}]")) {
        return Err(format!(
            "the deployment never ran alice's push: {deployment:?}"
        ));
    }
    let reads = world.socket.pulls("follow")?["runs"]
        .as_u64()
        .zip(followed)
        .map(|(now, before)| now - before);
    let alice = world.peers.first().ok_or("no alice")?;
    let latest = alice
        .driven
        .published
        .as_ref()
        .and_then(|published| {
            published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&TYPED))
        })
        .and_then(|publication| publication.answer.as_ref());
    let gone = matches!(latest, Some(CoreAnswer::Returned { value })
        if matches!(Value::decode(value), Ok(Value::Null)));
    let follows = alice.driven.core.follows();
    let rejected = rejected(&mut world, 0)?;
    world.socket.close();
    Ok(Excluded {
        reads,
        rejected,
        gone,
        follows,
    })
}

/// The faults of [`EXCLUDED_RED`]: what Alice's device ends with from the version her keystroke
/// issued, beside the same from the version she was handed.
fn excluded(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let handed = excluded_at(pack, program, &dir.join("handed"), false)?;
    let issued = excluded_at(pack, program, &dir.join("issued"), true)?;
    eprintln!(
        "{}",
        serde_json::json!({ "from the version handed": format!("{handed:?}"), "from the version issued": format!("{issued:?}") })
    );
    let mut faults = Vec::new();
    for (from, ended) in [("handed", &handed), ("her keystroke issued", &issued)] {
        if !ended.gone {
            faults.push(format!(
                "from the version {from}: alice's watch still answers the note closed to her"
            ));
        }
        if ended.reads != Some(1) {
            faults.push(format!(
                "from the version {from}: alice's device read the fold of her keystroke {:?} times, where it reads it once",
                ended.reads
            ));
        }
        if !ended.rejected.is_empty() {
            faults.push(format!(
                "from the version {from}: alice's device keeps the keystroke the deployment kept as rejected {:?}",
                ended.rejected
            ));
        }
    }
    if handed != issued {
        faults.push(format!(
            "alice's device ends {issued:?} from the version her keystroke issued, and {handed:?} from the version she was handed"
        ));
    }
    Ok(faults)
}

/// The faults of [`ISSUED_RED`]: the versions the deployment drew at random, and the reads Alice's
/// device made, over her keystrokes in a text after a write of another row, so her record's counter
/// is past the text's own.
fn issued(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let (mut world, note) = noted(program, pack, dir, ("shown", true))?;
    world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    world.settle_within(ROUNDS)?;
    let drawn = world.socket.drawn()?;
    let followed = world.socket.pulls("follow")?["runs"].clone();
    for round in 1..=6 {
        let typed =
            marked(&shown_text(&world, 0)?, 0, round).ok_or("the text has no paragraph to mark")?;
        let answered = retitled(&mut world, 0, &titled(&note, typed), None)?;
        if answered != "returned" {
            return Err(format!("alice's keystroke {round} answered {answered}"));
        }
        world.settle_within(ROUNDS)?;
        if !deployed(&mut world, &note)?.contains(&format!("[w0r{round}]")) {
            return Err(format!(
                "the deployment never ran alice's keystroke {round}"
            ));
        }
    }
    let random = world.socket.drawn()? - drawn;
    let read = world.socket.pulls("follow")?["runs"].clone();
    eprintln!(
        "{}",
        serde_json::json!({ "versions drawn at random": random, "reads of the text before": followed, "after": read })
    );
    world.socket.close();
    let mut faults = Vec::new();
    if random != 0 {
        faults.push(format!(
            "the deployment drew {random} versions of the text at random over alice's six keystrokes, where it issues each from her record"
        ));
    }
    if read != followed {
        faults.push(format!(
            "alice's device read its own folds back: {followed} reads of the text before her keystrokes, {read} after"
        ));
    }
    Ok(faults)
}

/// The faults of [`TOGETHER_RED`]: over a text of one chunk, then over one whose marked paragraphs
/// lie in chunks apart, the push carrying a keystroke at its end, one at its start and one at its
/// end again.
fn together(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = together_in(pack, program, &dir.join("one"), 16, [0, 0, 0])?;
    faults.extend(
        together_in(pack, program, &dir.join("apart"), 200, [1, 0, 1])?
            .into_iter()
            .map(|fault| format!("in a text of chunks apart, {fault}")),
    );
    Ok(faults)
}

/// The versions the deployment drew at random, the keystrokes it lacks and the reads Alice's
/// device made, over three keystrokes of hers one push carried, each in the paragraph `by` names,
/// in a note of paragraphs `words` long.
fn together_in(
    pack: &str,
    program: &str,
    dir: &Path,
    words: usize,
    by: [usize; 3],
) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let (mut world, note) = noted_of(program, pack, dir, ("shown", true), ("notes:whole", words))?;
    let typed = marked(&shown_text(&world, 0)?, 0, 1).ok_or("the text has no paragraph to mark")?;
    let answered = retitled(&mut world, 0, &titled(&note, typed), None)?;
    if answered != "returned" {
        return Err(format!("alice's first keystroke answered {answered}"));
    }
    world.settle_within(ROUNDS)?;
    let drawn = world.socket.drawn()?;
    let followed = world.socket.pulls("follow")?["runs"].clone();
    world.network(0, false)?;
    for (round, by) in (2..).zip(by) {
        let typed = marked(&shown_text(&world, 0)?, by, round)
            .ok_or("the text has no paragraph to mark")?;
        let answered = retitled(&mut world, 0, &titled(&note, typed), None)?;
        if answered != "returned" {
            return Err(format!(
                "alice's offline keystroke {round} answered {answered}"
            ));
        }
    }
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    let random = world.socket.drawn()? - drawn;
    let read = world.socket.pulls("follow")?["runs"].clone();
    eprintln!(
        "{}",
        serde_json::json!({ "words": words, "versions drawn at random": random, "reads of the text before": followed, "after": read })
    );
    let deployment = deployed(&mut world, &note)?;
    world.socket.close();
    let mut faults = Vec::new();
    for (round, by) in (2..).zip(by) {
        if !deployment.contains(&format!("[w{by}r{round}]")) {
            faults.push(format!(
                "the deployment's text lacks alice's keystroke {round}"
            ));
        }
    }
    if random != 0 {
        faults.push(format!(
            "the deployment drew {random} versions of the text at random over the push carrying alice's three keystrokes, where it issues the fold's from her records"
        ));
    }
    if read != followed {
        faults.push(format!(
            "alice's device read its own fold back: {followed} reads of the text before her keystrokes, {read} after"
        ));
    }
    Ok(faults)
}

/// The faults of [`UNANCHORED_RED`]: Bob's write whose row he dropped, and whose row left, beside a
/// second page he opened offline that no first page stands before once he is back.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a `Part`; a world that stalls is a fault here, so the gate names its case"
)]
fn unanchored(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for by in [Unshown::Closed, Unshown::Left] {
        for first in [First::Closed, First::Short, First::Projected] {
            let found = apart(dir, "unanchored", |dir| {
                unshown_by(pack, program, dir, by, (false, Back::Paged(first)))
            })
            .map_or_else(|error| vec![error], |(found, _)| found);
            faults.extend(
                found
                    .into_iter()
                    .map(|fault| format!("{by:?}, {first:?}: {fault}")),
            );
        }
    }
    Ok(faults)
}

/// A world of Alice and Bob over one note of four paragraphs in `run`, which Alice reads and, if
/// `started`, has typed a first mark into.
fn noted(
    program: &str,
    pack: &str,
    dir: &Path,
    seeded: (&str, bool),
) -> Result<(World, Value), String> {
    noted_by(program, pack, dir, seeded, "notes:whole")
}

/// [`noted`], Alice watching the note by the query `name`.
fn noted_by(
    program: &str,
    pack: &str,
    dir: &Path,
    seeded: (&str, bool),
    name: &str,
) -> Result<(World, Value), String> {
    noted_of(program, pack, dir, seeded, (name, 16))
}

/// [`noted_by`], each of the note's four paragraphs `words` times "lorem ipsum": 16 keep the text
/// in one chunk, and 200 put its second and fourth paragraphs in chunks apart.
fn noted_of(
    program: &str,
    pack: &str,
    dir: &Path,
    (run, started): (&str, bool),
    (name, words): (&str, usize),
) -> Result<(World, Value), String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = world.socket.write("notes:create", &serde_json::json!({}))?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(words).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world.socket.write(
        "notes:setRun",
        &serde_json::json!({ "id": id, "plain": seed, "run": run }),
    )?;
    let note = Value::String(id.as_str().ok_or("the create returned no id")?.to_owned());
    read_as(&mut world, 0, &note, name)?;
    world.settle_within(ROUNDS)?;
    if started {
        let first = marked(&shown_text(&world, 0)?, 0, 0).ok_or("no paragraph to mark")?;
        retitled(&mut world, 0, &titled(&note, first), None)?;
        world.settle_within(ROUNDS)?;
    }
    Ok((world, note))
}

/// The arguments of `notes:retitle` of `note` to `title`.
fn titled(note: &Value, title: String) -> Value {
    object(&[("id", note.clone()), ("title", Value::String(title))])
}

/// Bob's watch `watch` of `name`, his publications kept.
fn watched(world: &mut World, watch: u32, name: &str, args: &Value) -> Result<(), String> {
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    let provider = bob.provider;
    bob.driven.published.get_or_insert_default();
    bob.driven.drive(vec![CoreInput::Watch {
        watch,
        provider,
        request: request(CallKind::Query, name, args),
        hosted: true,
    }])
}

/// Bob's app opens [`OPENED`] queries of nothing his writes touch, each before the deployment
/// answers the one before it: whether the deployment then holds one note more than `notes`.
fn opening(world: &mut World, notes: usize) -> Result<bool, String> {
    for at in 0..OPENED {
        let asked = wire(world)?.len();
        let run = object(&[("run", Value::String(format!("opened {at}")))]);
        watched(world, TYPED + 2 + at, "notes:flagged", &run)?;
        let mut unanswered = wire(world)?.split_off(asked);
        for _ in 0..asked {
            stepped(world, 1)?;
        }
        unanswered.append(wire(world)?);
        world.serve(1)?;
        unanswered.append(wire(world)?);
        *wire(world)? = unanswered;
    }
    Ok(world.socket.rows("notes")?.len() == notes + 1)
}

/// Bob's app opens two queries of nothing his writes touch as his device asks for the text its
/// write waits on, closes the second unanswered and opens it again, and the first alone is
/// answered: whether his device then sends its queue, the second still unanswered.
fn swapped(world: &mut World) -> Result<bool, String> {
    let sent = |effect: &CoreEffect, name: &str| matches!(effect, CoreEffect::Send { message, .. } if message.contains(name));
    while !wire(world)?
        .iter()
        .any(|effect| sent(effect, r#""kind":"follow""#))
    {
        if !stepped(world, 1)? {
            return Err("bob's device never asked for the text".to_owned());
        }
    }
    let asked = wire(world)?.len();
    let out = TYPED + 2;
    let runs = ["out", "closed"].map(|run| object(&[("run", Value::String(run.to_owned()))]));
    for (watch, run) in (out..).zip(&runs) {
        watched(world, watch, "notes:flagged", run)?;
    }
    let mut unanswered = wire(world)?.split_off(asked);
    for _ in 0..asked {
        stepped(world, 1)?;
    }
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    bob.driven
        .drive(vec![CoreInput::Unwatch { watch: out + 1 }])?;
    watched(world, out + 2, "notes:flagged", &runs[1])?;
    unanswered.append(wire(world)?);
    *wire(world)? = unanswered;
    stepped(world, 1)?;
    Ok(wire(world)?
        .iter()
        .any(|effect| sent(effect, "embedded:push")))
}

/// The last answer Bob's watch `watch` published.
fn answer(world: &World, watch: u32) -> Option<&CoreAnswer> {
    let published = world.peers.get(1)?.driven.published.as_ref()?;
    published
        .iter()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| publication.answer.as_ref())
}

/// The rows and the end of the page Bob's watch `watch` shows.
fn page_of(world: &World, watch: u32) -> Option<(usize, Value)> {
    let Some(CoreAnswer::Returned { value }) = answer(world, watch) else {
        return None;
    };
    let page = Value::decode(value).ok()?;
    let rows = page.get("page")?.as_array()?.len();
    Some((rows, page.get("continueCursor")?.clone()))
}

/// The arguments of a page of `items` rows of [`SCROLLED`] from `cursor`.
fn paging(items: usize, cursor: Value) -> Value {
    asking(items, cursor, None)
}

/// [`paging`], ending at `end` where one is given.
fn asking(items: usize, cursor: Value, end: Option<Value>) -> Value {
    let items = u32::try_from(items).unwrap_or(u32::MAX);
    let mut opts = vec![
        ("numItems", Value::Float64(f64::from(items))),
        ("cursor", cursor),
    ];
    opts.extend(end.map(|end| ("endCursor", end)));
    object(&[
        ("run", Value::String(SCROLLED.0.to_owned())),
        ("paginationOpts", object(&opts)),
    ])
}

/// The rows of [`SCROLLED`], each of which Bob holds through a query of it alone.
fn listed_run(world: &mut World) -> Result<Vec<serde_json::Value>, String> {
    let mut ids = Vec::new();
    for _ in 0..SCROLLED.1 {
        let id = world.socket.write("notes:create", &serde_json::json!({}))?;
        world.socket.write(
            "notes:setRun",
            &serde_json::json!({ "id": id, "plain": "", "run": SCROLLED.0 }),
        )?;
        ids.push(id);
    }
    for (watch, id) in (WHOLE..).zip(&ids) {
        let id = Value::String(id.as_str().ok_or("the create returned no id")?.to_owned());
        watched(world, watch, "notes:whole", &object(&[("id", id)]))?;
    }
    world.settle_within(ROUNDS)?;
    Ok(ids)
}

/// Bob, offline, opens the first two pages of [`SCROLLED`], and `first` befalls the first.
fn paged(world: &mut World, ids: &[serde_json::Value], first: First) -> Result<(), String> {
    let half = SCROLLED.1 / 2;
    let name = match first {
        First::Projected => "notes:titled",
        _ => "notes:rows",
    };
    watched(world, PAGES[0], name, &paging(half, Value::Null))?;
    let (_, end) = page_of(world, PAGES[0]).ok_or("bob's first page answered nothing offline")?;
    watched(world, PAGES[1], name, &paging(half, end))?;
    if page_of(world, PAGES[1]).map(|(rows, _)| rows) != Some(half) {
        return Err("bob's second page did not answer offline".to_owned());
    }
    match first {
        First::Kept | First::Projected => {}
        First::Closed => {
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            bob.driven
                .drive(vec![CoreInput::Unwatch { watch: PAGES[0] }])?;
        }
        First::Failed => world.socket.fail(Some("notes:rows"))?,
        First::Short => {
            for id in ids.iter().skip(1) {
                world.socket.write(
                    "notes:rerun",
                    &serde_json::json!({ "id": id, "run": "unlisted" }),
                )?;
            }
        }
    }
    Ok(())
}

/// Bob, offline, opens [`SCROLLED`] a row a page.
fn strung(world: &mut World) -> Result<(), String> {
    let mut cursor = Value::Null;
    for (watch, _) in (STRUNG..).zip(0..SCROLLED.1) {
        watched(world, watch, "notes:rows", &paging(1, cursor))?;
        (_, cursor) = page_of(world, watch).ok_or("bob's page answered nothing offline")?;
    }
    Ok(())
}

/// Bob opens a page of two rows from his store and writes one of them, then back as it stood: the
/// page's last answer names it by the fingerprint the answer between them replaced.
fn reread(world: &mut World) -> Result<(), String> {
    let (watch, run) = REREAD;
    world.socket.write(
        "watch:seed",
        &serde_json::json!({ "run": run, "count": 2, "bytes": 8 }),
    )?;
    let page = object(&[
        ("run", Value::String(run.to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(2.0)),
    ]);
    watched(world, watch, "watch:window", &page)?;
    world.settle_within(ROUNDS)?;
    world.restart_between(1, true, &|_| Ok(()))?;
    watched(world, watch, "watch:window", &page)?;
    world.settle_within(ROUNDS)?;
    world.network(1, false)?;
    let stood = format!("{:x<8}", "0:");
    for body in ["written", &stood] {
        let write = object(&[
            ("run", Value::String(run.to_owned())),
            ("n", Value::Float64(0.0)),
            ("body", Value::String(body.to_owned())),
        ]);
        called(world, 1, "watch:bump", &write, None)?;
    }
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    Ok(())
}

/// The faults of the second page [`paged`] left open once Bob rests: one refused though its first
/// page stands, and one not refused though its first page is closed.
fn repaged(world: &World, first: First) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    match first {
        First::Kept => {
            let half = SCROLLED.1 / 2;
            let bob = world.peers.get(1).ok_or("no bob")?;
            let refused = bob.driven.published.iter().flatten().any(|publication| {
                publication.subscribers.contains(&PAGES[1])
                    && !matches!(publication.answer, None | Some(CoreAnswer::Returned { .. }))
            });
            if refused {
                faults.push("the second page of a list still open was refused".to_owned());
            }
            let rows = page_of(world, PAGES[1]).map(|(rows, _)| rows);
            if rows != Some(half) {
                faults.push(format!("the second page shows {rows:?} rows, not {half}"));
            }
        }
        First::Closed => {
            if page_of(world, PAGES[1]).is_some() {
                faults.push("a second page no first page stands before was not refused".to_owned());
            }
        }
        First::Failed | First::Short | First::Projected => {}
    }
    Ok(faults)
}

/// What Bob's core asked its socket, unanswered.
fn wire(world: &mut World) -> Result<&mut Vec<CoreEffect>, String> {
    Ok(&mut world.peers.get_mut(1).ok_or("no bob")?.driven.wire)
}

/// Drops the capability of each text Bob's device holds, as a refused read of one leaves it
/// (docs/spec/fields/feeds.yaml, Unrevoked), or, `forged`, leaves in its place one the deployment
/// refuses (`CapabilityRefused`).
fn ungranted(world: &World, forged: bool) -> Result<(), String> {
    let bob = world.peers.get(1).ok_or("no bob")?;
    bob.driven
        .core
        .store_held(&mut |store| {
            let fields = store.fields();
            let (places, _) = fields.held(&[], |holds| {
                Ok(holds.places.values().cloned().collect::<Vec<_>>())
            })?;
            for held in places {
                let grant = fields.grant(&held.table, &held.row, &held.name)?;
                let refused = grant.as_ref().map(|(cap, up_to)| (cap.as_str(), *up_to));
                let place = (held.table, held.row, held.name);
                fields.ungrant(&place, refused)?;
                if let Some((cap, up_to)) = grant.filter(|_| forged) {
                    let (table, row, name) = place;
                    let forged = cap.chars().rev().collect();
                    fields.grant_all(&[(table, row, name, forged, up_to)])?;
                }
            }
            Ok(())
        })
        .map_err(|error| error.to_string())
}

/// Whether Bob's device still holds a write of a text it has neither sent nor refused.
fn unsent(world: &World) -> Result<bool, String> {
    let bob = world.peers.get(1).ok_or("no bob")?;
    let mut waits = false;
    bob.driven
        .core
        .store_held(&mut |store| {
            let fields = store.fields();
            let (names, _) = fields.held(&[], |holds| {
                Ok(holds.places.keys().cloned().collect::<Vec<_>>())
            })?;
            (waits, _) = fields.held(&names, |holds| {
                Ok(holds
                    .fields
                    .values()
                    .any(|field| !field.unsent().is_empty()))
            })?;
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(waits)
}

/// Bob's app opens a query that returns the row as `order` says, and his device hears every answer
/// before that query's, or, `Together`, both in one transition: whether his write still waited
/// until the last answer it was owed, and ended with it where the query came behind.
fn later(world: &mut World, by: Unshown, order: Later) -> Result<bool, String> {
    let sent = |effect: &CoreEffect, name: &str| matches!(effect, CoreEffect::Send { message, .. } if message.contains(name));
    let dropped = matches!(by, Unshown::Ungranted);
    let asks = if dropped || matches!(order, Later::Owed) {
        "notes:first"
    } else {
        r#""kind":"follow""#
    };
    while !wire(world)?.iter().any(|effect| sent(effect, asks)) {
        if !stepped(world, 1)? {
            return Err(format!("bob's device never sent {asks}"));
        }
    }
    if !dropped && !matches!(order, Later::Owed) {
        let asked = wire(world)?.len();
        let out = object(&[("run", Value::String("out".to_owned()))]);
        watched(world, TYPED + 3, "notes:flagged", &out)?;
        for _ in 0..asked {
            stepped(world, 1)?;
        }
    }
    let left = object(&[("run", Value::String("left".to_owned()))]);
    watched(world, TYPED + 2, "notes:first", &left)?;
    let mut waited = unsent(world)?;
    if matches!(order, Later::Together) {
        joined(wire(world)?)?;
        return Ok(waited);
    }
    let returns = |effect: &CoreEffect| sent(effect, r#""left""#);
    while !wire(world)?.first().is_none_or(returns) {
        waited &= unsent(world)?;
        stepped(world, 1)?;
    }
    Ok(waited && unsent(world)? == matches!(order, Later::Owed | Later::Early))
}

/// The query sets `wire` asks for one after another asked for as one, which the deployment answers
/// in one transition, as Convex answers those it holds when it runs them.
fn joined(wire: &mut Vec<CoreEffect>) -> Result<(), String> {
    let mut last: Option<(usize, serde_json::Value)> = None;
    let mut merged = Vec::with_capacity(wire.len());
    for mut effect in wire.drain(..) {
        if let CoreEffect::Send { message, .. } = &mut effect {
            let mut asked: serde_json::Value =
                serde_json::from_str(message).map_err(|error| error.to_string())?;
            if asked["type"] == "ModifyQuerySet" {
                if let Some((at, before)) = last.take() {
                    asked["baseVersion"] = before["baseVersion"].clone();
                    let mut all = before["modifications"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    all.extend(
                        asked["modifications"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .cloned(),
                    );
                    asked["modifications"] = serde_json::Value::Array(all);
                    merged.remove(at);
                }
                *message = asked.to_string();
                last = Some((merged.len(), asked));
            }
        }
        merged.push(effect);
    }
    *wire = merged;
    Ok(())
}

fn unshown_by(
    pack: &str,
    program: &str,
    dir: &Path,
    by: Unshown,
    (started, back): (bool, Back),
) -> Result<(Vec<String>, bool), String> {
    let (run, name) = match by {
        Unshown::Threw => ("session-bob", "guarded:read"),
        _ => ("shown", "notes:first"),
    };
    let (mut world, note) = noted(program, pack, dir, (run, started))?;
    if matches!(back, Back::Reread) {
        reread(&mut world)?;
    }
    let read = object(&[("id", note.clone())]);
    let args = match by {
        Unshown::Threw => read.clone(),
        _ => object(&[("run", Value::String(run.to_owned()))]),
    };
    watched(&mut world, TYPED, name, &args)?;
    world.settle_within(ROUNDS)?;
    let shown = shown_text(&world, 1)?;
    if matches!(by, Unshown::Redacted) {
        watched(&mut world, TYPED + 1, "notes:redacted", &read)?;
        world.settle_within(ROUNDS)?;
    }
    if !by.open() {
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.driven
            .drive(vec![CoreInput::Unwatch { watch: TYPED }])?;
        world.settle_within(ROUNDS)?;
    }
    let paging = match back {
        Back::Paged(first) => Some((first, listed_run(&mut world)?)),
        _ => None,
    };
    let strings = matches!(back, Back::Later(Later::Early));
    if strings {
        listed_run(&mut world)?;
    }
    world.network(1, false)?;
    if strings {
        strung(&mut world)?;
    }
    if let Some((first, ids)) = &paging {
        paged(&mut world, ids, *first)?;
    }
    let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
    retitled(&mut world, 0, &titled(&note, hers), None)?;
    world.settle_within(ROUNDS)?;
    if by.leaves() {
        world.socket.write(
            "notes:rerun",
            &serde_json::json!({ "id": json(&note), "run": "left" }),
        )?;
        world.settle_within(ROUNDS)?;
    }
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let offline = retitled(&mut world, 1, &titled(&note, his), None)?;
    if offline != "returned" {
        return Err(format!(
            "bob's offline write answered {offline} within its turn"
        ));
    }
    if matches!(by, Unshown::Refused | Unshown::Ungranted | Unshown::Revoked) {
        ungranted(&world, matches!(by, Unshown::Revoked))?;
    }
    let notes = world.socket.rows("notes")?.len();
    let (mut faults, rested) = returned(&mut world, (by, back), notes)?;
    let made = world.socket.rows("notes")?.len() - notes;
    if let (Back::Paged(_), Some((first, _))) = (back, &paging) {
        faults.extend(repaged(&world, *first)?);
        world.socket.fail(None)?;
    }
    let deployment = deployed(&mut world, &note)?;
    let revisions = refusals(&mut world, 1, &note)?;
    world.socket.close();
    faults.extend(unshown_faults((by, back), made, &deployment, &revisions));
    Ok((faults, rested))
}

/// Bob back as `back`, the deployment holding `notes` notes, and the note he makes next: the faults
/// of his return, and whether he rested before his core was opened again.
fn returned(
    world: &mut World,
    (by, back): (Unshown, Back),
    notes: usize,
) -> Result<(Vec<String>, bool), String> {
    let mut faults = Vec::new();
    let mut rested = false;
    if !matches!(back, Back::Open | Back::Reread | Back::Paged(_)) {
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.online = true;
        bob.driven
            .drive(vec![CoreInput::Network { online: true }])?;
    }
    match back {
        Back::Open | Back::Reread => world.network(1, true)?,
        Back::Paged(_) => {
            called(world, 1, "notes:create", &object(&[]), None)?;
            world.network(1, true)?;
        }
        Back::Reopened(frames) => {
            for _ in 0..frames {
                if !stepped(world, 1)? {
                    rested = true;
                    break;
                }
            }
            world.restart_between(1, true, &|_| Ok(()))?;
        }
        Back::Unrelated => {
            called(world, 1, "notes:create", &object(&[]), None)?;
            if !opening(world, notes)? {
                faults.push("the note bob made next waits while his app opens queries".to_owned());
            }
        }
        Back::Later(order) => {
            called(world, 1, "notes:create", &object(&[]), None)?;
            if !later(world, by, order)? {
                faults.push(
                    "bob's write did not end with the last answer his device was owed".to_owned(),
                );
            }
        }
        Back::Swapped => {
            called(world, 1, "notes:create", &object(&[]), None)?;
            if !swapped(world)? {
                faults.push("bob's queue waits on a query opened after it did".to_owned());
            }
        }
    }
    world.settle_within(ROUNDS)?;
    if !matches!(
        back,
        Back::Unrelated | Back::Swapped | Back::Later(_) | Back::Paged(_)
    ) {
        world.call(1, CallKind::Mutation, "notes:create", &object(&[]))?;
        world.settle_within(ROUNDS)?;
    }
    Ok((faults, rested))
}

/// What Bob's device counts of the answers it is owed, until each of `n` texts he typed offline is
/// refused, its row gone from every query, beside `n` settled queries and `n` he closed.
fn obliged_at(pack: &str, program: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut world = World::open(program)?;
    let mut bob = Peer::new(
        "bob",
        1,
        Driven::apart(pack, &dir.join(format!("bob-{n}")))?.late(),
    );
    bob.token = token("bob");
    bob.boot()?;
    world.peers.push(bob);
    world.settle_within(ROUNDS)?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    let provider = world.peers.first().ok_or("no bob")?.provider;
    let watch = |watch: u32, run: String| CoreInput::Watch {
        watch,
        provider,
        request: request(
            CallKind::Query,
            "notes:first",
            &object(&[("run", Value::String(run))]),
        ),
        hosted: true,
    };
    let mut notes = Vec::new();
    let mut opened = Vec::new();
    for at in 0..3 * n {
        let run = format!("run {at}");
        let id = world.socket.write("notes:create", &serde_json::json!({}))?;
        world.socket.write(
            "notes:setRun",
            &serde_json::json!({ "id": id, "plain": seed, "run": run }),
        )?;
        opened.push(watch(UNNAMED + at, run));
        notes.push(id);
    }
    notes.truncate(usize::try_from(n).map_err(|error| error.to_string())?);
    let bob = world.peers.first_mut().ok_or("no bob")?;
    bob.driven.drive(opened)?;
    world.settle_within(ROUNDS)?;
    let bob = world.peers.first_mut().ok_or("no bob")?;
    let closed = (UNNAMED + 2 * n)..(UNNAMED + 3 * n);
    bob.driven
        .drive(closed.map(|watch| CoreInput::Unwatch { watch }).collect())?;
    world.settle_within(ROUNDS)?;
    world.network(0, false)?;
    let hers = marked(&seed, 0, 1).ok_or("the text has no paragraph to mark")?;
    let his = marked(&seed, 1, 1).ok_or("the text has no paragraph to mark")?;
    for id in &notes {
        world.socket.write(
            "notes:setRun",
            &serde_json::json!({ "id": id, "plain": hers, "run": "left" }),
        )?;
        let note = Value::String(id.as_str().ok_or("the create returned no id")?.to_owned());
        let answered = retitled(&mut world, 0, &titled(&note, his.clone()), None)?;
        if answered != "returned" {
            return Err(format!("bob's offline write answered {answered}"));
        }
    }
    let made = world.socket.rows("notes")?.len();
    world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    let before = remote::OBLIGED.load(std::sync::atomic::Ordering::Relaxed);
    world.network(0, true)?;
    world.settle_within(ROUNDS)?;
    let obliged = remote::OBLIGED.load(std::sync::atomic::Ordering::Relaxed) - before;
    let landed = world.socket.rows("notes")?.len() - made;
    world.socket.close();
    if landed == 1 {
        Ok(obliged)
    } else {
        Err(format!(
            "the note bob made after {n} texts landed {landed} times"
        ))
    }
}

/// The faults of [`obliged_at`] at 10, 100 and 1,000: none when what the device counts grows at
/// most twofold a text from each size to the next.
fn obliged(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let mut last: Option<(u32, u64)> = None;
    for n in [10, 100, 1_000] {
        let counted = obliged_at(pack, program, dir, n)?;
        eprintln!("{}", serde_json::json!({ "texts": n, "obliged": counted }));
        if let Some((fewer, few)) = last
            && counted * u64::from(fewer) > 2 * few * u64::from(n)
        {
            faults.push(format!(
                "the device counted {few} answers owed at {fewer} texts and {counted} at {n}, more than twice as many a text"
            ));
        }
        last = Some((n, counted));
    }
    Ok(faults)
}

/// What a run of [`unshown_by`] left that `by` and `back` do not allow: the notes Bob made next, the
/// deployment's text, and the revisions his device keeps.
fn unshown_faults(
    (by, back): (Unshown, Back),
    made: usize,
    deployment: &str,
    revisions: &[String],
) -> Vec<String> {
    let mut faults = Vec::new();
    if made != 1 {
        faults.push(format!(
            "the deployment holds {made} of the 1 note bob made next"
        ));
    }
    let merges = matches!(
        back,
        Back::Later(Later::Owed | Later::Early | Later::Together)
    );
    let (kept, refused) = if by.leaves() && !merges {
        (&["[w0r1]"][..], 1)
    } else {
        (&["[w0r1]", "[w1r1]"][..], 0)
    };
    let held: Vec<&str> = ["[w0r1]", "[w1r1]"]
        .into_iter()
        .filter(|mark| deployment.contains(mark))
        .collect();
    if held != kept {
        faults.push(format!(
            "the deployment's text holds {held:?}, not {kept:?}"
        ));
    }
    let his = revisions
        .iter()
        .filter(|text| text.contains("[w1r1]"))
        .count();
    if (revisions.len(), his) != (refused, refused) {
        faults.push(format!(
            "bob's device keeps {} rejected revisions of the note, {his} holding his mark, not {refused}",
            revisions.len()
        ));
    }
    faults
}

/// The next frame or socket device `at` asked for, answered alone: whether it asked for any.
fn stepped(world: &mut World, at: usize) -> Result<bool, String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    if peer.driven.wire.is_empty() && !world.serve(at)? {
        return Ok(false);
    }
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    if let Some(CoreEffect::Connect { socket, .. }) = peer.driven.wire.first() {
        peer.socket = Some(*socket);
    }
    world.socket.seat(peer.session);
    world.socket.step(&mut peer.driven)?;
    Ok(true)
}

/// The text of each revision of `note` a write of device `at` left, refused or saved as another, read
/// offline, where its store is the whole truth (docs/spec/mutations/revisions.yaml, Archive, Origin).
fn refusals(world: &mut World, at: usize, note: &Value) -> Result<Vec<String>, String> {
    world.network(at, false)?;
    let listed = world.loaded(
        at,
        CallKind::Query,
        "history:page",
        &object(&[("id", note.clone()), ("numItems", Value::Float64(10.0))]),
    )?;
    let Some(Value::Array(revisions)) = listed else {
        return Err(format!("history:page answered {listed:?}"));
    };
    Ok(revisions
        .iter()
        .filter(|revision| {
            matches!(
                revision.get("origin").and_then(Value::as_str),
                Some("rejected" | "replaced")
            )
        })
        .map(|revision| {
            revision
                .get("value")
                .and_then(|value| value.get("plain"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect())
}

/// The follows Alice's driver keeps of `n` notes once each was disclosed by its own watch of
/// `notes:whole`, retitled and settled so it wants no name, and once every watch is then dropped
/// (sync/driver.yaml, Follow).
fn unnamed_at(
    pack: &str,
    program: &str,
    dir: &Path,
    n: u32,
) -> Result<(usize, usize, u64), String> {
    let mut world = World::open(program)?;
    let mut alice = Peer::new(
        "alice",
        1,
        Driven::apart(pack, &dir.join(format!("alice-{n}")))?.late(),
    );
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle_within(ROUNDS)?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut notes = Vec::new();
    for _ in 0..n {
        let id = world.socket.write("notes:create", &serde_json::json!({}))?;
        let id = id.as_str().ok_or("the create returned no id")?.to_owned();
        world
            .socket
            .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
        notes.push(Value::String(id));
    }
    let peer = world.peers.first_mut().ok_or("no alice")?;
    let provider = peer.provider;
    let watches = (0..n).map(|at| UNNAMED + at);
    peer.driven.drive(
        watches
            .clone()
            .zip(&notes)
            .map(|(watch, note)| CoreInput::Watch {
                watch,
                provider,
                request: request(
                    CallKind::Query,
                    "notes:whole",
                    &object(&[("id", note.clone())]),
                ),
                hosted: true,
            })
            .collect(),
    )?;
    world.settle_within(ROUNDS)?;
    let typed = marked(&seed, 0, 1).ok_or("the seed has no paragraph to mark")?;
    for note in &notes {
        let args = object(&[
            ("id", note.clone()),
            ("title", Value::String(typed.clone())),
        ]);
        let answered = retitled(&mut world, 0, &args, None)?;
        if answered != "returned" {
            return Err(format!("a retitle of a disclosed note answered {answered}"));
        }
    }
    world.settle_within(ROUNDS)?;
    let held = world.peers.first().ok_or("no alice")?.driven.core.follows();
    if held != usize::try_from(n).unwrap_or(usize::MAX) {
        return Err(format!("{held} follows formed of {n} retitled notes"));
    }
    let peer = world.peers.first_mut().ok_or("no alice")?;
    let before = remote::SEEKS.load(std::sync::atomic::Ordering::Relaxed);
    peer.driven
        .drive(watches.map(|watch| CoreInput::Unwatch { watch }).collect())?;
    world.settle_within(ROUNDS)?;
    let seeks = remote::SEEKS.load(std::sync::atomic::Ordering::Relaxed) - before;
    let dropped = world.peers.first().ok_or("no alice")?.driven.core.follows();
    world.socket.close();
    Ok((held, dropped, seeks))
}

/// The faults of [`unnamed_at`] at 10, 100 and 1,000 notes: none when no follow outlives the watches
/// that disclosed its row, and the seeks that judge whether a row has an active discloser left,
/// a note, grow at most twofold from each size to the next.
fn unnamed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let mut per = Vec::new();
    for n in [10, 100, 1_000] {
        let (held, dropped, seeks) = unnamed_at(pack, program, dir, n)?;
        eprintln!(
            "{}",
            serde_json::json!({ "notes": n, "follows while watched": held, "follows once dropped": dropped, "seeks": seeks })
        );
        per.push((n, seeks));
        if dropped != 0 {
            faults.push(format!(
                "{n} notes: {dropped} follows outlive every watch that disclosed their rows ({held} while watched)"
            ));
        }
    }
    for pair in per.windows(2) {
        if let [(small, few), (large, many)] = *pair
            && many * u64::from(small) > 2 * few * u64::from(large)
        {
            faults.push(format!(
                "dropping the watches took {few} seeks at {small} notes and {many} at {large}, more than twice as many a note"
            ));
        }
    }
    Ok(faults)
}

/// Who writes the field beside the backlog: one keystroke landed before the device returns, or that
/// and one more landed between each of the backlog's pushes and its answer until the backlog
/// drains, the answer held after the push ran: typing between pushes at a window of one, never a
/// transaction beside another. Under `Lost` the one keystroke landed, and the socket closes before
/// the backlog's first `stale` answer is heard. Under `Closed` it landed, and the socket closes 1011
/// naming a limit, as a query's error closes one, at record `counter`'s first push prepared, which
/// the deployment never ran.
#[derive(Clone, Copy)]
enum Other {
    Ahead,
    Beside,
    Lost,
    /// Done before the backlog drains, his first keystroke typed into a second note, where a
    /// keystroke of hers landed too.
    Elsewhere,
    Closed {
        counter: u64,
    },
}

impl Other {
    /// The `stale` answers a backlog hears or loses: one, and one more for the one lost. A close
    /// that blames a record is judged by what became of the records alone.
    const fn stale(self) -> Option<u64> {
        match self {
            Self::Ahead | Self::Beside => Some(1),
            Self::Lost | Self::Elsewhere => Some(2),
            Self::Closed { .. } => None,
        }
    }
}

/// What a backlog's writer spent until its last record filed, its pushes alone.
#[derive(Default)]
struct Drained {
    pushes: u64,
    /// The pushes, of either writer, the deployment failed whole.
    unfiled: u64,
    crossings: u64,
    /// The documents the pushes read, every table's, the component's included.
    read: u64,
    /// The documents Convex's `spent` counts for the pushes.
    spent: u64,
    /// The index ranges the pushes read.
    ranged: u64,
    /// Convex's `bytesRead` of the pushes.
    bytes: u64,
    /// The JSON bytes of the pushes' arguments and answers.
    wire: u64,
    outcomes: BTreeMap<String, u64>,
    /// The most pushes a `stale` answer and the `out-of-order` answers straight after it took: the
    /// records the writer had piped behind the stale one, and it.
    window: u64,
    /// The pushes whose footprint overlaps, either way, a push another device committed since the
    /// writer's push before (the socket's `push` conflicts, jobs apart): a push overlap, not a
    /// retry, for the socket runs one transaction at a time.
    overlap: u64,
    /// The other writer's keystrokes while the backlog drained.
    beside: u64,
    ms: f64,
    /// The same texts written as plain Convex patches, one a mutation.
    plain_ms: f64,
}

impl Drained {
    /// The faults of a drain of `n` records beside `typed` of the other writer's keystrokes: none
    /// when one `stale` answer prepared the whole backlog, no push failed whole, 20 records or fewer
    /// took one push past the `stale` ones, each record merged once, and the deployment's text holds
    /// her whole run of keystrokes and his last (docs/spec/sync/push.yaml, Batch, Resent). A drain
    /// whose socket closed is judged by its merges alone.
    fn judged(&self, deployment: &str, n: usize, typed: usize, other: Other) -> Vec<String> {
        let mut faults = Vec::new();
        let typed_first = usize::from(matches!(other, Other::Elsewhere));
        let records = u64::try_from(n + typed_first).unwrap_or(u64::MAX);
        let answered = |outcome: &str| self.outcomes.get(outcome).copied().unwrap_or(0);
        let stale = other.stale().unwrap_or_else(|| answered("stale"));
        if answered("stale") != stale
            || answered("merge") != records
            || self.outcomes.values().sum::<u64>() != records + stale
            || (other.stale().is_some()
                && (self.unfiled != 0 || (n <= 20 && self.pushes != 1 + stale)))
        {
            faults.push(format!(
                "{n} records: bob's {} pushes were answered {:?} and {} failed whole, not {stale} stale, {records} merged and none",
                self.pushes, self.outcomes, self.unfiled
            ));
        }
        let hers = format!("[w0r1]{} ", "y".repeat(typed));
        let his = format!("[w1r1]{} ", "z".repeat(n));
        for (mark, whose) in [
            (hers, "alice's every keystroke"),
            (his, "bob's last keystroke"),
        ] {
            if !deployment.contains(&mark) {
                faults.push(format!("{n} records: the deployment's text lacks {whose}"));
            }
        }
        faults
    }

    /// Adds the pushes not `alice`'s replica's.
    fn tally(&mut self, pushes: Vec<serde_json::Value>, alice: &serde_json::Value) {
        let mut run = None;
        for push in pushes {
            if &push["replica"] == alice {
                continue;
            }
            self.pushes += 1;
            self.crossings += components(&mut BTreeMap::new(), &push["crossed"]);
            let mut tabled = BTreeMap::new();
            tables(&mut tabled, &push["tabled"]);
            self.read += tabled.values().map(|(read, _)| read).sum::<u64>();
            self.spent += count(&push["read"]);
            self.ranged += push["tabled"]["ranged"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, n)| count(n))
                .sum::<u64>();
            self.bytes += count(&push["bytes"]);
            self.wire += count(&push["frame"]) + count(&push["reply"]);
            run = match (run, &push["outcomes"]) {
                (_, outcomes) if outcomes.get("stale").is_some() => Some(1),
                (Some(piped), outcomes) if outcomes.get("out-of-order").is_some() => {
                    Some(piped + 1)
                }
                _ => None,
            };
            self.window = self.window.max(run.unwrap_or(0));
            components(&mut self.outcomes, &push["outcomes"]);
            self.overlap += u64::from(push["push"].as_array().is_some_and(|met| !met.is_empty()));
        }
    }
}

/// Alice lands one keystroke between each of Bob's pushes and its answer, the answer held after the
/// push ran, until his backlog drains: her keystrokes, a fault for each turn that held other than
/// one of his answers.
fn beside(
    world: &mut World,
    note: &Value,
    n: usize,
    faults: &mut Vec<String>,
) -> Result<usize, String> {
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let mut typed = 0;
    loop {
        world.late = Some((1, "push", Vec::new()));
        world.settle_within(ROUNDS)?;
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        if kept.is_empty() {
            if unheard(world, 1)? == 0 {
                return Ok(typed);
            }
            return Err("bob's backlog waits on no answer".to_owned());
        }
        if kept.len() != 1 {
            faults.push(format!(
                "{n} records: a turn held {} of bob's answers, not one",
                kept.len()
            ));
        }
        typed += 1;
        let text =
            extended(&shown_text(world, 0)?, 0, 'y', typed).ok_or("alice's text lost her mark")?;
        let answered = retitled(world, 0, &retitle(text), None)?;
        if answered != "returned" {
            return Err(format!("alice's keystroke {typed} answered {answered}"));
        }
        world.settle_within(ROUNDS)?;
        world
            .peers
            .get_mut(1)
            .ok_or("no bob")?
            .withheld
            .extend(kept);
    }
}

/// The calls device `at` queued whose answer it has not heard.
fn unheard(world: &World, at: usize) -> Result<u64, String> {
    let mut waiting = 0;
    world
        .peers
        .get(at)
        .ok_or("no such device")?
        .driven
        .core
        .outbox_calls(&mut |queued| waiting += u64::from(!queued.answered))
        .map_err(|error| error.to_string())?;
    Ok(waiting)
}

/// The ms `texts` take written one after another as plain Convex patches of a fresh note.
fn patched(world: &mut World, texts: &[String]) -> Result<f64, String> {
    let plain = world.socket.write("notes:create", &serde_json::json!({}))?;
    let began = std::time::Instant::now();
    for text in texts {
        world.socket.write(
            "raw:patch",
            &serde_json::json!({ "id": plain, "run": text }),
        )?;
    }
    Ok(began.elapsed().as_secs_f64() * 1_000.0)
}

/// `text` with `count` of `fill` typed after writer `by`'s first-round mark.
fn extended(text: &str, by: usize, fill: char, count: usize) -> Option<String> {
    let mark = format!("[w{by}r1]");
    let at = text.find(&mark)? + mark.len();
    let (head, tail) = text.split_at_checked(at)?;
    let typed = tail.chars().take_while(|char| *char == fill).count();
    let rest = tail.get(typed..)?;
    Some(format!("{head}{}{rest}", fill.to_string().repeat(count)))
}

/// The deployment's id of a note Alice's device makes.
fn made(world: &mut World) -> Result<String, String> {
    let minted = world.call(0, CallKind::Mutation, "notes:create", &object(&[]))?;
    world.settle_within(ROUNDS)?;
    world
        .socket
        .rows("notes")?
        .iter()
        .find(|row| row["embedded"]["lineage"].as_str() == minted.as_str())
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
        .ok_or_else(|| "the deployment holds no note of alice's create".to_owned())
}

/// Device `at` takes each `notes:retitle` of `calls`.
fn keyed(world: &mut World, at: usize, calls: impl Iterator<Item = Value>) -> Result<(), String> {
    for args in calls {
        let answered = retitled(world, at, &args, None)?;
        if answered != "returned" {
            return Err(format!("device {at}'s keystroke answered {answered}"));
        }
    }
    Ok(())
}

/// A second note of text `seed` Alice's device made, which both read: the arguments of her mark in it
/// and of his.
fn second(world: &mut World, seed: &str) -> Result<[Value; 2], String> {
    let id = made(world)?;
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    for at in 0..2 {
        read_under(world, at, &note, "notes:whole", TYPED + 1)?;
    }
    world.settle_within(ROUNDS)?;
    let mark = |by| {
        let text = marked(seed, by, 1).ok_or("the text has no paragraph to mark")?;
        Ok::<_, String>(object(&[
            ("id", note.clone()),
            ("title", Value::String(text)),
        ]))
    };
    Ok([mark(0)?, mark(1)?])
}

/// Alice's and Bob's devices, both reading the text of a note hers made: the note, and its text.
fn beheld(pack: &str, program: &str, dir: &Path) -> Result<(World, Value, String), String> {
    let mut world = World::open(program)?;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle_within(ROUNDS)?;
    let id = made(&mut world)?;
    let seed = (0..4)
        .map(|k| format!("p{k} {}", "lorem ipsum ".repeat(16).trim_end()))
        .collect::<Vec<_>>()
        .join("\n\n");
    world
        .socket
        .write("notes:set", &serde_json::json!({ "id": id, "plain": seed }))?;
    let note = Value::String(id);
    for at in 0..2 {
        read_text(&mut world, at, &note)?;
    }
    world.settle_within(ROUNDS)?;
    Ok((world, note, seed))
}

/// Bob reads the text of a note Alice's device made, whose id on a device is not the deployment's,
/// and goes offline; Alice's keystroke lands in it; Bob types `n` keystrokes into his own paragraph and returns, Alice typing one more each round while his
/// backlog drains where `other` is [`Other::Beside`]: what his pushes spent until the last filed,
/// and the faults, none when the deployment keeps her mark and his every keystroke.
fn drained(
    pack: &str,
    program: &str,
    dir: &Path,
    n: usize,
    other: Other,
) -> Result<(Drained, Vec<String>), String> {
    let (mut world, note, seed) = beheld(pack, program, dir)?;
    let retitle = |title: String| object(&[("id", note.clone()), ("title", Value::String(title))]);
    let shown = shown_text(&world, 1)?;
    let apart = matches!(other, Other::Elsewhere).then(|| second(&mut world, &seed));
    let (hers_apart, his_apart) = apart.transpose()?.map(|[hers, his]| (hers, his)).unzip();
    world.network(1, false)?;
    let hers = marked(&shown, 0, 1).ok_or("the text has no paragraph to mark")?;
    keyed(&mut world, 0, hers_apart.into_iter().chain([retitle(hers)]))?;
    world.settle_within(ROUNDS)?;
    let pushes = world.socket.pushes()?;
    let alice = pushes
        .last()
        .map(|push| push["replica"].clone())
        .ok_or("alice's keystroke pushed nothing")?;
    let his = marked(&shown, 1, 1).ok_or("the text has no paragraph to mark")?;
    let texts: Vec<String> = (1..=n)
        .map(|k| extended(&his, 1, 'z', k).ok_or("bob's text lost his mark"))
        .collect::<Result<_, _>>()?;
    let calls = texts.iter().cloned().map(retitle);
    keyed(&mut world, 1, his_apart.into_iter().chain(calls))?;
    let mut out = Drained::default();
    let sent = |world: &World| world.socket.sent.get("push push").copied().unwrap_or(0);
    let before = sent(&world);
    let began = std::time::Instant::now();
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    bob.online = true;
    bob.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    let mut typed = 0;
    let mut faults = Vec::new();
    match other {
        Other::Ahead | Other::Elsewhere => drop(world.settle_within(ROUNDS)?),
        Other::Beside => typed = beside(&mut world, &note, n, &mut faults)?,
        Other::Lost => {
            world.late = Some((1, "push", Vec::new()));
            world.settle_within(ROUNDS)?;
            let lost = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
            if lost.len() != 1 {
                faults.push(format!(
                    "{n} records: {} answers were lost, not one",
                    lost.len()
                ));
            }
            world.network(1, false)?;
            world.network(1, true)?;
            world.settle_within(ROUNDS)?;
        }
        Other::Closed { counter } => faults.extend(closing(&mut world, counter)?),
    }
    out.ms = began.elapsed().as_secs_f64() * 1_000.0;
    out.beside = u64::try_from(typed).unwrap_or(u64::MAX);
    let answered = world.socket.pushes()?.split_off(pushes.len());
    out.unfiled =
        (sent(&world) - before).saturating_sub(u64::try_from(answered.len()).unwrap_or(u64::MAX));
    out.tally(answered, &alice);
    out.plain_ms = patched(&mut world, &texts)?;
    for at in 0..2 {
        let left = unheard(&world, at)?;
        if left != 0 {
            faults.push(format!(
                "{n} records: device {at} still waits on {left} answers"
            ));
        }
    }
    if matches!(other, Other::Beside) && out.beside != out.pushes {
        faults.push(format!(
            "{n} records: alice landed {typed} keystrokes beside bob's {} pushes, not one each",
            out.pushes
        ));
    }
    faults.extend(out.judged(&deployed(&mut world, &note)?, n, typed, other));
    world.socket.close();
    std::fs::remove_dir_all(dir).ok();
    Ok((out, faults))
}

/// Bob's socket closes 1011 naming a limit in place of carrying his record `counter`'s first push
/// prepared, and the world settles: a fault for each of his writes then kept refused.
fn closing(world: &mut World, counter: u64) -> Result<Vec<String>, String> {
    world.socket.cut = Cut::Armed {
        severs: Severs::Prepared { counter },
        dies: Dies::Unsent,
    };
    world.settle_within(ROUNDS)?;
    let cut = std::mem::replace(&mut world.socket.cut, Cut::Whole);
    if cut != Cut::Died {
        return Err(format!("bob's record {counter} never went prepared"));
    }
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    let socket = bob.socket.take().ok_or("bob holds no socket")?;
    bob.driven.drive(vec![CoreInput::Closed {
        socket,
        reason: "TooManyReads".to_owned(),
        code: Some(1011),
    }])?;
    world.settle_within(ROUNDS)?;
    rejections(world)
}

/// A fault for each of Bob's writes his device keeps refused.
fn rejections(world: &mut World) -> Result<Vec<String>, String> {
    let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
    let page = called.get("page").and_then(Value::as_array);
    let page = page.ok_or("bob's revisions are no page")?;
    let refused = page
        .iter()
        .filter(|revision| revision.get("origin").and_then(Value::as_str) == Some("rejected"));
    let refused = refused.map(|revision| {
        let code = revision.get("code").and_then(Value::as_str);
        format!("bob keeps a write refused {}", code.unwrap_or("no code"))
    });
    Ok(refused.collect())
}

/// The faults of [`drained`] at three records, the socket closing at each one's first push prepared.
fn blamed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for counter in 0..3 {
        let other = Other::Closed { counter };
        let dir = dir.join(format!("closed-{counter}"));
        let (out, found) = drained(pack, program, &dir, 3, other)?;
        eprintln!(
            "{}",
            serde_json::json!({ "closed at": counter, "round trips": out.pushes, "outcomes": out.outcomes })
        );
        let found = found.into_iter();
        faults.extend(found.map(|fault| format!("closed at record {counter}: {fault}")));
    }
    Ok(faults)
}

/// What Bob makes offline in the split part: a row, then rows each listed in it as it is made.
#[derive(Clone, Copy)]
enum Listed {
    /// A sheet whose list starts empty, so one push may carry it and the rows after.
    Empty,
    /// A sheet as [`Self::Empty`], its rows more bytes than one call's arguments hold.
    Heavy,
    /// A row whose list names a row made with it, which the deployment names by another id.
    Named,
}

impl Listed {
    const fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Heavy => "heavy",
            Self::Named => "named",
        }
    }

    const fn writes(self) -> u32 {
        match self {
            Self::Heavy => 20,
            Self::Empty | Self::Named => 1_000,
        }
    }

    /// The write that makes the listing row, and the one after it at `at`.
    fn calls(self, at: u32) -> [(&'static str, Value); 2] {
        let run = ("run", Value::String("split".to_owned()));
        let string = |text: String| Value::String(text);
        match self {
            Self::Empty | Self::Heavy => [
                (
                    "structured:create",
                    object(&[run.clone(), ("name", string("sheet".to_owned()))]),
                ),
                (
                    "structured:add",
                    object(&[
                        run,
                        ("at", Value::Float64(f64::from(at))),
                        (
                            "content",
                            string("b".repeat(if matches!(self, Self::Heavy) {
                                900_000
                            } else {
                                1
                            })),
                        ),
                    ]),
                ),
            ],
            Self::Named => [
                (
                    "spreads:seed",
                    object(&[run.clone(), ("n", Value::Float64(1.0))]),
                ),
                ("spreads:place", object(&[run])),
            ],
        }
    }

    /// The tables of the listing row and of the rows it lists, and its list's field.
    const fn tables(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Empty | Self::Heavy => ("sheets", "blocks", "body"),
            Self::Named => ("spreads", "spreads", "children"),
        }
    }

    /// How many rows Bob's device shows listed.
    fn shown(self, world: &mut World) -> Result<usize, String> {
        let args = object(&[("run", Value::String("split".to_owned()))]);
        let blocks =
            |held: Option<&Value>| held.and_then(Value::as_array).map_or(0, <[Value]>::len);
        Ok(match self {
            Self::Empty | Self::Heavy => {
                let shown = world.call(1, CallKind::Query, "structured:outline", &args)?;
                blocks(Some(&shown))
            }
            Self::Named => {
                let shown = world.call(1, CallKind::Query, "spreads:rows", &args)?;
                let first = shown.as_array().and_then(|rows| rows.first());
                blocks(
                    first
                        .and_then(|row| row.get("children"))
                        .and_then(|held| held.get("blocks")),
                )
            }
        })
    }

    /// The faults of the rows the deployment holds, and of those Bob's device then shows, `rows`
    /// listed in the order he made them.
    fn judged(self, world: &mut World, rows: usize) -> Result<Vec<String>, String> {
        let (listing, listed, field) = self.tables();
        let first = world.socket.rows(listing)?;
        let made = |row: &serde_json::Value| row["_creationTime"].as_f64().unwrap_or(0.0);
        let first = first.iter().min_by(|a, b| made(a).total_cmp(&made(b)));
        let first = first.ok_or("the deployment holds no listing row")?;
        let mut held = world.socket.rows(listed)?;
        held.retain(|row| row["_id"] != first["_id"]);
        held.sort_by(|a, b| made(a).total_cmp(&made(b)));
        let ids: Vec<_> = held.iter().map(|row| &row["_id"]).collect();
        let named: Vec<_> = first[field]["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        let mut faults = Vec::new();
        if ids.len() != rows || named != ids {
            faults.push(format!(
                "the deployment holds {} rows and lists {}, not the {rows} bob made in their order",
                ids.len(),
                named.len()
            ));
        }
        let shown = self.shown(world)?;
        if shown != rows {
            faults.push(format!("bob's device lists {shown} rows, not his {rows}"));
        }
        Ok(faults)
    }
}

/// Bob makes `listed` and its rows after it offline and returns: the faults, none when a push files
/// some of its records and stops, the first carrying the listing row's making with those
/// after it where its list starts empty, no push fails whole, none of his writes is kept refused,
/// and the deployment and his device list each row once in order.
fn halted(pack: &str, program: &str, dir: &Path, listed: Listed) -> Result<Vec<String>, String> {
    let (mut world, ..) = beheld(pack, program, dir)?;
    world.network(1, false)?;
    for at in 0..listed.writes() {
        let [first, after] = listed.calls(at);
        for (name, args) in (at == 0).then_some(first).into_iter().chain([after]) {
            world.call(1, CallKind::Mutation, name, &args)?;
        }
    }
    let from = world.socket.pushes()?.len();
    let sent = |world: &World| world.socket.sent.get("push push").copied().unwrap_or(0);
    let before = sent(&world);
    world.network(1, true)?;
    world.settle_within(ROUNDS)?;
    let pushes = world.socket.pushes()?.split_off(from);
    let answered = u64::try_from(pushes.len()).unwrap_or(u64::MAX);
    let unfiled = (sent(&world) - before).saturating_sub(answered);
    let carried: Vec<(u64, u64)> = pushes
        .iter()
        .map(|push| (count(&push["sent"]), count(&push["answered"])))
        .collect();
    eprintln!(
        "{}",
        serde_json::json!({ "made": listed.name(), "failed whole": unfiled, "carried and answered": carried })
    );
    let mut faults = rejections(&mut world)?;
    let halts = |pushes: &[(u64, u64)]| pushes.iter().any(|(carried, answered)| answered < carried);
    let halted = match listed {
        Listed::Empty => halts(carried.get(..1).unwrap_or_default()),
        Listed::Heavy => carried.len() > 1,
        Listed::Named => halts(&carried),
    };
    if !halted {
        faults.push(format!(
            "bob's pushes carried and were answered {carried:?}, none stopping for room where one should"
        ));
    }
    if unfiled != 0 {
        faults.push(format!("{unfiled} of bob's pushes failed whole, not none"));
    }
    let left = unheard(&world, 1)?;
    if left != 0 {
        faults.push(format!("bob still waits on {left} answers"));
    }
    let writes = usize::try_from(listed.writes()).map_err(|error| error.to_string())?;
    let rows = writes + usize::from(matches!(listed, Listed::Named));
    faults.extend(listed.judged(&mut world, rows)?);
    world.socket.close();
    std::fs::remove_dir_all(dir).ok();
    Ok(faults)
}

/// The faults of [`halted`] at each [`Listed`].
fn halts(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for listed in [Listed::Empty, Listed::Heavy, Listed::Named] {
        let found = halted(pack, program, &dir.join(listed.name()), listed)?;
        faults.extend(
            found
                .into_iter()
                .map(|fault| format!("{}: {fault}", listed.name())),
        );
    }
    Ok(faults)
}

/// The faults of [`drained`] at 1, 5, 20, 100 and 1,000 records beside each [`Other`]: none when
/// each drain keeps every mark and its round trips, crossings, documents and ranges read and bytes,
/// a record, grow at most twofold from each backlog of 20 or more to the next.
fn backlog(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for (other, name) in [
        (Other::Ahead, "ahead"),
        (Other::Beside, "beside"),
        (Other::Lost, "lost"),
        (Other::Elsewhere, "elsewhere"),
    ] {
        let mut per: Vec<(u64, [u64; 6])> = Vec::new();
        for n in [1_usize, 5, 20, 100, 1_000] {
            let (out, mut found) =
                drained(pack, program, &dir.join(format!("{name}-{n}")), n, other)?;
            eprintln!(
                "{}",
                serde_json::json!({
                    "other": name, "records": n, "round trips": out.pushes, "failed whole": out.unfiled,
                    "crossings": out.crossings, "documents read": out.read, "spent read": out.spent, "ranges read": out.ranged,
                    "bytes read": out.bytes, "wire bytes": out.wire, "outcomes": out.outcomes,
                    "window": out.window, "push overlap": out.overlap, "other's keystrokes": out.beside,
                    "ms": out.ms.round(), "plain ms": out.plain_ms.round(),
                })
            );
            faults.append(&mut found);
            let records = u64::try_from(n).unwrap_or(u64::MAX);
            per.push((
                records,
                [
                    out.pushes,
                    out.crossings,
                    out.read,
                    out.ranged,
                    out.bytes,
                    out.wire,
                ],
            ));
        }
        // A lone record may read no document, against which no count is a ratio.
        per.retain(|(records, _)| *records >= 20);
        for pair in per.windows(2) {
            let [(small, few), (large, many)] = pair else {
                continue;
            };
            for (at, unit) in [
                "round trips",
                "crossings",
                "documents read",
                "ranges read",
                "bytes read",
                "wire bytes",
            ]
            .into_iter()
            .enumerate()
            {
                let (Some(few), Some(many)) = (few.get(at), many.get(at)) else {
                    continue;
                };
                if many * small > 2 * few * large {
                    faults.push(format!(
                        "{name}: {few} {unit} drained {small} records and {many} drained {large}, more than twice as many a record"
                    ));
                }
            }
        }
    }
    Ok(faults)
}

/// Device `at` calls `notes:retitle` with `args`, from landing `landed`: what it answered within
/// the turn that took the call, before any reply came ("waiting" for a call its device forwards).
fn retitled(
    world: &mut World,
    at: usize,
    args: &Value,
    landed: Option<i64>,
) -> Result<String, String> {
    Ok(called(world, at, "notes:retitle", args, landed)?.1)
}

/// [`retitled`] of the mutation `name`, with the call's id.
fn called(
    world: &mut World,
    at: usize,
    name: &str,
    args: &Value,
    landed: Option<i64>,
) -> Result<(u32, String), String> {
    let provider = world.peer(at)?.provider;
    called_as(world, (at, provider), name, args, landed)
}

/// [`called`] by the client `provider` of device `at`.
fn called_as(
    world: &mut World,
    (at, provider): (usize, u32),
    name: &str,
    args: &Value,
    landed: Option<i64>,
) -> Result<(u32, String), String> {
    let driven = &mut world.peer_mut(at)?.driven;
    let call = driven.next_call();
    let typed = CallRequest {
        stand: Stand::Provider { provider },
        landed,
        ..request(CallKind::Mutation, name, args)
    };
    driven.drive(vec![CoreInput::Call {
        call,
        request: typed,
    }])?;
    Ok((
        call,
        driven
            .settled(call)
            .map_or_else(|| "waiting".to_owned(), |answer| kind_of(&answer)),
    ))
}

/// What each push since the `from`th sent and answered, by its replica.
fn sent(world: &mut World, from: usize) -> Result<Vec<serde_json::Value>, String> {
    Ok(world
        .socket
        .pushes()?
        .split_off(from)
        .iter()
        .map(|push| {
            serde_json::json!({ "replica": push["replica"], "sent": push["sent"], "answered": push["answered"], "components": push["components"] })
        })
        .collect())
}

fn kind_of(answer: &CoreAnswer) -> String {
    match answer {
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or_default(),
            failure.message
        ),
        _ => "other".to_owned(),
    }
}

/// The note's plain text as the deployment stores it.
fn deployed(world: &mut World, note: &Value) -> Result<String, String> {
    let id = json(note).ok_or("the note's id is no JSON")?;
    world
        .socket
        .rows("notes")?
        .into_iter()
        .find(|row| row["_id"] == id)
        .and_then(|row| row["plain"].as_str().map(str::to_owned))
        .ok_or_else(|| "the deployment holds no text of the note".to_owned())
}

/// A fault for each device, named in `users`, whose watch's latest publication is not the text
/// `deployment`.
fn parted(world: &World, deployment: &str, users: &[&str]) -> Vec<String> {
    users
        .iter()
        .enumerate()
        .filter_map(|(at, user)| {
            let latest = world
                .peers
                .get(at)?
                .driven
                .published
                .as_ref()?
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&TYPED))
                .map(|publication| &publication.answer);
            let shown = match latest {
                Some(Some(CoreAnswer::Returned { value })) => match Value::decode(value).ok() {
                    Some(Value::String(text)) => Some(text),
                    Some(Value::Object(note)) => {
                        match note.get("plain").or_else(|| note.get("text")) {
                            Some(Value::String(text)) => Some(text.clone()),
                            _ => None,
                        }
                    }
                    _ => None,
                },
                _ => None,
            };
            match shown {
                Some(shown) if shown == deployment => None,
                Some(shown) => Some(format!(
                    "{user}'s device shows {shown:?}, not the deployment's text"
                )),
                None => Some(format!("{user}'s device's latest answer is no text")),
            }
        })
        .collect()
}

/// The text device `at`'s watch of `notes:text`, or the plain text of its `notes:whole`, last
/// published.
fn shown_text(world: &World, at: usize) -> Result<String, String> {
    let peer = world.peers.get(at).ok_or("no such device")?;
    peer.driven
        .published
        .as_ref()
        .ok_or("the device keeps no publications")?
        .iter()
        .rev()
        .filter(|publication| publication.subscribers.contains(&TYPED))
        .find_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => match Value::decode(value).ok()? {
                Value::String(text) => Some(text),
                Value::Object(note) => match note.get("plain").or_else(|| note.get("text")) {
                    Some(Value::String(text)) => Some(text.clone()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .ok_or_else(|| format!("device {at}'s note watch published no text"))
}

/// `text` with writer `by`'s mark for `round` typed into its own paragraph, the one at `2 by + 1`,
/// past the first space after column 40, as typeTwo marks it.
fn marked(text: &str, by: usize, round: u32) -> Option<String> {
    let mut paragraphs: Vec<String> = text.split("\n\n").map(str::to_owned).collect();
    let paragraph = paragraphs.get_mut(2 * by + 1)?;
    let cut = 41 + paragraph.get(40..)?.find(' ')?;
    let (head, tail) = paragraph.split_at_checked(cut)?;
    *paragraph = format!("{head}[w{by}r{round}] {tail}");
    Some(paragraphs.join("\n\n"))
}

/// Device `at` holds `blocks:get` of the block row `id`, its answers kept in `published`.
fn hold(world: &mut World, at: usize, id: &Value) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    peer.driven.published = Some(Vec::new());
    peer.driven.drive(vec![CoreInput::Watch {
        watch: TYPED,
        provider,
        request: request(
            CallKind::Query,
            "blocks:get",
            &object(&[("id", id.clone())]),
        ),
        hosted: true,
    }])
}

/// The text device `at` shows of the block it holds: the last answer [`hold`]'s watch published.
fn texted(world: &mut World, at: usize) -> Result<String, String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let published = peer
        .driven
        .published
        .as_ref()
        .ok_or("the device keeps no publications")?;
    let row = published
        .iter()
        .rev()
        .filter(|publication| publication.subscribers.contains(&TYPED))
        .find_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .ok_or_else(|| format!("device {at}'s block watch published no answer"))?;
    match row.get("content") {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Object(content)) => match content.get("text") {
            Some(Value::String(text)) => Ok(text.clone()),
            _ => Err(format!(
                "device {at}'s block content holds no text: {content:?}"
            )),
        },
        other => Err(format!("device {at}'s block holds no content: {other:?}")),
    }
}

/// Both members offline, each typing `keystrokes` into their own block, then back together: the
/// pushes and settles that return made.
fn typed(
    world: &mut World,
    space: &Value,
    blocks: &[Value; 2],
    shown: &mut [String; 2],
    keystrokes: u64,
) -> Result<(Vec<serde_json::Value>, Vec<serde_json::Value>), String> {
    for at in 0..2 {
        world.network(at, false)?;
    }
    for (at, block) in blocks.iter().enumerate() {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        let text = shown.get_mut(at).ok_or("no such block")?;
        for _ in 0..keystrokes {
            let typed = format!("{text}z");
            peer.driven.call(
                CallKind::Mutation,
                "blocks:type",
                &object(&[
                    ("space", space.clone()),
                    ("block", block.clone()),
                    ("text", Value::String(typed.clone())),
                    ("base", Value::String(std::mem::take(text))),
                ]),
            )?;
            *text = typed;
        }
    }
    let pushed = world.socket.pushes()?.len();
    let settled = world.socket.settles()?.len();
    for peer in &mut world.peers {
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
    }
    world.settle_within(ROUNDS)?;
    Ok((
        world.socket.pushes()?.split_off(pushed),
        world.socket.settles()?.split_off(settled),
    ))
}

/// Both members offline, each splitting their own block at its end `splits` times as the demo's
/// editor sends Enter (`blocks:split`), then back together: the pushes that return made.
fn splits(
    world: &mut World,
    space: &Value,
    blocks: &[Value; 2],
    shown: &[String; 2],
    splits: u64,
) -> Result<Vec<serde_json::Value>, String> {
    for at in 0..2 {
        world.network(at, false)?;
    }
    for (at, block) in blocks.iter().enumerate() {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        let text = shown.get(at).ok_or("no such block")?;
        let end = u64::try_from(text.encode_utf16().count()).unwrap_or(u64::MAX);
        for split in 0..splits {
            peer.driven.call(
                CallKind::Mutation,
                "blocks:split",
                &object(&[
                    ("space", space.clone()),
                    ("block", block.clone()),
                    ("key", Value::String(format!("split-{at}-{split}"))),
                    (
                        "at",
                        Value::Float64(f64::from(u32::try_from(end).unwrap_or(u32::MAX))),
                    ),
                    ("type", Value::String("paragraph".to_owned())),
                    ("props", object(&[])),
                    ("base", Value::String(text.clone())),
                ]),
            )?;
        }
    }
    let pushed = world.socket.pushes()?.len();
    for peer in &mut world.peers {
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
    }
    world.settle_within(ROUNDS)?;
    Ok(world.socket.pushes()?.split_off(pushed))
}

/// A failure where the room holds other than both members' blocks and the `splits` each made.
fn unsplit(world: &mut World, space: &Value, splits: u64) -> Result<Option<String>, String> {
    let mut held: Vec<serde_json::Value> = world.socket.rows("blocks")?;
    held.retain(|row| Some(row["space"].clone()) == json(space));
    let held = held.len();
    let made = usize::try_from(2 + 2 * splits).unwrap_or(usize::MAX);
    Ok(
        (held != made)
            .then(|| format!("the room holds {held} blocks after the splits, not {made}")),
    )
}

fn spaced(pack: &str, program: &str, dir: &Path, depth: u64) -> Result<Spaced, String> {
    let dir = dir.join(depth.to_string());
    let (mut world, space, blocks) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<Spaced, String> {
        let mut shown = [String::new(), String::new()];
        let (cold, _) = typed(&mut world, &space, &blocks, &mut shown, 1)?;
        let (pushes, settles) = typed(&mut world, &space, &blocks, &mut shown, depth)?;
        let splits = depth.min(SPLITS);
        let split_pushes = self::splits(&mut world, &space, &blocks, &shown, splits)?;
        let mut out = Spaced {
            depth,
            fewest: (u64::MAX, u64::MAX),
            ..Spaced::default()
        };
        out.cold.0 = u64::try_from(cold.len()).unwrap_or(u64::MAX);
        for push in &cold {
            most(&mut out.cold.1, &push["tabled"]);
        }
        out.split.measure(splits, &split_pushes);
        for push in &pushes {
            out.pushes += 1;
            most(&mut out.most_tables, &push["tabled"]);
            floored(&mut out.beyond, &push["tabled"], count(&push["sent"]));
            out.sent += count(&push["sent"]);
            out.read += count(&push["read"]);
            out.written += count(&push["written"]);
            tables(&mut out.tables, &push["tabled"]);
            components(&mut out.reads, &push["reads"]);
            components(&mut out.components, &push["components"]);
            let called = components(&mut out.crossed, &push["crossed"]);
            out.most.0 = out.most.0.max(called);
            out.fewest.0 = out.fewest.0.min(called);
            let mut met = false;
            for (pair, kind) in [("push-push", "push"), ("push-settle", "settle")] {
                for read in push[kind].as_array().into_iter().flatten() {
                    met = true;
                    *out.conflicts
                        .entry(format!("{pair} {}", read.as_str().unwrap_or("?")))
                        .or_default() += 1;
                }
            }
            out.conflicted += u64::from(met);
            for (segment, ms) in push["segments"].as_object().into_iter().flatten() {
                *out.segments.entry(segment.clone()).or_default() += ms.as_f64().unwrap_or(0.0);
            }
        }
        for settle in &settles {
            let name = settle["name"].as_str().unwrap_or("?");
            *out.jobs.entry(name.to_owned()).or_default() += 1;
            if !name.starts_with(SETTLE) {
                continue;
            }
            out.settles += 1;
            components(&mut out.settle_reads, &settle["reads"]);
            out.settled.0 += count(&settle["read"]);
            out.settled.1 += count(&settle["written"]);
            tables(&mut out.settle_tables, &settle["tabled"]);
            components(&mut out.settle_components, &settle["components"]);
            let called = components(&mut out.settle_crossed, &settle["crossed"]);
            out.most.1 = out.most.1.max(called);
            out.fewest.1 = out.fewest.1.min(called);
        }
        let expected = "z".repeat(usize::try_from(depth + 1).unwrap_or(0));
        out.failures.extend(unsplit(&mut world, &space, splits)?);
        for (at, block) in blocks.iter().enumerate() {
            let row = world
                .socket
                .rows("blocks")?
                .into_iter()
                .find(|row| row["key"].as_str() == block.as_str());
            let text = row
                .as_ref()
                .and_then(|row| row["content"]["text"].as_str())
                .unwrap_or("");
            if text != expected {
                out.failures.push(format!(
                    "member {at}'s block holds {} of {} keystrokes",
                    text.chars().count(),
                    depth + 1
                ));
            }
        }
        out.failures.extend(
            world
                .socket
                .failed
                .iter()
                .map(|failed| format!("{failed:?}")),
        );
        for peer in &world.peers {
            out.failures.extend(peer.traces.iter().cloned());
        }
        Ok(out)
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// F1: Alice types into her block, online, while Bob, who typed into it once so his device holds
/// its fields, follows it: the bytes the deployment hands Bob a keystroke, by the request's kind,
/// once her text holds `length` chars.
fn followed(
    pack: &str,
    program: &str,
    dir: &Path,
    length: usize,
) -> Result<BTreeMap<String, f64>, String> {
    let dir = dir.join(format!("followed-{length}"));
    let (mut world, space, blocks) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<BTreeMap<String, f64>, String> {
        let [block, _] = &blocks;
        let mut shown = "y".repeat(length);
        world.call(
            0,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", block.clone()),
                ("text", Value::String(shown.clone())),
                ("base", Value::String(String::new())),
            ]),
        )?;
        world.settle()?;
        let typed = format!("{shown}b");
        world.call(
            1,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", block.clone()),
                ("text", Value::String(typed.clone())),
                ("base", Value::String(shown)),
            ]),
        )?;
        world.settle()?;
        shown = typed;
        let before = world.socket.handed(BOB)?;
        for _ in 0..FOLLOWED {
            let typed = format!("{shown}z");
            world.call(
                0,
                CallKind::Mutation,
                "blocks:type",
                &object(&[
                    ("space", space.clone()),
                    ("block", block.clone()),
                    ("text", Value::String(typed.clone())),
                    ("base", Value::String(shown)),
                ]),
            )?;
            world.settle()?;
            shown = typed;
        }
        let after = world.socket.handed(BOB)?;
        #[expect(clippy::cast_precision_loss, reason = "bytes of a bench run")]
        Ok(after
            .into_iter()
            .map(|(kind, bytes)| {
                let moved = bytes - before.get(&kind).copied().unwrap_or(0);
                (kind, moved as f64 / FOLLOWED as f64)
            })
            .filter(|(_, bytes)| *bytes > 0.0)
            .collect())
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

fn per(count: u64, of: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts of a bench run, far below 2^52"
    )]
    let ratio = count as f64 / of.max(1) as f64;
    (ratio * 10.0).round() / 10.0
}

fn split(tables: &BTreeMap<String, (u64, u64)>, of: u64) -> serde_json::Value {
    let mut sorted: Vec<_> = tables.iter().collect();
    sorted.sort_by_key(|(_, (read, written))| std::cmp::Reverse(read + written));
    serde_json::Value::Array(
        sorted
            .into_iter()
            .map(|(table, (read, written))| {
                serde_json::json!({ "table": table, "read": per(*read, of), "written": per(*written, of) })
            })
            .collect(),
    )
}

/// The five functions whose calls read the most, a keystroke's share, most first.
fn top(reads: &BTreeMap<String, u64>, of: u64) -> serde_json::Value {
    let mut sorted: Vec<_> = reads.iter().collect();
    sorted.sort_by_key(|(_, read)| std::cmp::Reverse(**read));
    serde_json::Value::Array(
        sorted
            .into_iter()
            .take(5)
            .map(|(name, read)| serde_json::json!({ "call": name, "read": per(*read, of) }))
            .collect(),
    )
}

/// F1 at each of [`LENGTHS`], printed: whether the landing bytes a keystroke stay within 1.6x of
/// the shorter text's at the longer.
fn follows(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let held = |handed: &BTreeMap<String, f64>| -> f64 {
        handed
            .iter()
            .filter(|(kind, _)| LANDINGS.contains(&kind.as_str()))
            .map(|(_, bytes)| bytes)
            .sum()
    };
    let mut measured = Vec::new();
    for length in LENGTHS {
        let handed = followed(pack, program, dir, length)?;
        println!(
            "followed {}",
            serde_json::json!({ "length": length, "keystrokes": FOLLOWED, "landing bytes a keystroke": held(&handed), "bytes by kind a keystroke": handed })
        );
        measured.push(held(&handed));
    }
    Ok(matches!(measured.as_slice(), [one, ten] if *ten <= 1.6 * *one))
}

/// P1, in a fresh world: Alice inserts a block and only her device takes its turns, so her push
/// lands; Bob is handed the commits that moved his page, landing her row and its pair, and the
/// deployment then stops sending his socket transitions. He types into her block, a row another
/// replica minted (storage/ids.md, Settled), so his record waits for the field's chunks
/// (fields/log.yaml, Sown): the deployment hears no push of his while it sends him nothing, and
/// once his socket reopens the keystroke lands with nothing rejected.
fn placed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let dir = dir.join("placed");
    let (mut world, space, _) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<bool, String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        let block = Value::String("placed".to_owned());
        let alone = |world: &mut World, at: usize| -> Result<(), String> {
            for _ in 0..ROUNDS {
                let mut busy = world.serve(at)?;
                let peer = world.peers.get_mut(at).ok_or("no such device")?;
                world.socket.seat(peer.session);
                world.socket.moved(&mut peer.driven)?;
                busy |= !peer.driven.wire.is_empty();
                if !busy {
                    return Ok(());
                }
            }
            Err(format!("device {at} never quieted alone"))
        };
        let drive = |world: &mut World, at: usize, name: &str, args: &Value| {
            let peer = world.peers.get_mut(at).ok_or("no such device")?;
            let call = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, name, args),
            }])
        };
        drive(
            &mut world,
            0,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", page),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("key", block.clone()),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String("ab".to_owned())),
            ]),
        )?;
        alone(&mut world, 0)?;
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        let session = bob.session;
        world.socket.seat(session);
        world.socket.moved(&mut bob.driven)?;
        world.socket.stalled.insert(session);
        world.socket.heard = Some(Vec::new());
        drive(
            &mut world,
            1,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", block),
                ("text", Value::String("abc".to_owned())),
                ("base", Value::String("ab".to_owned())),
            ]),
        )?;
        alone(&mut world, 1)?;
        let pushes = |heard: &[String]| {
            heard
                .iter()
                .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
                .count()
        };
        let stalled = pushes(&world.socket.heard.replace(Vec::new()).unwrap_or_default());
        world.peers.get_mut(1).ok_or("no bob")?.driven.drive(vec![
            CoreInput::Network { online: false },
            CoreInput::Network { online: true },
        ])?;
        world.settle()?;
        let heard = world.socket.heard.take().unwrap_or_default();
        let returned = pushes(&heard);
        let rejected: Vec<serde_json::Value> = heard
            .iter()
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .filter(|frame| frame["type"] == "MutationResponse")
            .flat_map(|frame| {
                frame["result"]["answers"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter(|answer| answer["outcome"] == "rejected")
            .collect();
        println!(
            "placed {}",
            serde_json::json!({ "pushes while stalled": stalled, "pushes after": returned, "rejected": rejected })
        );
        Ok(stalled == 0 && returned > 0 && rejected.is_empty())
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// Device `at`'s last answer to its watch `subscriber`.
fn viewed(world: &World, at: usize, subscriber: u32) -> Option<Value> {
    let published = world.peers.get(at)?.driven.published.as_ref()?;
    let own = published
        .iter()
        .find(|publication| publication.subscribers.contains(&subscriber))?
        .watch;
    let last = published
        .iter()
        .rev()
        .find(|publication| publication.watch == own)?;
    let Some(CoreAnswer::Returned { value }) = &last.answer else {
        return None;
    };
    Value::decode(value).ok()
}

/// The tags device `at`'s page view shows, by its last publication.
fn tags(world: &World, at: usize) -> Option<Vec<String>> {
    let view = viewed(world, at, PAGE)?;
    let tags = view.get("meta")?.get("tags")?.as_array()?;
    Some(
        tags.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

/// T1, in a fresh world: Alice tags the page both members view, then both lose the deployment while
/// their link stays up, and Bob adds a tag (`pages:tag`), a write of the page's `meta` row in its
/// one collaborative field and in no plain one, which Alice's view shows from his frame. Alice
/// alone returns: the deployment's answer is the one she held before, and her view shows its tags
/// without Bob's. Bob then returns, and both views show his tag. With [`Return::Before`] she
/// returns before he tags, and her view never shows his tag until he returns. Whether it held.
fn switched(pack: &str, program: &str, dir: &Path, back: Return) -> Result<bool, String> {
    let dir = dir.join(match back {
        Return::After => "switched",
        Return::Before => "returned",
    });
    let (mut world, space, _) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<bool, String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        for at in 0..2 {
            let peer = world.peers.get_mut(at).ok_or("no such device")?;
            peer.driven.published = Some(Vec::new());
            peer.driven
                .drive(vec![CoreInput::Unwatch { watch: PAGE }])?;
            watch(&mut world, at, &space, &page)?;
        }
        let tag = |tag: &str| {
            object(&[
                ("id", page.clone()),
                ("tag", Value::String(tag.to_owned())),
                ("present", Value::Boolean(true)),
            ])
        };
        world.call(0, CallKind::Mutation, "pages:tag", &tag("landed"))?;
        world.settle()?;
        let views = |world: &World| [tags(world, 0), tags(world, 1)];
        let landed = views(&world);
        for at in 0..2 {
            world.network(at, false)?;
        }
        if back == Return::Before {
            world.network(0, true)?;
        }
        world.loaded(1, CallKind::Mutation, "pages:tag", &tag("away"))?;
        world.settle()?;
        let away = views(&world);
        if back == Return::After {
            world.network(0, true)?;
        }
        let returned = views(&world);
        let deployed: Vec<serde_json::Value> = world
            .socket
            .rows("meta")?
            .into_iter()
            .filter(|row: &serde_json::Value| Some(row["page"].clone()) == json(&page))
            .map(|row| row["tags"].clone())
            .collect();
        world.network(1, true)?;
        let both = views(&world);
        println!(
            "switched {}",
            serde_json::json!({ "alice, bob, landed": landed, "bob tagged away": away, "alice back": returned, "deployment then": deployed, "both back": both })
        );
        let shows = |shown: &[Option<Vec<String>>; 2], wanted: [&[&str]; 2]| {
            shown.iter().zip(wanted).all(|(shown, wanted)| {
                shown.as_ref().is_some_and(|shown| {
                    shown.iter().map(String::as_str).eq(wanted.iter().copied())
                })
            })
        };
        let (one, two): (&[&str], &[&str]) = (&["landed"], &["away", "landed"]);
        if !shows(&landed, [one, one]) || (back == Return::After && !shows(&away, [two, two])) {
            return Err("alice's view never showed the tag bob made away".to_owned());
        }
        Ok(shows(&returned, [one, two]) && shows(&both, [two, two]))
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// Alice comments on the room's page, and both members watch its comments as the demo's page view
/// does (`comments:list`), each publication kept: the comment.
fn discussed(world: &mut World, space: &Value) -> Result<Value, String> {
    let page = within(&mut world.socket, "pages", "space", space)?;
    let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
    for peer in &mut world.peers {
        let provider = peer.provider;
        peer.driven.published = Some(Vec::new());
        peer.driven.drive(vec![CoreInput::Watch {
            watch: COMMENTS,
            provider,
            request: request(
                CallKind::Query,
                "comments:list",
                &object(&[("page", page.clone()), ("paginationOpts", opts.clone())]),
            ),
            hosted: true,
        }])?;
    }
    world.settle()?;
    within(&mut world.socket, "comments", "space", space)
}

/// W1, each part in a fresh world: the room holds three top-level pages and both members watch them
/// as the demo's sidebar does (`pages:children`). Both go away; Bob moves the first page last
/// (`pages:move`), his frame placed on Alice's device; Alice moves the second page after the first,
/// the order her run reads Bob's, and her app opens again. She alone returns, her reconnect's query
/// answers held. The faults: her move pushed before those answers land, and her move waiting still
/// once Bob returned and the deployment, where the first page is in the trash, refused his. Errors,
/// never a listed fault: where she sets the third page's icon instead (`pages:update`), a run that
/// reads no cell of his, that write not pushed and committed while the answers are held; her move
/// not sent in the step that lands them, before any other event reaches her device; her move not
/// committed alone then; and Bob's, once he returns, not committed last. In worlds of
/// [`CROWDS`] lists the deployment trashed the first page before she returned, and each list then
/// answers without it, alone: her wait reading more than twice as many pages a list at the most.
fn waited(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for (name, waits) in [
        ("unread", Waits::Unread),
        ("answered", Waits::Answered),
        ("refused", Waits::Refused),
    ] {
        let dir = dir.join(name);
        std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        faults.extend(waiting(pack, program, &dir, (waits, 1))?);
    }
    let mut read = [0; CROWDS.len()];
    for (pages, lists) in read.iter_mut().zip(CROWDS) {
        let dir = dir.join(format!("lists-{lists}"));
        std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let before = remote::HOLDERS.load(std::sync::atomic::Ordering::Relaxed);
        faults.extend(waiting(pack, program, &dir, (Waits::Dropped, lists))?);
        *pages = remote::HOLDERS.load(std::sync::atomic::Ordering::Relaxed) - before;
    }
    println!(
        "waited {}",
        serde_json::json!({ "lists of the row, answered without it one at a time": CROWDS, "pages read holding it": read })
    );
    let ([few, many], [small, large]) = (read, CROWDS);
    if few == 0 || many * u64::from(small) > 2 * few * u64::from(large) {
        faults.push(format!(
            "alice's wait read {few} pages holding the row at {small} lists that answered without it one at a time and {many} at {large}, more than twice as many a list, or none"
        ));
    }
    Ok(faults)
}

/// Device 0 returns to the deployment, which is slow to answer its queries: the frames its core
/// sent until it quieted. The answers wait in [`World::late`].
fn returning(world: &mut World) -> Result<Vec<serde_json::Value>, String> {
    world.socket.heard = Some(Vec::new());
    world.socket.hearing = Some(world.peers.first().ok_or("no device")?.session);
    world.late = Some((0, "query", Vec::new()));
    let peer = world.peers.first_mut().ok_or("no device")?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    let mut served = 0;
    while world.serve(0)? {
        served += 1;
        if served > 64 {
            return Err("alice's reconnect never quieted with its answers held".to_owned());
        }
    }
    world.socket.hearing = None;
    Ok(world
        .socket
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect())
}

/// The pushes of `function` among `frames`.
fn pushes(frames: &[serde_json::Value], function: &str) -> usize {
    frames
        .iter()
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["records"][0]["n"] == function
        })
        .count()
}

/// `kept` with each transition of several queries as one transition a query: what her device asked
/// of the deployment itself, then each of `frames`' lists in the order she first subscribed it, the
/// order her store returns the pages holding a row in.
fn singly(
    kept: Vec<CoreInput<'static>>,
    frames: &[serde_json::Value],
) -> Result<Vec<CoreInput<'static>>, String> {
    let lists: BTreeMap<u64, u64> = frames
        .iter()
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .flat_map(|frame| frame["modifications"].as_array().into_iter().flatten())
        .filter_map(|asked| {
            let args = asked["args"].to_string();
            let (_, size) = args.split_once("\"numItems\":")?;
            let size = size.split(|at: char| !at.is_ascii_digit()).next()?;
            Some((
                asked["queryId"].as_u64()?,
                u64::MAX - size.parse::<u64>().ok()?,
            ))
        })
        .collect();
    let mut apart = Vec::new();
    for input in kept {
        let CoreInput::Frame { socket, text } = &input else {
            apart.push(input);
            continue;
        };
        let frame: serde_json::Value =
            serde_json::from_str(text).map_err(|error| error.to_string())?;
        let mut changes = match frame["modifications"].as_array() {
            Some(changes) if frame["type"] == "Transition" && changes.len() > 1 => changes.clone(),
            _ => {
                apart.push(input);
                continue;
            }
        };
        changes.sort_by_key(|change| {
            change["queryId"]
                .as_u64()
                .and_then(|query| lists.get(&query))
        });
        for (at, change) in changes.into_iter().enumerate() {
            let mut one = frame.clone();
            if at > 0 {
                one["startVersion"] = frame["endVersion"].clone();
            }
            one["modifications"] = serde_json::json!([change]);
            apart.push(CoreInput::Frame {
                socket: *socket,
                text: one.to_string().into(),
            });
        }
    }
    Ok(apart)
}

/// What Alice's run reads of the memo Bob deleted or padded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unseen {
    /// Nothing: she labels the memo beside it.
    Unread,
    /// A `get` that finds it gone.
    Gone,
    /// The row she labels with no read of it.
    Written,
    /// The row she labels with no read of it, which the deployment moved to another vault, so no
    /// list answers with it.
    Withdrawn,
    /// The row she pads over with no read of it, his pad no longer shown.
    Overwritten,
    /// The row he padded, which she deletes, so nothing of it is shown.
    Removed,
}

impl Unseen {
    /// Whether a cell of Bob's shows on a row her run read, once it ran.
    const fn waits(self) -> bool {
        matches!(self, Self::Gone | Self::Written | Self::Withdrawn)
    }
}

/// The number, label and pad of each memo the deployment holds, a pad past a line as its length.
fn memo_texts(world: &mut World) -> Result<Vec<serde_json::Value>, String> {
    let mut rows = world.socket.rows("memos")?;
    rows.sort_by_key(|row| row["n"] == 1.0);
    Ok(rows
        .iter()
        .map(|row| {
            let long = row["pad"].as_str().filter(|pad| pad.len() > 100);
            let pad = long.map_or_else(|| row["pad"].clone(), |pad| pad.len().into());
            serde_json::json!([row["n"], row["label"], pad])
        })
        .collect())
}

/// W2, each part in a fresh world: both members list a vault's two memos, and both go away. Bob
/// deletes the first memo, or pads it, and Alice's run finds it gone, or labels it with no read;
/// she alone returns, her reconnect's query answers held, then landed one at a time. The fault: her
/// write pushed before those answers land. Errors, never a listed fault: a write that leaves no cell
/// of his shown (of the memo beside it alone, of the pad he wrote, or a delete of the memo he padded)
/// not pushed while they are held, or any of the five not landed once they land. In worlds of
/// [`GROWN`] lists and pads, what her waits decode of the memo's kept copy to learn whether a cell of
/// his shows: more a list, or any more a byte of pad.
fn unseen(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let at = (pack, program, dir);
    let mut faults = Vec::new();
    for part in [
        ("unread", Unseen::Unread),
        ("gone", Unseen::Gone),
        ("written", Unseen::Written),
        ("overwritten", Unseen::Overwritten),
        ("removed", Unseen::Removed),
    ] {
        faults.extend(unseeing(at, part, (1, 0))?);
    }
    for part in [
        ("withdrawn", Unseen::Withdrawn),
        ("overwritten", Unseen::Overwritten),
    ] {
        let mut decoded = [0; GROWN.len()];
        let mut holders = [0; GROWN.len()];
        let count = || {
            [&remote::STANDINGS, &remote::HOLDERS]
                .map(|counter| counter.load(std::sync::atomic::Ordering::Relaxed))
        };
        for ((bytes, pages), grown) in decoded.iter_mut().zip(&mut holders).zip(GROWN) {
            let [stood, held] = count();
            faults.extend(unseeing(at, part, grown)?);
            [*bytes, *pages] = count();
            *bytes -= stood;
            *pages -= held;
        }
        println!(
            "unseen {}",
            serde_json::json!({ "alice's run": part.0, "lists, bytes of pad": GROWN, "pages holding the memo": holders, "bytes of the memo's kept copy her waits decoded": decoded })
        );
        let ([base, listed, padded], [(few, _), (many, _), _]) = (decoded, GROWN);
        if base == 0 || listed * u64::from(few) > 2 * base * u64::from(many) || padded > base {
            faults.push(format!(
                "{}: alice's waits decoded {decoded:?} bytes of the memo's kept copy at {GROWN:?} lists and bytes of pad: more than twice as many a list, more with the pad, or none",
                part.0
            ));
        }
    }
    Ok(faults)
}

/// One world of [`unseen`], of `lists` lists of the memos, the first landed with `pad` bytes.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: both away, his write, her run, her return, its five parts"
)]
fn unseeing(
    at: (&str, &str, &Path),
    (name, unseen): (&str, Unseen),
    (lists, pad): (u32, usize),
) -> Result<Option<String>, String> {
    let (mut world, [vault, other], [memo, beside]) =
        super::moved::pair(at, &format!("{name}-{lists}-{pad}"))?;
    let ran = (|| -> Result<Option<String>, String> {
        for peer in &mut world.peers {
            for at in 0..lists {
                peer.driven.drive(vec![CoreInput::Watch {
                    watch: if at == 0 { LISTED } else { CROWDED + at },
                    provider: peer.provider,
                    request: request(
                        CallKind::Query,
                        "vaults:memos",
                        &object(&[
                            ("vault", Value::String(vault.clone())),
                            ("view", Value::Float64(f64::from(at))),
                        ]),
                    ),
                    hosted: true,
                }])?;
            }
        }
        let to = |memo: &String, field: &str, text: &str| {
            object(&[
                ("vault", Value::String(vault.clone())),
                ("memo", Value::String(memo.clone())),
                ("to", object(&[(field, Value::String(text.to_owned()))])),
            ])
        };
        if pad > 0 {
            let landed = to(&memo, "pad", &"p".repeat(pad));
            world.loaded(0, CallKind::Mutation, "vaults:given", &landed)?;
        }
        if unseen == Unseen::Withdrawn {
            super::moved::another(&mut world, &other)?;
        }
        world.settle()?;
        for at in 0..2 {
            world.network(at, false)?;
        }
        let discard = || {
            (
                "vaults:discard",
                object(&[("memo", Value::String(memo.clone()))]),
            )
        };
        let (his, given) = match unseen {
            Unseen::Unread | Unseen::Gone => discard(),
            Unseen::Written | Unseen::Withdrawn | Unseen::Overwritten | Unseen::Removed => {
                ("vaults:given", to(&memo, "pad", "his"))
            }
        };
        world.loaded(1, CallKind::Mutation, his, &given)?;
        world.settle()?;
        let (hers, given) = match unseen {
            Unseen::Unread => ("vaults:given", to(&beside, "label", "hers")),
            Unseen::Written | Unseen::Withdrawn => ("vaults:given", to(&memo, "label", "hers")),
            Unseen::Overwritten => ("vaults:given", to(&memo, "pad", "hers")),
            Unseen::Removed => discard(),
            Unseen::Gone => (
                "vaults:noted",
                object(&[
                    ("memo", Value::String(memo.clone())),
                    ("beside", Value::String(beside.clone())),
                ]),
            ),
        };
        let answer = world.loaded(0, CallKind::Mutation, hers, &given)?;
        if unseen == Unseen::Gone && answer != Some(Value::String("alone".to_owned())) {
            return Err(format!(
                "the scenario never stood: alice's run found the memo bob deleted: {answer:?}"
            ));
        }
        world.settle()?;
        if unseen == Unseen::Withdrawn {
            super::moved::place(&mut world, &other)?;
        }
        let before = memo_texts(&mut world)?;
        let frames = returning(&mut world)?;
        let early = pushes(&frames, hers);
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        if kept.is_empty() {
            return Err("the scenario never stood: no query answer was held".to_owned());
        }
        let holding = memo_texts(&mut world)?;
        let alice = world.peers.first_mut().ok_or("no device")?;
        for answer in singly(kept, &frames)? {
            alice.driven.drive(vec![answer])?;
        }
        world.settle()?;
        let landed = memo_texts(&mut world)?;
        println!(
            "unseen {}",
            serde_json::json!({ "alice's run": name, "lists": lists, "pad": pad, "her answer": format!("{answer:?}"), "pushes before the answers": early, "the memos, answers held": holding, "answers landed": landed })
        );
        if landed == before {
            return Err(format!("{name}: alice's write never landed"));
        }
        match (unseen.waits(), early) {
            (false, 0) => Err(format!(
                "{name}: alice's write, which left no cell of bob's shown on a row it read, waited"
            )),
            (false, _) | (true, 0) => Ok(None),
            _ => Ok(Some(format!(
                "{name}: alice pushed her write before her reconnect's query answers landed: {early} pushes, memos {holding:?}"
            ))),
        }
    })();
    world.socket.close();
    ran
}

/// One world of [`waited`].
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: both away, his move, her write, her return, his return"
)]
fn waiting(
    pack: &str,
    program: &str,
    dir: &Path,
    (waits, lists): (Waits, u32),
) -> Result<Vec<String>, String> {
    let iconed = waits == Waits::Unread;
    let (mut world, space, _) = space(pack, program, dir, 0)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut after = within(&mut world.socket, "pages", "space", &space)?;
        for title in ["first", "second", "third"] {
            world.call(
                0,
                CallKind::Mutation,
                "pages:create",
                &object(&[
                    ("space", space.clone()),
                    ("parent", Value::Null),
                    ("after", after),
                    ("title", Value::String(title.to_owned())),
                ]),
            )?;
            after = within(
                &mut world.socket,
                "pages",
                "text",
                &Value::String(title.to_owned()),
            )?;
        }
        let titled = |world: &mut World, title: &str| {
            within(
                &mut world.socket,
                "pages",
                "text",
                &Value::String(title.to_owned()),
            )
        };
        let [first, second, third] = [
            titled(&mut world, "first")?,
            titled(&mut world, "second")?,
            titled(&mut world, "third")?,
        ];
        let watch = |world: &mut World, device: usize| -> Result<(), String> {
            world.peer_mut(device)?.driven.published = Some(Vec::new());
            for at in 0..lists {
                let peer = world.peer_mut(device)?;
                let asked = CoreInput::Watch {
                    watch: if at == 0 { LISTED } else { CROWDED + at },
                    provider: peer.provider,
                    request: request(
                        CallKind::Query,
                        "pages:children",
                        &object(&[
                            ("space", space.clone()),
                            ("parent", Value::Null),
                            (
                                "paginationOpts",
                                object(&[
                                    ("numItems", Value::Float64(f64::from(256 - at))),
                                    ("cursor", Value::Null),
                                ]),
                            ),
                        ]),
                    ),
                    hosted: true,
                };
                peer.driven.drive(vec![asked])?;
                world.settle()?;
            }
            Ok(())
        };
        for device in 0..2 {
            watch(&mut world, device)?;
        }
        let views = |world: &World| {
            [0, 1].map(|at| {
                viewed(world, at, LISTED)
                    .and_then(page_rows)
                    .map_or_else(Vec::new, |rows| {
                        rows.iter()
                            .filter_map(|row| match row.get("text") {
                                Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                    })
            })
        };
        let deployed = |world: &mut World| -> Result<Vec<String>, String> {
            let mut rows: Vec<serde_json::Value> = world
                .socket
                .rows("pages")?
                .into_iter()
                .filter(|row| Some(row["space"].clone()) == json(&space))
                .collect();
            rows.sort_by(|a, b| a["order"].as_str().cmp(&b["order"].as_str()));
            Ok(rows
                .iter()
                .filter_map(|row| row["text"].as_str())
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .collect())
        };
        let ordered = |world: &mut World| -> Result<[serde_json::Value; 2], String> {
            let rows = world.socket.rows("pages")?;
            Ok(["first", "second"].map(|title| {
                rows.iter()
                    .find(|row: &&serde_json::Value| row["text"] == title)
                    .map_or(serde_json::Value::Null, |row| row["order"].clone())
            }))
        };
        let landed = deployed(&mut world)?;
        let before = ordered(&mut world)?;
        for at in 0..2 {
            world.network(at, false)?;
        }
        let moved = |id: &Value, after: &Value| {
            object(&[
                ("id", id.clone()),
                ("parent", Value::Null),
                ("after", after.clone()),
            ])
        };
        world.loaded(1, CallKind::Mutation, "pages:move", &moved(&first, &third))?;
        world.settle()?;
        let shown = views(&world);
        let written = if iconed {
            world.loaded(
                0,
                CallKind::Mutation,
                "pages:update",
                &object(&[("id", third), ("icon", Value::String("i".to_owned()))]),
            )?
        } else {
            world.loaded(0, CallKind::Mutation, "pages:move", &moved(&second, &first))?
        };
        world.settle()?;
        world.restart_between(0, false, &|_| Ok(()))?;
        watch(&mut world, 0)?;
        world.settle()?;
        let away = views(&world);
        if waits == Waits::Dropped {
            world
                .socket
                .write("pages:trash", &serde_json::json!({ "id": json(&first) }))?;
        }
        let frames = returning(&mut world)?;
        let asked: Vec<&str> = frames
            .iter()
            .filter(|frame| frame["type"] == "ModifyQuerySet")
            .flat_map(|frame| frame["modifications"].as_array().into_iter().flatten())
            .filter_map(|modification| modification["udfPath"].as_str())
            .collect();
        let (early, unread) = (
            pushes(&frames, "pages:move"),
            pushes(&frames, "pages:update"),
        );
        let holding = ordered(&mut world)?;
        let icon = world
            .socket
            .rows("pages")?
            .into_iter()
            .find(|row: &serde_json::Value| row["text"] == "third")
            .map_or(serde_json::Value::Null, |row| row["icon"].clone());
        let mut freed = 0;
        if waits == Waits::Refused {
            world.socket.heard = Some(Vec::new());
            world.socket.hearing = Some(world.peers.first().ok_or("no device")?.session);
            world
                .socket
                .write("pages:trash", &serde_json::json!({ "id": json(&first) }))?;
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            bob.online = true;
            bob.driven
                .drive(vec![CoreInput::Network { online: true }])?;
            while world.serve(0)? | world.serve(1)? {}
            freed = world
                .socket
                .heard
                .take()
                .unwrap_or_default()
                .iter()
                .filter(|text| text.contains("embedded:push"))
                .count();
            world.socket.hearing = None;
        }
        let kept = world.late.take().map_or_else(Vec::new, |(_, _, kept)| kept);
        let held = kept.len();
        let peer = world.peers.first_mut().ok_or("no device")?;
        for answer in if lists == 1 {
            vec![kept]
        } else {
            singly(kept, &frames)?
                .into_iter()
                .map(|one| vec![one])
                .collect()
        } {
            peer.driven.drive(answer)?;
        }
        let released = peer
            .driven
            .wire
            .iter()
            .filter(|effect| {
                matches!(effect, CoreEffect::Send { message, .. } if message.contains("embedded:push"))
            })
            .count();
        world.settle()?;
        let alone = deployed(&mut world)?;
        let back = ordered(&mut world)?;
        let returned = views(&world);
        world.network(1, true)?;
        let both = deployed(&mut world)?;
        let last = ordered(&mut world)?;
        let ended = views(&world);
        let revised = world.call(
            0,
            CallKind::Query,
            "rev:list",
            &paginated(&[("id", second)]),
        )?;
        let refused: Vec<String> = page_rows(revised)
            .unwrap_or_default()
            .iter()
            .filter(|row| row.get("status") == Some(&Value::String("rejected".to_owned())))
            .map(|row| format!("{:?}", row.get("error")))
            .collect();
        println!(
            "waited {}",
            serde_json::json!({
                "deployment before": landed,
                "bob moved first last, alice, bob": shown,
                "alice's write": if iconed { "icon" } else { "move" },
                "alice's write answered": written.is_some(),
                "alice moved second after first, alice, bob": away,
                "alice back, queries she asked": asked,
                "alice back, answers held": held,
                "bob's move refused, her pushes before the answers": freed,
                "alice back, pushes as the answers land": released,
                "alice back, move and icon pushes before the answers": [early, unread],
                "first's and second's order, answers held": holding,
                "third's icon, answers held": icon,
                "deployment, alice back": alone,
                "alice back, alice, bob": returned,
                "deployment, both back": both,
                "both back, alice, bob": ended,
                "alice's rejected revisions of second": refused,
                "first's and second's order: before, alice back, both back": [before, back, last],
            })
        );
        if landed != ["first", "second", "third"] || shown[0] != ["second", "third", "first"] {
            return Err(format!(
                "the scenario never stood: deployment {landed:?}, alice shown {:?}",
                shown[0]
            ));
        }
        if held == 0 {
            return Err(
                "the scenario never stood: alice's reconnect asked no query answer to hold"
                    .to_owned(),
            );
        }
        if iconed {
            return if unread == 0 || icon != "i" || holding != before {
                Err(format!(
                    "alice's icon, which read no cell of bob's, was not pushed and committed while her reconnect's answers were held: {unread} pushes, third's icon {icon}, first's and second's order {before:?} -> {holding:?}"
                ))
            } else {
                Ok(Vec::new())
            };
        }
        let mut faults = Vec::new();
        if early > 0 || holding != before {
            faults.push(format!(
                "alice pushed her move before her reconnect's query answers landed: {early} pushes, first's and second's order {before:?} -> {holding:?}"
            ));
        }
        if waits == Waits::Refused {
            if freed == 0 && early == 0 {
                faults.push(
                    "alice's move still waited once the deployment refused the move it read"
                        .to_owned(),
                );
            }
            return Ok(faults);
        }
        if released == 0 && early == 0 {
            return Err(
                "alice's move did not leave in the step that landed her answers, but waited on another event"
                    .to_owned(),
            );
        }
        if waits == Waits::Dropped {
            return Ok(faults);
        }
        if back[0] != before[0] || back[1] == before[1] {
            return Err(format!(
                "alice's move did not commit alone once her answers landed: first's and second's order {before:?} -> {back:?}, {alone:?}"
            ));
        }
        if both != ["second", "third", "first"] || last[0] == back[0] || !refused.is_empty() {
            return Err(format!(
                "bob's move did not commit last: the deployment ends {both:?}, first's order {:?} -> {:?}, alice's rejected revisions {refused:?}",
                back[0], last[0]
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// T1 of a count, in a fresh world: both members hold a comment and lose the deployment. Alice's
/// app is in the background while Bob makes the reactions `made` to it (`comments:react`), so his
/// link hands her them at once when she is in front again. Alice alone returns, to the answer she
/// held, and shows its count. Bob, still away, reacts, which her list never shows until he returns
/// and it lands. Whether it held, and the watches her return ran.
fn reacted(pack: &str, program: &str, dir: &Path, made: &[f64]) -> Result<(bool, u64), String> {
    let (mut world, space, _) = space(pack, program, dir, 0)?;
    let ran = (|| -> Result<(bool, u64), String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        world.socket.write(
            "comments:create",
            &serde_json::json!({ "space": json(&space), "page": json(&page), "body": "c" }),
        )?;
        world.settle()?;
        let comment = discussed(&mut world, &space)?;
        let react =
            |delta: f64| object(&[("id", comment.clone()), ("delta", Value::Float64(delta))]);
        let views = |world: &World| {
            [0, 1].map(
                |at| match page_rows(viewed(world, at, COMMENTS)?)?.as_slice() {
                    [row] => match row.get("reactions") {
                        Some(Value::Float64(reactions)) => Some(*reactions),
                        _ => None,
                    },
                    _ => None,
                },
            )
        };
        let runs = |world: &World| {
            world
                .peers
                .first()
                .map_or(0, |peer| peer.driven.core.watch_runs())
        };
        for at in 0..2 {
            world.network(at, false)?;
        }
        if !made.is_empty() {
            world.background(0)?;
            let peer = world.peers.get_mut(1).ok_or("no such device")?;
            let calls = made
                .iter()
                .map(|delta| CoreInput::Call {
                    call: peer.driven.next_call(),
                    request: request(CallKind::Mutation, "comments:react", &react(*delta)),
                })
                .collect();
            peer.driven.drive(calls)?;
            world.settle()?;
            world.foreground(0)?;
            world.settle()?;
        }
        let away = views(&world);
        let before = runs(&world);
        world.network(0, true)?;
        let ran = runs(&world) - before;
        let returned = views(&world);
        world.loaded(1, CallKind::Mutation, "comments:react", &react(1.0))?;
        world.settle()?;
        let still = views(&world);
        world.network(1, true)?;
        let both = views(&world);
        println!(
            "reacted {}",
            serde_json::json!({ "made away": made, "alice, bob, away": away, "alice back": returned, "watches her return ran": ran, "bob reacts": still, "both back": both })
        );
        let sum: f64 = made.iter().sum();
        let held = away == [Some(sum); 2]
            && returned == [Some(0.0), Some(sum)]
            && still == [Some(0.0), Some(sum + 1.0)]
            && both == [Some(sum + 1.0); 2];
        Ok((held, ran))
    })();
    world.socket.close();
    ran
}

/// The text device `at`'s page view last showed of the block keyed `key`, `None` when it lists no
/// such block.
fn listed(world: &World, at: usize, key: &Value) -> Result<Option<String>, String> {
    let published = world
        .peers
        .get(at)
        .and_then(|peer| peer.driven.published.as_ref())
        .ok_or("the device keeps no publications")?;
    let own = published
        .iter()
        .find(|publication| publication.subscribers.contains(&BLOCKS))
        .ok_or("the page view published nothing")?
        .watch;
    let rows = shown(world, at, own).ok_or("the page view shows no list")?;
    let Some(row) = rows.iter().find(|row| row.get("key") == Some(key)) else {
        return Ok(None);
    };
    match row.get("content") {
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(Value::Object(content)) => match content.get("text") {
            Some(Value::String(text)) => Ok(Some(text.clone())),
            _ => Err(format!("the block's content holds no text: {content:?}")),
        },
        other => Err(format!("the listed block holds no content: {other:?}")),
    }
}

/// In a fresh world both members lose the deployment while their link stays up: Alice types into
/// her block, Bob removes it, which hides it on her device by his frame, and the deployment locks
/// the page, so his removal is refused once he returns alone and his device takes its record back.
/// The faults, none when Alice, still away, then sees her block with what she typed.
fn undeleted(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let dir = dir.join("undeleted");
    let (mut world, space, [hers, _]) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        for at in 0..2 {
            let peer = world.peers.get_mut(at).ok_or("no such device")?;
            peer.driven.published = Some(Vec::new());
            peer.driven
                .drive(vec![CoreInput::Unwatch { watch: BLOCKS }])?;
            watch(&mut world, at, &space, &page)?;
        }
        for at in 0..2 {
            world.network(at, false)?;
        }
        world.loaded(
            0,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", hers.clone()),
                ("text", Value::String("typed away".to_owned())),
                ("base", Value::String(String::new())),
            ]),
        )?;
        world.settle()?;
        let typed = [listed(&world, 0, &hers)?, listed(&world, 1, &hers)?];
        world.loaded(
            1,
            CallKind::Mutation,
            "blocks:remove",
            &object(&[("blocks", Value::Array(vec![hers.clone()]))]),
        )?;
        world.settle()?;
        let hidden = listed(&world, 0, &hers)?;
        let alice = world.renewed(&world.peers.first().ok_or("no alice")?.token);
        let locked = serde_json::json!({
            "type": "Mutation",
            "requestId": 0,
            "udfPath": "pages:lock",
            "args": [{ "id": json(&page).ok_or("no page id")?, "locked": true }],
        });
        world.socket.read_as(Some(&alice), &locked.to_string())?;
        world.network(1, true)?;
        let kept = world
            .socket
            .rows("blocks")?
            .iter()
            .any(|row| row["key"].as_str() == hers.as_str());
        let again = listed(&world, 0, &hers)?;
        println!(
            "undeleted {}",
            serde_json::json!({ "alice, bob, typed": typed, "alice, removed": hidden, "deployment kept it": kept, "alice, refused": again })
        );
        let wanted = Some("typed away");
        if typed.iter().any(|text| text.as_deref() != wanted) || hidden.is_some() || !kept {
            return Err(
                "the removal never hid what both devices showed typed, or the deployment ran it"
                    .to_owned(),
            );
        }
        Ok((again.as_deref() != wanted)
            .then(|| {
                format!(
                    "alice's device shows {again:?} of the block bob's refused removal gave back"
                )
            })
            .into_iter()
            .collect())
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// The reactions device `at`'s comment list shows, one a comment.
fn reactions(world: &World, at: usize) -> Option<Vec<f64>> {
    page_rows(viewed(world, at, COMMENTS)?)?
        .iter()
        .map(|row| match row.get("reactions") {
            Some(Value::Float64(reactions)) => Some(*reactions),
            _ => None,
        })
        .collect()
}

/// T1's orders, in a fresh world: Bob stays offline and reacts to a comment Alice's list answered.
/// She loses the deployment and returns, lets her list go and opens it again, and returns once more
/// after the deployment removed the comment. Whether each showed what it should, and whether the
/// first reaction read the pages holding the comment and the second none.
fn ordered(pack: &str, program: &str, dir: &Path) -> Result<(bool, bool), String> {
    let (mut world, space, _) = space(pack, program, dir, 0)?;
    let ran = (|| -> Result<(bool, bool), String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        world.socket.write(
            "comments:create",
            &serde_json::json!({ "space": json(&space), "page": json(&page), "body": "c" }),
        )?;
        world.settle()?;
        let comment = discussed(&mut world, &space)?;
        let reaction = object(&[("id", comment.clone()), ("delta", Value::Float64(1.0))]);
        world.network(1, false)?;
        let mut read = Vec::new();
        for _ in 0..2 {
            let before = storage::PAGES.load(std::sync::atomic::Ordering::Relaxed);
            world.loaded(1, CallKind::Mutation, "comments:react", &reaction)?;
            world.settle()?;
            read.push(storage::PAGES.load(std::sync::atomic::Ordering::Relaxed) - before);
        }
        let mut shown = vec![reactions(&world, 0)];
        world.network(0, false)?;
        shown.push(reactions(&world, 0));
        world.network(0, true)?;
        shown.push(reactions(&world, 0));
        let peer = world.peers.first_mut().ok_or("no alice")?;
        peer.driven
            .drive(vec![CoreInput::Unwatch { watch: COMMENTS }])?;
        world.settle()?;
        world.loaded(1, CallKind::Mutation, "comments:react", &reaction)?;
        world.settle()?;
        discussed(&mut world, &space)?;
        shown.push(reactions(&world, 0));
        world.network(0, false)?;
        shown.push(reactions(&world, 0));
        world.socket.write(
            "comments:remove",
            &serde_json::json!({ "id": json(&comment) }),
        )?;
        world.network(0, true)?;
        shown.push(reactions(&world, 0));
        println!(
            "ordered {}",
            serde_json::json!({ "bob reacts twice; alice offline; back; list reopened; offline; back, the comment removed": shown, "pages read a reaction": read })
        );
        let held = shown
            == [
                Some(vec![0.0]),
                Some(vec![2.0]),
                Some(vec![0.0]),
                Some(vec![0.0]),
                Some(vec![3.0]),
                Some(Vec::new()),
            ];
        Ok((held, matches!(read.as_slice(), [1, 0])))
    })();
    world.socket.close();
    ran
}

/// The cells every room of this process has placed.
fn cells_placed() -> u64 {
    storage::room::WORK.get(2).map_or(0, |placed| {
        placed.load(std::sync::atomic::Ordering::Relaxed)
    })
}

/// T1's reads and reopen, in a fresh world: Alice holds a comment in [`LISTS`] lists and returns
/// from a lost connection whose answers the deployment is slow to send, Bob, still offline, reacting
/// twice meanwhile. The answers then come, and her app opens again. Whether her device placed one
/// cell a reaction before they came, the first reading each list and the second none, and whether
/// her list showed the deployment's count after each.
fn awaited(pack: &str, program: &str, dir: &Path) -> Result<(bool, bool), String> {
    let (mut world, space, _) = space(pack, program, dir, 0)?;
    let ran = (|| -> Result<(bool, bool), String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        world.socket.write(
            "comments:create",
            &serde_json::json!({ "space": json(&space), "page": json(&page), "body": "c" }),
        )?;
        world.settle()?;
        let comment = discussed(&mut world, &space)?;
        let alice = world.peers.first_mut().ok_or("no alice")?;
        let provider = alice.provider;
        let lists = (1..LISTS)
            .map(|at| CoreInput::Watch {
                watch: COMMENTS + 1000 + at,
                provider,
                request: request(
                    CallKind::Query,
                    "comments:list",
                    &object(&[
                        ("page", page.clone()),
                        (
                            "paginationOpts",
                            object(&[
                                ("numItems", Value::Float64(f64::from(at))),
                                ("cursor", Value::Null),
                            ]),
                        ),
                    ]),
                ),
                hosted: true,
            })
            .collect();
        alice.driven.drive(lists)?;
        world.settle()?;
        world.network(1, false)?;
        world.network(0, false)?;
        world.late = Some((0, "query", Vec::new()));
        let alice = world.peers.first_mut().ok_or("no alice")?;
        alice.online = true;
        alice
            .driven
            .drive(vec![CoreInput::Network { online: true }])?;
        while world.serve(0)? | world.serve(1)? {}
        let reaction = object(&[("id", comment), ("delta", Value::Float64(1.0))]);
        let mut read = Vec::new();
        let mut placed = Vec::new();
        for _ in 0..2 {
            let before = storage::PAGES.load(std::sync::atomic::Ordering::Relaxed);
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            let call = bob.driven.next_call();
            bob.driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "comments:react", &reaction),
            }])?;
            let mut cells = 0;
            loop {
                let before = cells_placed();
                let alice = world.serve(0)?;
                cells += cells_placed() - before;
                if !(world.serve(1)? | alice) {
                    break;
                }
            }
            let bob = world.peers.get_mut(1).ok_or("no bob")?;
            if !matches!(bob.driven.settled(call), Some(CoreAnswer::Returned { .. })) {
                return Err("bob's reaction did not return".to_owned());
            }
            read.push(storage::PAGES.load(std::sync::atomic::Ordering::Relaxed) - before);
            placed.push(cells);
        }
        let mut shown = vec![reactions(&world, 0)];
        let (_, _, late) = world.late.take().ok_or("nothing was late")?;
        world
            .peers
            .first_mut()
            .ok_or("no alice")?
            .withheld
            .extend(late);
        world.settle()?;
        shown.push(reactions(&world, 0));
        world.relaunched(0, true, &mut |mut driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
        discussed(&mut world, &space)?;
        shown.push(reactions(&world, 0));
        println!(
            "awaited {}",
            serde_json::json!({ "bob reacts twice; the answers come; the app opens again": shown, "cells alice placed a reaction": placed, "pages read a reaction": read })
        );
        Ok((
            placed == [1, 1]
                && read == [u64::from(LISTS), 0]
                && matches!(shown.as_slice(), [_, Some(back), _] if *back == [0.0]),
            matches!(shown.last(), Some(Some(reopened)) if *reopened == [0.0]),
        ))
    })();
    world.socket.close();
    ran
}

/// R1, in a fresh world: Bob goes offline and Alice moves her block under his on the deployment.
/// Bob removes his block, which on his device drops it alone, and types into hers twice; once he
/// returns, the deployment's run of his removal drops her block with his, so both keystrokes are
/// refused. His device keeps each as a `rejected` revision of the block, over the copy that landed
/// before the delete, so the page's newest carries the text he typed last: neither the removal's
/// settlement nor his first keystroke's takes the block's held field from the keystroke after it.
fn nested(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let dir = dir.join("nested");
    let (mut world, space, [hers, _]) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<bool, String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        let bob = world.peers.get(1).ok_or("no bob")?.session;
        world.network(1, false)?;
        world.socket.stalled.insert(bob);
        let alice = world.renewed(&world.peers.first().ok_or("no alice")?.token);
        let moved = serde_json::json!({
            "type": "Mutation",
            "requestId": 0,
            "udfPath": "blocks:move",
            "args": [{ "block": "block-0", "parent": "block-1", "after": null }],
        });
        world.socket.read_as(Some(&alice), &moved.to_string())?;
        world.loaded(
            1,
            CallKind::Mutation,
            "blocks:remove",
            &object(&[(
                "blocks",
                Value::Array(vec![Value::String("block-1".to_owned())]),
            )]),
        )?;
        world.loaded(
            1,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", hers.clone()),
                ("text", Value::String("nested".to_owned())),
                ("base", Value::String(String::new())),
            ]),
        )?;
        world.loaded(
            1,
            CallKind::Mutation,
            "blocks:type",
            &object(&[
                ("space", space.clone()),
                ("block", hers.clone()),
                ("text", Value::String("nested again".to_owned())),
                ("base", Value::String("nested".to_owned())),
            ]),
        )?;
        world.socket.stalled.remove(&bob);
        world.network(1, true)?;
        let newest = world.call(1, CallKind::Query, "rev:newest", &object(&[("id", page)]))?;
        let kept = super::oracle::rejected(&newest).is_some()
            && newest.get("table").and_then(Value::as_str) == Some("blocks")
            && format!("{:?}", newest.get("value")).contains("nested again");
        println!(
            "nested {}",
            serde_json::json!({ "newest revision": format!("{newest:?}").chars().take(600).collect::<String>(), "kept with its text": kept })
        );
        Ok(kept)
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// R2, in a fresh world of `n` blocks Alice inserted: Bob goes offline and removes them all in one
/// call while Alice locks their page on the deployment, so once he returns the deployment refuses
/// the removal and his device archives each block it named. What the archives decoded of the
/// write's record: whether the deployment kept every block, and the images decoded.
fn archived(pack: &str, program: &str, dir: &Path, n: usize) -> Result<(bool, u64), String> {
    let dir = dir.join(format!("archived-{n}"));
    let (mut world, space, _) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<(bool, u64), String> {
        let page = within(&mut world.socket, "pages", "space", &space)?;
        let keys: Vec<Value> = (0..n)
            .map(|at| Value::String(format!("removed-{at}")))
            .collect();
        for key in &keys {
            world.call(
                0,
                CallKind::Mutation,
                "blocks:insert",
                &object(&[
                    ("space", space.clone()),
                    ("page", page.clone()),
                    ("parent", Value::Null),
                    ("after", Value::Null),
                    ("key", key.clone()),
                    ("type", Value::String("paragraph".to_owned())),
                    ("props", object(&[])),
                    ("text", Value::String(String::new())),
                ]),
            )?;
        }
        world.settle()?;
        let bob = world.peers.get(1).ok_or("no bob")?.session;
        world.network(1, false)?;
        world.socket.stalled.insert(bob);
        let alice = world.renewed(&world.peers.first().ok_or("no alice")?.token);
        let locked = serde_json::json!({
            "type": "Mutation",
            "requestId": 0,
            "udfPath": "pages:lock",
            "args": [{ "id": json(&page).ok_or("no page id")?, "locked": true }],
        });
        world.socket.read_as(Some(&alice), &locked.to_string())?;
        world.loaded(
            1,
            CallKind::Mutation,
            "blocks:remove",
            &object(&[("blocks", Value::Array(keys))]),
        )?;
        let before = storage::DECODED.load(std::sync::atomic::Ordering::Relaxed);
        world.socket.stalled.remove(&bob);
        world.network(1, true)?;
        world.settle()?;
        let decoded = storage::DECODED.load(std::sync::atomic::Ordering::Relaxed) - before;
        let kept = world
            .socket
            .rows("blocks")?
            .iter()
            .filter(|row| {
                row["key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("removed-"))
            })
            .count();
        let refused = kept == n;
        println!(
            "archived {}",
            serde_json::json!({ "blocks": n, "images decoded": decoded, "blocks the deployment kept": kept })
        );
        Ok((refused, decoded))
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// C1, in a fresh world: Alice comments on the room's page (`comments:create`, the package
/// `demos/notes/comments` mounted), both members watch its comments as the demo's page view does
/// (`comments:list`), go offline, each reacts to it (`comments:react`)
/// and both return: every push and settle that return makes crosses into the component exactly
/// once, as an inline write does, and the deployment counts both reactions
/// (storage/component/tables.md, Crossed).
fn commented(pack: &str, program: &str, dir: &Path) -> Result<(bool, bool), String> {
    let dir = dir.join("commented");
    let (mut world, space, _) = space(pack, program, &dir, 0)?;
    let ran = (|| -> Result<(bool, bool), String> {
        let before = world.socket.pushes()?.len();
        let page = within(&mut world.socket, "pages", "space", &space)?;
        world.call(
            0,
            CallKind::Mutation,
            "comments:create",
            &object(&[
                ("space", space.clone()),
                ("page", page),
                ("body", Value::String("c".to_owned())),
            ]),
        )?;
        world.settle()?;
        let comment = discussed(&mut world, &space)?;
        let inserted = world.socket.pushes()?.split_off(before);
        let (each, crossed) = crossings(&inserted);
        println!(
            "argued {}",
            serde_json::json!({ "pushes": inserted.len(), "component calls each": each, "by name": crossed })
        );
        let argued = each == [1];
        for at in 0..2 {
            world.network(at, false)?;
        }
        for peer in &mut world.peers {
            let call = peer.driven.next_call();
            peer.driven.drive(vec![CoreInput::Call {
                call,
                request: request(
                    CallKind::Mutation,
                    "comments:react",
                    &object(&[("id", comment.clone()), ("delta", Value::Float64(1.0))]),
                ),
            }])?;
        }
        let before = world.socket.pushes()?.len();
        let settled = world.socket.settles()?.len();
        for at in 0..2 {
            world.network(at, true)?;
        }
        world.settle()?;
        let pushes = world.socket.pushes()?.split_off(before);
        let settles: Vec<serde_json::Value> = world
            .socket
            .settles()?
            .split_off(settled)
            .into_iter()
            .filter(|settle| {
                settle["name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(SETTLE))
            })
            .collect();
        let (each, crossed) = crossings(&[pushes.as_slice(), settles.as_slice()].concat());
        let reactions = world
            .socket
            .rows("comments")?
            .iter()
            .find(|row| Some(row["_id"].clone()) == json(&comment))
            .and_then(|row| row["reactions"].as_i64());
        println!(
            "commented {}",
            serde_json::json!({ "pushes": pushes.len(), "settles": settles.len(), "component calls each": each, "by name": crossed, "reactions": reactions })
        );
        let page = within(&mut world.socket, "pages", "space", &space)?;
        let drafted = drafted(&mut world, &space, &page);
        println!("drafted {}", drafted.1);
        Ok((
            !pushes.is_empty()
                && each.iter().all(|calls| *calls == 1)
                && reactions == Some(2)
                && drafted.0,
            argued,
        ))
    })();
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// C1's draft (`local/comments`, the package's device half): Alice, offline, keeps [`DRAFTS`]
/// growing drafts of a comment on `page`, her core relaunches offline and shows the last, and her
/// return pushes nothing; sending it pushes once, one component call, and leaves no draft
/// (runtime/local.yaml, Device; storage/component/tables.md, Crossed). Whether it held, and what
/// it measured.
fn drafted(world: &mut World, space: &Value, page: &Value) -> (bool, serde_json::Value) {
    let shown = |world: &mut World| -> Result<Value, String> {
        world.call(
            0,
            CallKind::Query,
            "local/comments:draft",
            &object(&[("page", page.clone())]),
        )
    };
    let keep = |world: &mut World, body: &str| -> Result<Value, String> {
        world.call(
            0,
            CallKind::Mutation,
            "local/comments:save",
            &object(&[
                ("page", page.clone()),
                ("body", Value::String(body.to_owned())),
            ]),
        )
    };
    let ran = (|| -> Result<(bool, serde_json::Value), String> {
        let typed = "d".repeat(DRAFTS);
        world.network(0, false)?;
        let before = world.socket.pushes()?.len();
        for at in 1..=DRAFTS {
            keep(world, &typed[..at])?;
        }
        world.restart_between(0, false, &|_| Ok(()))?;
        let relaunched = shown(world)?;
        world.network(0, true)?;
        world.settle()?;
        let returned = world.socket.pushes()?.len() - before;
        let before = world.socket.pushes()?.len();
        world.call(
            0,
            CallKind::Mutation,
            "comments:create",
            &object(&[
                ("space", space.clone()),
                ("page", page.clone()),
                ("body", Value::String(typed.clone())),
            ]),
        )?;
        keep(world, "")?;
        world.settle()?;
        let sent = world.socket.pushes()?.split_off(before);
        let (each, crossed) = crossings(&sent);
        let after = shown(world)?;
        let held = relaunched == Value::String(typed)
            && returned == 0
            && each == [1]
            && after == Value::String(String::new());
        Ok((
            held,
            serde_json::json!({ "saves": DRAFTS, "after relaunch": json(&relaunched), "pushes on return": returned, "send component calls each": each, "by name": crossed, "after send": json(&after) }),
        ))
    })();
    ran.unwrap_or_else(|error| (false, serde_json::json!({ "failure": error })))
}

/// F3, in a fresh world: Alice's second device, approved by its request, watches the page list
/// (`pages:list`, its first page, as the demo's space list asks it) of a private space her first
/// device made after, whose titles are sealed; the deployment resets the second device's socket and
/// refuses the next while its network stays up, and the first, online, creates a page: its frame
/// crosses the link and the second device's list, answering from its store as a device whose
/// socket is lost does, shows it, never a loading or refused list (sync/status.yaml, States;
/// queries/watches.yaml, Connected, Online; sync/peers.yaml, Room). Before it, the first device,
/// holding its space list, makes the named space, a titled page and a block, sees the space listed,
/// and the deployment holds each name, title and text as envelope bytes (fields/sealed.yaml, Call,
/// Blind).
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the approval, the space, the cut and its checks"
)]
fn cut(pack: &str, program: &str, dir: &Path) -> Result<(bool, bool, bool), String> {
    let dir = dir.join("cut");
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    for (name, session) in [("first", 1), ("second", 3)] {
        let mut peer = Peer::new(
            "alice",
            session,
            Driven::apart(pack, &dir.join(name))?.late(),
        );
        peer.token = token("alice");
        peer.boot()?;
        world.peers.push(peer);
        world.settle()?;
    }
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let asked = state
        .get("request")
        .and_then(Value::as_str)
        .ok_or("the second device shows no request")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(asked))]),
    )?;
    // The device lists its spaces as each client's space list does, before it makes one.
    let first = world.peers.first_mut().ok_or("no such device")?;
    let provider = first.provider;
    first.driven.published = Some(Vec::new());
    first.driven.drive(vec![CoreInput::Watch {
        watch: SPACES,
        provider,
        request: request(CallKind::Query, "spaces:list", &paginated(&[])),
        hosted: true,
    }])?;
    world.settle()?;
    let created = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String("Journal".to_owned())),
        ]),
    )?;
    if created.as_str().is_none() {
        return Err("spaces:create answered no space".to_owned());
    }
    let space = id(&mut world.socket, "spaces", 0)?;
    // The new space in the list the device holds, as its last publication shows it.
    let listed = world
        .peers
        .first()
        .and_then(|first| first.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&SPACES))
        })
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .and_then(page_rows)
        .map(|spaces| spaces.len());
    let page = |world: &mut World, title: &str| {
        world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(title.to_owned())),
            ]),
        )
    };
    let first = page(&mut world, "First")?;
    let line = world.call(
        0,
        CallKind::Mutation,
        "blocks:insert",
        &object(&[
            ("space", space.clone()),
            ("page", first),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("key", Value::String("sealed".to_owned())),
            ("type", Value::String("paragraph".to_owned())),
            ("props", object(&[])),
            ("text", Value::String("Sealed line".to_owned())),
        ]),
    );
    world.settle()?;
    // A sealed field reaches the deployment as its envelope's bytes, never its text.
    let bytes = |world: &mut World, table: &str, field: &str| -> Result<bool, String> {
        let rows: Vec<serde_json::Value> = world.socket.rows(table)?;
        Ok(!rows.is_empty() && rows.iter().all(|row| row[field].get("$bytes").is_some()))
    };
    let enveloped = [("names", "name"), ("pages", "title"), ("blocks", "content")]
        .map(|(table, field)| bytes(&mut world, table, field).map(|held| (table, held)));
    let second = world.peers.get_mut(1).ok_or("no such device")?;
    let provider = second.provider;
    second.driven.published = Some(Vec::new());
    second.driven.drive(vec![
        CoreInput::Watch {
            watch: SPACE,
            provider,
            request: request(
                CallKind::Query,
                "spaces:get",
                &object(&[("id", space.clone())]),
            ),
            hosted: true,
        },
        CoreInput::Watch {
            watch: LISTED,
            provider,
            request: request(
                CallKind::Query,
                "pages:list",
                &paginated(&[("space", space.clone())]),
            ),
            hosted: true,
        },
    ])?;
    world.settle()?;
    // The core numbers its own watches: the one this host's `LISTED` subscribes to.
    let own = world
        .peers
        .get(1)
        .and_then(|second| second.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .find(|publication| publication.subscribers.contains(&LISTED))
                .map(|publication| publication.watch)
        })
        .ok_or("the second device's list was never published")?;
    // The last publication, a loading or refused one among them: what the list shows now.
    let titles = |world: &World| -> Result<Vec<String>, String> {
        let last = world
            .peers
            .get(1)
            .and_then(|second| second.driven.published.as_ref())
            .and_then(|published| {
                published
                    .iter()
                    .rev()
                    .find(|publication| publication.watch == own)
            })
            .ok_or("unpublished")?;
        let shown = match &last.answer {
            Some(CoreAnswer::Returned { value }) => {
                Value::decode(value).map_err(|_| "undecodable".to_owned())?
            }
            Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                return Err(format!(
                    "{} {}",
                    failure.code.as_deref().unwrap_or("uncoded"),
                    failure.message
                ));
            }
            _ => return Err("loading".to_owned()),
        };
        let pages = page_rows(shown).ok_or("no pages")?;
        Ok(pages
            .iter()
            .map(|row| {
                row.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_owned()
            })
            .collect())
    };
    let before = titles(&world);
    let seated = world
        .peers
        .get(1)
        .map_or(0, |second| second.seats().count());
    world.refuse(1, true)?;
    let sent = world.sent.get(&(0, 1)).copied().unwrap_or(0);
    let wrote = page(&mut world, "Next");
    let crossed = world.sent.get(&(0, 1)).copied().unwrap_or(0) - sent;
    let after = titles(&world);
    let held = wrote.is_ok()
        && crossed > 0
        && after
            .as_ref()
            .is_ok_and(|titles| titles.iter().any(|title| title == "Next"));
    println!(
        "cut {}",
        serde_json::json!({
            "spaces listed after create": listed,
            "block written": line.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            "sealed on the deployment": enveloped.iter().map(|held| held.as_ref().map_or_else(Clone::clone, |(table, held)| format!("{table} {held}"))).collect::<Vec<_>>(),
            "online": before,
            "rooms seated": seated,
            "created": wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            "bytes crossed": crossed,
            "second shows": after,
            "its reach": world.peers.get(1).map_or_default(Peer::reach),
        })
    );
    let shows_first = before
        .as_ref()
        .is_ok_and(|titles| titles.iter().any(|title| title == "First"));
    let stood = reconnected(&mut world, &space, own).unwrap_or_else(|error| {
        println!("reconnected {}", serde_json::json!({ "failure": error }));
        false
    });
    Ok((
        held,
        listed == Some(1)
            && line.is_ok()
            && enveloped
                .iter()
                .all(|held| held.as_ref().is_ok_and(|(_, held)| *held))
            && shows_first,
        stood,
    ))
}

/// The rows device `at`'s last publication of watch `watch` answers.
fn shown(world: &World, at: usize, watch: u32) -> Option<Vec<Value>> {
    let published = world.peers.get(at)?.driven.published.as_ref()?;
    let last = published
        .iter()
        .rev()
        .find(|publication| publication.watch == watch)?;
    match &last.answer {
        Some(CoreAnswer::Returned { value }) => page_rows(Value::decode(value).ok()?),
        _ => None,
    }
}

/// F3's world again: the second device pins the first page (`local/pins:toggle`) and watches its
/// pins (`local/pins:pinned`, whose rows carry the page's sealed title); the deployment refuses
/// its socket, the first device retitles the page, and the second device's next socket opens in
/// the turn that hands it the first one's frame, which reruns that watch. Every watch rerun and job
/// of both turns runs under the stance reach left, never the one it had before the turn
/// (sync/sealer.yaml, Needed; runtime/kernel.yaml, Turn): whether it held.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a wake is a whole millisecond past one this clock handed the core"
)]
fn reconnected(world: &mut World, space: &Value, listed: u32) -> Result<bool, String> {
    world.refuse(1, false)?;
    let first = shown(world, 1, listed)
        .ok_or("the second device lists no pages")?
        .into_iter()
        .find(|row| row.get("title").and_then(Value::as_str) == Some("First"))
        .and_then(|row| row.get("_id").cloned())
        .ok_or("the second device lists no first page")?;
    world.call(
        1,
        CallKind::Mutation,
        "local/pins:toggle",
        &object(&[("page", first.clone())]),
    )?;
    let second = world.peers.get_mut(1).ok_or("no such device")?;
    let provider = second.provider;
    second.driven.drive(vec![CoreInput::Watch {
        watch: PINNED,
        provider,
        request: request(CallKind::Query, "local/pins:pinned", &paginated(&[])),
        hosted: false,
    }])?;
    world.settle()?;
    let own = world
        .peers
        .get(1)
        .and_then(|second| second.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .find(|publication| publication.subscribers.contains(&PINNED))
                .map(|publication| publication.watch)
        })
        .ok_or("the second device's pins were never published")?;
    let pinned = |world: &World| -> Vec<String> {
        shown(world, 1, own)
            .unwrap_or_default()
            .iter()
            .map(|row| {
                row.get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_owned()
            })
            .collect()
    };
    let before = pinned(world);
    let unstood = world
        .peers
        .get(1)
        .map_or(0, |second| second.driven.core.unstood());
    world.refuse(1, true)?;
    if let Some(second) = world.peers.get_mut(1) {
        second.app = App::Background;
    }
    world.call(
        0,
        CallKind::Mutation,
        "pages:editTitle",
        &object(&[
            ("space", space.clone()),
            ("id", first),
            ("title", Value::String("Renamed".to_owned())),
        ]),
    )?;
    let second = world.peers.get_mut(1).ok_or("no such device")?;
    (second.app, second.refused, second.online) = (App::Foreground, false, true);
    let framed = second.inbox.len();
    let mut socket = None;
    while socket.is_none() {
        socket = second.driven.wire.iter().find_map(|effect| match effect {
            CoreEffect::Connect { socket, .. } => Some(*socket),
            _ => None,
        });
        if socket.is_none() {
            let wake = second
                .driven
                .wake
                .ok_or("the second device asked no wake")?;
            second.driven.step = (wake.ceil() as u32).saturating_sub(1);
            second.driven.drive(Vec::new())?;
        }
    }
    let socket = socket.ok_or("the second device never dialed")?;
    second
        .driven
        .wire
        .retain(|effect| !matches!(effect, CoreEffect::Connect { .. }));
    second.socket = Some(socket);
    world.socket.seat(second.session);
    let mut inputs = vec![world.socket.connect(socket)?];
    inputs.append(&mut second.inbox);
    second.driven.drive(inputs)?;
    let unstood = second.driven.core.unstood() - unstood;
    let turned = pinned(world);
    world.settle()?;
    println!(
        "reconnected {}",
        serde_json::json!({ "pinned before": before, "frames in the turn": framed, "pinned in the turn": turned, "reruns under a stance reach left": unstood })
    );
    Ok(unstood == 0 && before == ["First"] && framed > 0 && turned == ["Renamed"])
}

/// Prints each table's [`FLOOR`] gate: whether every warm push of every depth stayed within it,
/// and whether every table any passed has one. Both, and every table's.
fn gated(measured: &[Spaced]) -> (bool, bool) {
    let mut documents = true;
    for (table, read, written, rule) in FLOOR {
        let within = measured
            .iter()
            .all(|spaced| !spaced.beyond.contains_key(table));
        documents &= within;
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("a warm push of n records over f held fields reads at most {} and writes at most {} {table} documents at depths 1, 19 and 1000 ({rule})", formula(read), formula(written)), "pass": within })
        );
    }
    let unfloored = measured.iter().all(|spaced| {
        spaced
            .beyond
            .keys()
            .all(|table| FLOOR.iter().any(|(floored, ..)| floored == table))
    });
    let split = measured
        .iter()
        .all(|spaced| spaced.split.pushes > 0 && spaced.split.past == 0);
    println!(
        "gate {}",
        serde_json::json!({ "gate": SPLIT, "pass": split })
    );
    (documents && unfloored && split, unfloored)
}

/// `a n + b f + c` as the gate states it.
fn formula([n, f, one]: [u64; 3]) -> String {
    let terms: Vec<String> = [(n, "n"), (f, "f"), (one, "")]
        .into_iter()
        .filter(|(coefficient, _)| *coefficient > 0)
        .map(|(coefficient, name)| match (coefficient, name) {
            (1, "n" | "f") => name.to_owned(),
            _ => format!("{coefficient}{name}"),
        })
        .collect();
    if terms.is_empty() {
        "0".to_owned()
    } else {
        terms.join(" + ")
    }
}

/// `work` in a directory this call makes under `base` and alone removes.
fn apart<T>(
    base: &Path,
    named: &str,
    work: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let dir = base.join(format!("spaced-{named}-{}", std::process::id()));
    std::fs::create_dir_all(base)
        .and_then(|()| std::fs::create_dir(&dir))
        .map_err(|error| format!("{}: {error}", dir.display()))?;
    let ran = work(&dir);
    std::fs::remove_dir_all(&dir).ok();
    ran
}

/// A scenario that could not run: a failing gate naming it and its error, so the row reads why.
fn stopped(step: &str, error: &str) -> ExitCode {
    println!(
        "gate {}",
        serde_json::json!({ "gate": "scenarios ran", "pass": false, "step": step, "error": error })
    );
    ExitCode::FAILURE
}

/// The faults of [`DISMISSED`]: the records of Alice's frames Bob's store keeps before she removes
/// him and after.
fn dismissed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for away in [false, true] {
        let when = if away { "back online" } else { "online" };
        let (mut world, space, _) = space(pack, program, &dir.join(when.replace(' ', "-")), 0)?;
        world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String("Note".to_owned())),
            ]),
        )?;
        world.settle()?;
        let before = kept(&mut world)?;
        let root = world
            .peers
            .get(1)
            .and_then(|bob| bob.rings.iter().find(|ring| ring.starts_with("spaces:")))
            .and_then(|ring| Some(ring.split_once(" len ")?.0.to_owned()))
            .ok_or("bob's device reports no log of the space")?;
        let member = world
            .socket
            .rows("members")?
            .into_iter()
            .find(|row| {
                row["user"] == "bob"
                    && matches!(&space, Value::String(space) if row["space"] == space.as_str())
            })
            .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
            .ok_or("the deployment holds no membership of bob's")?;
        if away {
            world.network(1, false)?;
        }
        world.call(
            0,
            CallKind::Mutation,
            "members:remove",
            &object(&[("id", member)]),
        )?;
        world.settle()?;
        let removal = logged(&world, 0, &root);
        world.call(
            0,
            CallKind::Mutation,
            "_embedded/keys:invite",
            &object(&[("audience", space), ("url", Value::String(URL.to_owned()))]),
        )?;
        world.settle()?;
        if away {
            world.network(1, true)?;
            world.settle()?;
        }
        let after = kept(&mut world)?;
        let (hers, his) = (logged(&world, 0, &root), logged(&world, 1, &root));
        eprintln!(
            "dismissed: {when}: records kept of alice's frames {before}, then {after}; the log's entries at his removal {removal}, then hers {hers} and his {his}"
        );
        if before == 0 {
            return Err(format!(
                "{when}: bob's store kept no record of alice's frames"
            ));
        }
        if hers <= removal {
            return Err(format!(
                "{when}: alice's log took no entry after the removal"
            ));
        }
        if his != removal {
            faults.push(format!(
                "{when}: bob's device holds {his} entries of the log, where his removal is entry {removal}"
            ));
        }
        if after > 0 {
            faults.push(format!(
                "{when}: bob's store keeps {after} records of alice's frames, where it kept {before} before she removed him"
            ));
        }
    }
    Ok(faults)
}

/// How many entries of the log `root` names device `at` last reported, none where it names no such
/// log.
fn logged(world: &World, at: usize, root: &str) -> u64 {
    let rings = world.peers.get(at).map_or(&[][..], |peer| &peer.rings);
    let mut logs = rings.iter().filter_map(|ring| ring.split_once(" len "));
    logs.find(|(named, _)| *named == root)
        .and_then(|(_, rest)| rest.split(' ').next()?.parse().ok())
        .unwrap_or(0)
}

/// How many records of Alice's frames Bob's store keeps, the root of the one room seating her
/// account at place 1 (docs/spec/sync/peers.yaml, Forked).
fn kept(world: &mut World) -> Result<usize, String> {
    let bob = world.peers.get_mut(1).ok_or("no such device")?;
    let mut hers = 0;
    bob.driven
        .core
        .store_held(&mut |store| {
            let rooms = store.rooms();
            for room in rooms.framed()? {
                let kept = rooms.read(&room)?.frames;
                hers += kept.iter().filter(|kept| kept.author >> 32 == 1).count();
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(hers)
}

/// The faults of [`OBSERVED`]: what Alice's reports name once her store ended with nothing asking
/// her core to observe again, after she makes a second room. A store that did not end would send
/// the rooms that moved before a whole report, which [`Peer::report`] refuses.
fn observed(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    for (at, end) in [Driven::unsynced as fn(&Driven), Driven::corrupted]
        .into_iter()
        .enumerate()
    {
        let ended = ["a failed sync's end", "a corrupt end"][at];
        let (mut world, ..) = space(pack, program, &dir.join(at.to_string()), 0)?;
        let rooms = |world: &World| {
            let alice = world.peers.first();
            alice.map_or((0, 0), |peer| (peer.seats().count(), peer.rings.len()))
        };
        let before = rooms(&world);
        let alice = world.peers.first_mut().ok_or("no such device")?;
        (alice.reported, alice.rings) = (None, Vec::new());
        end(&alice.driven);
        alice.driven.drive(Vec::new())?;
        world.settle()?;
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[
                ("kind", Value::String("shared".to_owned())),
                ("name", Value::String("Second".to_owned())),
            ]),
        )?;
        world.settle()?;
        let after = rooms(&world);
        eprintln!(
            "observed: {ended}: rooms and keyrings reported {} and {}, then {} and {}",
            before.0, before.1, after.0, after.1
        );
        if before.0 == 0 || after.0 != before.0 + 1 {
            faults.push(format!(
                "{ended}: her peers report names {} rooms, where it named {} before she made one more",
                after.0, before.0
            ));
        }
        if before.1 == 0 || after.1 != before.1 + 1 {
            faults.push(format!(
                "{ended}: her keys report names {} keyrings, where it named {} before she made one more",
                after.1, before.1
            ));
        }
    }
    Ok(faults)
}

#[expect(
    clippy::too_many_lines,
    reason = "one row: its depths, its scenarios and their gates"
)]
pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let part = match args.first().map(String::as_str) {
        Some("two") => Some((two as Part, TWO_RED)),
        Some("holder") => Some((holder as Part, HOLDER_RED)),
        Some("begun") => Some((begun as Part, BEGUN_RED)),
        Some("idle") => Some((idle as Part, IDLE_RED)),
        Some("lagging") => Some((lagging as Part, LAGGING_RED)),
        Some("away") => Some((away as Part, AWAY_RED)),
        Some("raced") => Some((raced as Part, RACED_RED)),
        Some("respanned") => Some((respanned as Part, RESPANNED_RED)),
        Some("pinned") => Some((pinned as Part, PINNED_RED)),
        Some("projection") => Some((projection as Part, PROJECTION_RED)),
        Some("reopened") => Some((reopened as Part, REOPENED_RED)),
        Some("reoffline") => Some((reoffline as Part, REOFFLINE_RED)),
        Some("alone") => Some((alone as Part, ALONE_RED)),
        Some("own") => Some((own as Part, OWN_RED)),
        Some("cleared") => Some((cleared as Part, CLEARED_RED)),
        Some("passed") => Some((passed as Part, PASSED_RED)),
        Some("removed") => Some((removed as Part, REMOVED_RED)),
        Some("newer") => Some((newer as Part, NEWER_RED)),
        Some("mixed") => Some((mixed as Part, MIXED_RED)),
        Some("parked") => Some((parked as Part, PARKED_RED)),
        Some("behind") => Some((behind as Part, BEHIND_RED)),
        Some("older") => Some((older as Part, OLDER_RED)),
        Some("emptied") => Some((emptied as Part, EMPTIED_RED)),
        Some("stayed") => Some((stayed as Part, STAYED_RED)),
        Some("seeded") => Some((seeded as Part, SEEDED_RED)),
        Some("outside") => Some((outside as Part, OUTSIDE_RED)),
        Some("unshown") => Some((unshown as Part, UNSHOWN_RED)),
        Some("unanchored") => Some((unanchored as Part, UNANCHORED_RED)),
        Some("continued") => Some((continued as Part, CONTINUED_RED)),
        Some("relaunched") => Some((relaunched as Part, RELAUNCHED_RED)),
        Some("unwritten") => Some((unwritten as Part, UNWRITTEN_RED)),
        Some("frozen") => Some((frozen as Part, FROZEN_RED)),
        Some("corrected") => Some((corrected as Part, CORRECTED_RED)),
        Some("unwatched") => Some((unwatched as Part, UNWATCHED_RED)),
        Some("departed") => Some((departed as Part, DEPARTED_RED)),
        Some("excluded") => Some((excluded as Part, EXCLUDED_RED)),
        Some("issued") => Some((issued as Part, ISSUED_RED)),
        Some("together") => Some((together as Part, TOGETHER_RED)),
        Some("unnamed") => Some((unnamed as Part, UNNAMED_RED)),
        Some("obliged") => Some((obliged as Part, OBLIGED_RED)),
        Some("backlog") => Some((backlog as Part, BACKLOG_RED)),
        Some("blamed") => Some((blamed as Part, BLAMED_RED)),
        Some("split") => Some((halts as Part, SPLIT_RED)),
        Some("undeleted") => Some((undeleted as Part, UNDELETED_RED)),
        Some("waited") => Some((waited as Part, WAITED)),
        Some("unseen") => Some((unseen as Part, UNSEEN)),
        Some("dismissed") => Some((dismissed as Part, DISMISSED)),
        Some("observed") => Some((observed as Part, OBSERVED)),
        Some("refused") => Some((refused as Part, REFUSED)),
        Some("projections") => Some((projections as Part, TITLED)),
        Some("noticed") => Some((noticed as Part, NOTICED)),
        Some("barred") => Some((barred as Part, BARRED)),
        _ => None,
    };
    if let Some((part, gate)) = part {
        let (Some(pack), Some(program)) = (args.get(1), args.get(2)) else {
            eprintln!(
                "usage: bench-core scale spaced two|holder|begun|cleared|passed|removed|idle|lagging|away|raced|respanned|pinned|projection|reopened|reoffline|alone|own|mixed|parked|behind|emptied|newer|older|stayed|seeded|outside|unshown|relaunched|unwritten|corrected|unwatched|excluded|issued|together|unanchored|continued|unnamed|obliged|backlog|blamed|undeleted|waited|unseen|dismissed|observed|refused|projections|noticed|barred|split <pack> <socket.mjs> [dir]"
            );
            return ExitCode::FAILURE;
        };
        let named = args.first().map_or("part", String::as_str);
        let base = args.get(3).map_or_else(std::env::temp_dir, PathBuf::from);
        let faults = match apart(&base, named, |dir| part(pack, program, dir)) {
            Ok(faults) => faults,
            Err(error) => {
                eprintln!("spaced {named}: {error}");
                return ExitCode::FAILURE;
            }
        };
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": faults.is_empty() })
        );
        for fault in &faults {
            eprintln!("RED spaced: {fault}");
        }
        return if faults.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let only = args.first().map(String::as_str) == Some("switched");
    let args = args.get(usize::from(only)..).unwrap_or_default();
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale spaced [switched] <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "spaced");
    let ran = switched(pack, program, &dir, Return::After).and_then(|after| {
        let before = switched(pack, program, &dir, Return::Before)?;
        let (unstood, runs) = apart(&dir, "reacted", |dir| reacted(pack, program, dir, &[]))?;
        let (stood, _) = apart(&dir, "reacted", |dir| reacted(pack, program, dir, &[1.0]))?;
        let (summed, again) = apart(&dir, "reacted", |dir| {
            reacted(pack, program, dir, &[1.0, -1.0])
        })?;
        let (ordered, paged) = apart(&dir, "ordered", |dir| ordered(pack, program, dir))?;
        let (awaited, reopened) = apart(&dir, "awaited", |dir| awaited(pack, program, dir))?;
        Ok([
            after,
            before,
            stood && summed,
            unstood,
            again == runs,
            ordered,
            paged && awaited,
            reopened,
        ])
    });
    let [
        switched,
        returned,
        reacted,
        unstood,
        cancelled,
        ordered,
        paged,
        reopened,
    ] = match ran {
        Ok(ran) => ran,
        Err(error) => {
            return stopped("switched", &error);
        }
    };
    if only {
        for (gate, pass) in [
            (SWITCHED, switched),
            (RETURNED, returned),
            (REACTED, reacted),
            (UNSTOOD, unstood),
            (CANCELLED, cancelled),
            (ORDERED, ordered),
            (PAGED, paged),
            (REOPENED, reopened),
        ] {
            println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
        }
        return if switched
            && returned
            && reacted
            && unstood
            && cancelled
            && ordered
            && paged
            && reopened
        {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let mut measured = Vec::new();
    for depth in DEPTHS {
        match spaced(pack, program, &dir, depth) {
            Ok(spaced) => measured.push(spaced),
            Err(error) => {
                return stopped(&format!("spaced {depth}"), &error);
            }
        }
    }
    let follows_flat = match follows(pack, program, &dir) {
        Ok(flat) => flat,
        Err(error) => {
            return stopped("followed", &error);
        }
    };
    let nested = match nested(pack, program, &dir) {
        Ok(nested) => nested,
        Err(error) => {
            return stopped("nested", &error);
        }
    };
    let archived = match (
        archived(pack, program, &dir, REMOVED.0),
        archived(pack, program, &dir, REMOVED.1),
    ) {
        (Ok((small_refused, small)), Ok((large_refused, large))) => {
            let linear = bench_trace::linear(
                "R2",
                ARCHIVED,
                "images decoded",
                REMOVED.0 as u64,
                small,
                large,
            );
            linear && small_refused && large_refused
        }
        (Err(error), _) | (_, Err(error)) => {
            return stopped("archived", &error);
        }
    };
    let placed = match placed(pack, program, &dir) {
        Ok(placed) => placed,
        Err(error) => {
            return stopped("placed", &error);
        }
    };
    let (commented, argued) = match commented(pack, program, &dir) {
        Ok(both) => both,
        Err(error) => {
            return stopped("commented", &error);
        }
    };
    let (shown, sealed, stood) = match cut(pack, program, &dir) {
        Ok(cut) => cut,
        Err(error) => {
            return stopped("cut", &error);
        }
    };
    let (mut conflicts, mut calls, mut landed) = (true, true, true);
    for spaced in &measured {
        let keystrokes = 2 * spaced.depth;
        let read = per(spaced.read, keystrokes);
        let written = per(spaced.written, keystrokes);
        conflicts &= spaced.conflicted == 0;
        calls &= spaced.pushes > 0
            && spaced.most.0 == 1
            && spaced.fewest.0 == 1
            && (spaced.settles == 0 || (spaced.most.1 == 1 && spaced.fewest.1 == 1));
        landed &= spaced.failures.is_empty();
        println!(
            "spaced {}",
            serde_json::json!({
                "depth": spaced.depth,
                "keystrokes": keystrokes,
                "pushes": spaced.pushes,
                "records a push": per(spaced.sent, spaced.pushes),
                "read a keystroke": read,
                "written a keystroke": written,
                "read a push": per(spaced.read, spaced.pushes),
                "written a push": per(spaced.written, spaced.pushes),
                "past floor": spaced.beyond.iter().map(|(table, beyond)| (table.clone(), serde_json::json!({ "pushes": beyond.pushes, "most past": beyond.past, "records, read, written": beyond.furthest }))).collect::<BTreeMap<_, _>>(),
                "push tables a keystroke": split(&spaced.tables, keystrokes),
                "push tables most a push": spaced.most_tables.iter().map(|(table, (read, written))| (table.clone(), [read, written])).collect::<BTreeMap<_, _>>(),
                "split": { "splits a member": spaced.split.splits, "pushes": spaced.split.pushes, "past the per-row floor": spaced.split.past, "furthest past: room rows, room tables read, written, floor read, written": spaced.split.furthest, "most read: room rows, room tables read, written, floor read, written": spaced.split.largest, "conflicted pushes": spaced.split.conflicted, "conflicts": spaced.split.conflicts },
                "first keystroke": { "pushes": spaced.cold.0, "tables most a push": spaced.cold.1.iter().map(|(table, (read, written))| (table.clone(), [read, written])).collect::<BTreeMap<_, _>>() },
                "component calls a push": { "most": spaced.most.0, "fewest": spaced.fewest.0, "by name": spaced.crossed, "nested included": spaced.components },
                "settles": spaced.settles,
                "settle read, written a keystroke": [per(spaced.settled.0, keystrokes), per(spaced.settled.1, keystrokes)],
                "settle tables a keystroke": split(&spaced.settle_tables, keystrokes),
                "push reads by call a keystroke": top(&spaced.reads, keystrokes),
                "settle reads by call a keystroke": top(&spaced.settle_reads, keystrokes),
                "jobs": spaced.jobs,
                "component calls a settle": { "most": spaced.most.1, "fewest": if spaced.settles == 0 { 0 } else { spaced.fewest.1 }, "by name": spaced.settle_crossed, "nested included": spaced.settle_components },
                "conflicted pushes": spaced.conflicted,
                "conflicts": spaced.conflicts,
                "push segments ms (wall, in process)": spaced.segments.iter().map(|(name, ms)| (name.clone(), (ms * 10.0).round() / 10.0)).collect::<BTreeMap<_, _>>(),
                "failures": spaced.failures.iter().take(3).collect::<Vec<_>>(),
            })
        );
    }
    let (documents, unfloored) = gated(&measured);
    for (gate, pass) in [
        (UNFLOORED, unfloored),
        (CONFLICTS, conflicts),
        (CALLS, calls),
        (LANDED, landed),
        (FOLLOWS, follows_flat),
        (CUT, shown),
        (SEALED, sealed),
        (STOOD, stood),
        (PLACED, placed),
        (SWITCHED, switched),
        (RETURNED, returned),
        (REACTED, reacted),
        (UNSTOOD, unstood),
        (CANCELLED, cancelled),
        (ORDERED, ordered),
        (PAGED, paged),
        (REOPENED, reopened),
        (NESTED, nested),
        (COMMENTED, commented),
        (ARGUED, argued),
    ] {
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": pass }));
    }
    if documents
        && conflicts
        && calls
        && landed
        && shown
        && sealed
        && stood
        && placed
        && switched
        && returned
        && reacted
        && unstood
        && cancelled
        && ordered
        && paged
        && reopened
        && nested
        && archived
        && commented
        && argued
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
