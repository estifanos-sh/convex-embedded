import { fork } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { WireTrace } from "./wiretrace";
import { makeFunctionReference, type FunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { record } from "../src/lib/record";
import { Code } from "./code";
import { Replica, type ReplicaPort } from "./linear/replica";
import { GoneCheck } from "./gone";
import { ReconnectCheck } from "./reconnect";
import { MidrunCheck } from "./midrun";
import { RawCheck } from "./raw";
import { FilesCheck } from "./files";
import { HeldCheck } from "./held";
import { OpenCheck } from "./open";
import { PagedCheck } from "./paged";
import { Marks } from "./marks";
import { NestCheck } from "./nest";
import { RefusedCheck } from "./refused";
import { ReadlagCheck } from "./readlag";
import { CutfoldCheck } from "./cutfold";
import { RefileCheck } from "./refile";
import { LineageCheck } from "./lineage";
import { SwappedCheck } from "./swapped";
import { RereadCheck } from "./reread";
import { StaleCheck } from "./stale";
import { TakenCheck } from "./taken";
import { StalledCheck } from "./stalled";
import { InsertsCheck } from "./inserts";
import { BehindCheck } from "./behind";
import { SeedsCheck } from "./seeds";
import { LetgoCheck } from "./letgo";
import { PushesCheck } from "./pushes";
import { LogsCheck } from "./logs";
import { PulledCheck } from "./pulled";
import { WithheldCheck } from "./withheld";
import { MismatchCheck } from "./mismatch";
import { ResetCheck } from "./reset";
import { RestoreCheck } from "./restore";
import { TiesCheck } from "./ties";
import { WatchCheck } from "./watch";
import { CopiedCheck } from "./copied";
import { LargeCheck } from "./large";
import { HostedListCheck } from "./hostedlist";
import { UnionsCheck } from "./unions";
import { PlainCheck } from "./plain";
import { StructuredCheck } from "./structured";
import { linearSizes } from "./linear/sizes";
import { JoinedCheck } from "./joined";
import { NestedCheck } from "./nested";
import { CeilingCheck } from "./ceiling";
import { PartsCheck } from "./parts";
import { ForgedCheck } from "./forged";
import { ActionsCheck } from "./actions";
import { ReclaimCheck } from "./reclaim";
import { PostedCheck } from "./posted";
import { UntypedCheck } from "./untyped";
import { SearchCheck } from "./search";
import { SearchHostedCheck } from "./searchhosted";
import { BatchedCheck } from "./batched";
import { ConvergePlainCheck } from "./convergeplain";
import { UnlandedCheck } from "./unlanded";
import { RemovedCheck } from "./removed";
import { UnreadCheck } from "./unread";
import { DisclosedCheck } from "./disclosed";
import { TailedCheck } from "./tailed";
import { DiscloseCheck } from "./disclose";
import { EndedCheck } from "./ended";
import { SeekedCheck } from "./seeked";
import { IdleCheck } from "./idle";
import { PrincipalCheck } from "./principal";
import { DirectoryCheck } from "./directory";
import { KeyringsCheck } from "./keyrings";
import { SealedCheck } from "./sealed";
import { SealedPeerCheck } from "./sealedpeer";
import { SigninCheck } from "./signin";
import { RefsCheck } from "./refs";
import { SpreadCheck } from "./spread";
import { BlocksCheck } from "./blocks";
import { CallSizeCheck, PushCalls, PushWire, type Sent } from "./callsize";
import { MintedCheck } from "./minted";
import { OwnersCheck } from "./owners";
import { EditedCheck } from "./edited";
import { LazyCheck } from "./lazy";
import { ListedCheck } from "./listed";
import { TouchedCheck } from "./touched";
import { GapCheck } from "./gap";
import { ColdCheck } from "./cold";
import { RelaunchCheck } from "./relaunch";
import { DivergedCheck } from "./diverged";
import { EpochsCheck } from "./epochs";
import { ForeignCheck } from "./foreign";
import { TerminalCheck } from "./terminal";
import { SettledCheck } from "./settled";
import { HandshakeCheck } from "./handshake";
import { OpeningCheck } from "./opened";
import { ReadsCheck } from "./reads";
import { StoredCheck } from "./stored";
import { CarriedCheck } from "./carried";
import { ReloadCheck } from "./reload";
import { SharedCheck } from "./shared";
import { CarryCheck } from "./carry";
import { ShareCheck } from "./shares";
import { Device } from "./device";
import { BrowserReplica, type Exit, type Promotion, Stranded } from "./tabs/replica";
import { WrittenCheck } from "./written";
import { Verdict, type Row } from "./verdict";
import type { Start } from "../../../docs/spec/runtime/thread.yaml";
import type {
  Call,
  OwnWrites,
  Settled,
  StoreRefused,
  Transition,
} from "../../../docs/spec/queries/watches.yaml";
import type {
  CatchUp,
  Cost,
  Held,
  Order,
  Release,
  Withheld,
} from "../../../docs/spec/sync/pages.yaml";
import type { Manifest } from "../../../docs/spec/fields/disclosure.yaml";
import type { Seated } from "../../../docs/spec/mutations/nested.yaml";
import type { Unheld } from "../../../docs/spec/mutations/online.yaml";
import type { Admitted } from "../../../docs/spec/mutations/replay.yaml";
import type { Stored as StoredRule } from "../../../docs/spec/files/storage.yaml";
import type {
  Failover as FailoverRule,
  Handoff as HandoffRule,
  Leave as LeaveRule,
} from "../../../docs/spec/runtime/tabs.yaml";
import type { Predicted, Query } from "../../../docs/spec/runtime/limits/transactions.yaml";
import type { Bound, Named } from "../../../docs/spec/storage/ids.md";
import type { Plain } from "../../../docs/spec/fields/kinds.yaml";
import type { Identities } from "../../../docs/spec/sync/contracts.yaml";
import type { Begin, Ended, Slices } from "../../../docs/spec/sync/reset.md";
import type { Rendered } from "../../../docs/spec/fields/lineage.yaml";

/**
 * The product checks: the product's own replication under the workloads the rebuild is held to,
 * against the private backend `run.ts --race product` deployed the bench's application to.
 * Each device is a process of its own on the addon, as real devices are, typing replicated
 * mutations of the bench's application (`linear/convex/notes.ts`, `kinds.ts`) into notes already
 * holding as many characters as the scale names.
 *
 * - `converge`: three devices type at random places in one note.
 * - `converge-plain`: `converge`'s control on the same backend, three plain Convex clients
 *   patching one plain document at the devices' rate (`convergeplain.ts`).
 * - `typists-N`, `typists-N-fields-F`: N devices, typist i in note i mod F.
 * - `drain`: one device offline for `operations` writes while another types, then back online;
 *   timed from its return until every device agrees. In every check a device that settles
 *   counts no mutation in flight (`connectionState().inflightMutations`).
 * - `drain-text`: `drain` on the notes' plain text: whole-text rewrites land while the returning
 *   device is away, and its rows merge beside them.
 * - `late`: one device whose store first opens with no deployment URL: it inserts its note and
 *   types into it offline, then starts replicating, and every keystroke reaches the deployment.
 * - `hosted`: two devices type while the deployment types too, through the same replicated
 *   mutation run by no device (the hosted writer), so its writes reach the devices by sync; the
 *   deployment queries the note right after each of its own writes and reports how long that took.
 * - `search`: three devices edit the words of titles a search index names, while a fourth process
 *   moves titles between filter values, writes a plain column and deletes, then search them from
 *   their stores alone, against the deployment's search over the same titles; at rest each live
 *   title holds exactly its one search version and owes no settlement (`search.ts`).
 * - `search-hosted`: one title typed `scale` keystrokes by hosted writes, then its search versions
 *   and marks at rest, which stay one each however long its history (`searchhosted.ts`).
 * - `batched`: one device's offline edits of a `kinds` row go in a push call of one record, of four
 *   and of sixteen, whose documents read and written per record must not grow (`batched.ts`).
 * - `ties`: three devices take a plain searched table's rows in three orders, and each answers the
 *   probe's tie and close-score searches from its store alone in the deployment's order
 *   (`ties.ts`).
 * - `files`: one device stores files offline and names them in rows, reconnects, then stores one
 *   online and names it at once, and every device and the deployment agree on every row and every
 *   file's bytes (`files.ts`).
 * - `stored`: {@link StoredRule}: a replicated mutation stores files online, offline and
 *   in a nested call, and one that throws after storing stores none; the deployment keeps one copy
 *   of each, the device's upload, every read by minted or hosted id answers the bytes, the
 *   device's `signJwt` is the deployment's to answer, and a device-only action's
 *   `createFunctionHandle` and `log.audit` and a device-only mutation's `signJwt` are refused
 *   `EMBEDDED_UNSUPPORTED` (`stored.ts`).
 * - `nested`: {@link Seated}: what a replicated mutation's run spends, and what its nested calls
 *   carry, grow linearly with its nested calls; a call chained off an un-awaited one lands or the
 *   record is refused typed; and a run past Convex's 16 MiB of reads is refused where Convex's
 *   reads cross its limit, never for the replay's own, while one under it lands (`nested.ts`).
 * - `joined`: a revision checkpoint taken while a nested call is pending lands, taken after it on
 *   both sides; what a push reads of a row its replay read by `get` is reported (`joined.ts`).
 * - `ceiling`: {@link Predicted}: the largest replicated write a device runs, its
 *   replay's spend predicted, is applied by the deployment, and the next larger is refused on the
 *   device `limitExceeded` (`ceiling.ts`).
 * - `parity`: {@link Predicted} against plain Convex: each op at N and 10N as plain Convex runs
 *   it and as a replicated function runs it, written and read online and offline (`ceiling.ts`).
 * - `hosted-list`: a client's direct call appends to a list of 1,000 to 8,192 items, each append
 *   applied within the deployment's limits, its wall time reported; then one write of a list of
 *   8,192 items and one of a tree of 8,192 nodes are applied, and one placing an item past them is
 *   refused `limitExceeded`; a paper's 8,192 block ids moved and reversed are applied, for a field
 *   no device wrote holds no log (`hostedlist.ts`).
 * - `parts`: a list field whose value crosses a Convex document's bytes while its JSON stays
 *   inside the field bounds lands whole, on the deployment and a device (`parts.ts`).
 * - `removed`: a device offline removes an optional collaborative field, by patch and by replace,
 *   and the row ends absent on every holder, beside an edit what the edit left (`removed.ts`).
 * - `unread`: a field held empty at seq 0 that a hosted write starts and no page reads leaves the
 *   device, so a read of it waits or is refused rather than answering empty (`unread.ts`).
 * - `disclosed`: a page's run reads two rows and returns one: the other's title is never disclosed
 *   at a seq nor carried, and offline a query of it is refused (`disclosed.ts`).
 * - `tailed`: a `rows` read naming its followed fields carries a returned field's tail only when
 *   the row is unheld or the field `behind`, never an unreturned one's (`tailed.ts`).
 * - `disclose`: a mutation that patches a row its handler never read answers nothing of the row,
 *   and the device that wrote it settles it from its pages (`disclose.ts`).
 * - `signin`: Principle 4 for a row the device never held: a query call and a watch read it online
 *   only once the deployment's copy lands, signed out and right after a mid-session `setAuth` whose
 *   token names it, a call whose handler throws without the row included (`signin.ts`).
 * - `refs`: {@link Bound}: an id a device minted offline, held in an
 *   argument validated `v.string()` and stored as a string, reaches the deployment as the row's
 *   hosted id, whether its row settled before the write naming it or queued with it (`refs.ts`).
 * - `owners`: {@link Rendered}: a list item naming two rows a device minted offline, at keys a
 *   deployment's objects sort another way, renders each by its own hosted id (`owners.ts`).
 * - `minted`: {@link Named}: a burst of inserts, each writing its new row's id into a parent's
 *   collaborative list, online and offline, reads on a fresh device, on the deployment and on the
 *   writer as the rows' hosted ids, with no minted id in any answer, before and after more inserts
 *   while the fresh device watches, each pair crossing once with its entry: the bytes of pairs per
 *   change at 400 ids within twice those at 40 (`minted.ts`).
 * - `listed`: {@link Cost}: the bytes a one-row edit sends the device at 64 and 640 rows shown,
 *   each below plain Convex's answer of the query (`listed.ts`).
 * - `lazy`: a keystroke in a field a held list never reads reruns none of its 1 or 10 observers'
 *   pages (`lazy.ts`).
 * - `edited`: {@link Admitted}: a push of a record writing only plain fields makes one component
 *   call, and a second device holding the page receives at most two answers a change (`edited.ts`).
 * - `touched`: {@link Cost}: one change to 1,000 held pages, paged or asked at once, costs the
 *   device the bytes and page subscriptions it does at 100, beside plain Convex's (`touched.ts`).
 * - `cold`: {@link Start}: the counted parts of a device's cold start at 64 and 640 held rows
 *   (`cold.ts`).
 * - `gap`: {@link Cost}: a device beside plain Convex's own client on the same backend, each
 *   measure over 20 interleaved rounds, reported in a table (`gap.ts`).
 * - `relaunch`: {@link CatchUp}: a store holding 640 queries' pages, opened again while the
 *   application subscribes one, adds the queries it does holding 64 (`relaunch.ts`).
 * - `spread`: {@link Plain}: a document field reads exactly its declared object on a device and
 *   the deployment, so a write that spreads it back as read lands, online, offline, on a fresh
 *   store and a reopened one (`spread.ts`).
 * - `reads`: Principle 1 and {@link OwnWrites} (a device's own write reads back at once): offline,
 *   a held watch, a query call and a store reopened answer the device's commit, a built view
 *   joined with a rewritten row, an unindexed read with an inserted row and a refused watch with
 *   the row that lifts its refusal, and keep answering it once healed; and {@link Query}:
 *   a device run past a page's read limit is refused `limitExceeded` as the deployment's is
 *   (`reads.ts`).
 * - `idle`: replication reads `online` and `idle` only once nothing is queued, in flight or owed:
 *   a fresh signed-out store holding no query gets there, a watch subscribed again after a change
 *   holds nothing back, and a reopened page's first answer does (`idle.ts`).
 * - `actions`: the deployment's actions a device runs on its session: answered, a `ConvexError`,
 *   refused offline, lost with the socket and never sent again (`actions.ts`).
 * - `forged`: forged pushes refused before their run, writing nothing (`forged.ts`).
 * - `taken`: a page is handed no answer its store thread posted before it read a mutation the page
 *   had posted, so a whole-value write built on the answer keeps that write (`taken.ts`).
 * - `copied`: {@link Manifest} online: two watches reading the deployment's copy of a page of
 *   blocks back, while it and the devices type, insert and reconnect, never answer a row missing
 *   a required collaborative field, and {@link Unheld}: no keystroke naming a block the device has
 *   not landed is refused on the device while online (`copied.ts`).
 * - `letgo`: a field of a row a device inserted offline is let go once its insert settles and
 *   its record merges, in one session or reopened, so the deployment holds no pin of it (`letgo.ts`).
 * - `pushes`: a device's pushes write what it changed: a session that reads pages and writes
 *   nothing pushes nothing, and a keystroke's call carries no pin its pages still owe (`pushes.ts`).
 * - `behind`, `behind-limit`: a device returning behind a list's seed (`behind.ts`).
 * - `seeds`: what a hosted write and a settle of a list read, at N and 10N (`seeds.ts`).
 * - `inserts`: a device's inserts, each after the last, land at N and 10N at a flat cost per
 *   insert, and resolve offline against a deployment it never reaches (`inserts.ts`).
 * - `reclaim`: a device's store restored from an older copy of itself pushes under counters its
 *   copy already spent: the deployment answers it reclaimed, the device takes a fresh replica and
 *   pushes the rest, and nothing is lost or lands twice (`reclaim.ts`).
 * - `untyped`: pushes the deployment fails untyped (a bench-only tamper fails every call of more
 *   than one record, and every call of one poisoned record): each record a failed call carried goes
 *   alone, the poisoned one is refused through its stub and archived, and no failed call goes
 *   again as it was (`untyped.ts`).
 * - `posted`: `posted.ts`. `thrown`: `untyped.ts` with the failed calls refused by a `ConvexError`.
 * - `held`: {@link Held} and {@link Release}: a note never leaves the store while one watch hands
 *   it to the next, nor while the device's own write to it is pending after its page drops it, and
 *   it leaves once that write settled and no held query lists it; the settlement of a write of a
 *   collaborative field alone carries its row, and a row the device inserted that the deployment's
 *   run did not make leaves once its writes settle (`held.ts`).
 * - `refused`: {@link StoreRefused}: a held page whose row the device's
 *   store cannot key reports the store's refusal once, with its code, after one whole re-read,
 *   answers no stand-in, is read again on no device write, once on a change of the page, and
 *   once more when the row is fixed, which it then answers (`refused.ts`).
 * - `withheld`: {@link Withheld}: a query whose open its read refuses `limitExceeded` reports the
 *   refusal once, typed, goes out again on no device write, and opens once more on a reconnect,
 *   which it then answers (`withheld.ts`).
 * - `pulled`: a query whose read fails for the deployment's reason reports it alone, typed, and
 *   answers again on its next result; and a large pull's cost beside plain (`pulled.ts`).
 * - `open`: {@link Order}: a dropped page sends nothing, a first page's read carries the snapshot
 *   of the body it discloses, and the body and rows show after one round trip each (`open.ts`).
 * - `mismatch`: {@link Identities} (a deployment of another wire contract), in each
 *   direction: replication reads `offline` with no failure while every held query and query
 *   call answers the store and the deployment's own functions run, a write is kept unsent, one
 *   connection and one identity read per connection event, and a deploy of the device's contract
 *   attaches it with no reconnect and lands the write (`mismatch.ts`).
 * - `reset`: {@link Begin}, {@link Slices}, {@link Ended}: the component's stamp names another wire contract;
 *   a fresh device begins the reset once and holds its identity read until it ends, the reset runs
 *   in counted slices, hosted reads answer the rows at a plain query's cost and hosted writes land
 *   throughout, every collaborative field's value and every plain column stand, the search finds
 *   the title, and a hosted write on a deployment no device reaches begins the reset (`reset.ts`).
 * - `restore`: {@link Slices}: a paper of N blocks and one of 10N reset in turn: no slice fails, and
 *   slices, documents and milliseconds per block and per slice stay linear (`restore.ts`).
 * - `epochs`: a store meeting an identity answer of another contract keeps every row and each watch
 *   answers the store; the calls a device makes while its reset reopens its store all answer and
 *   land; a push sent again from an earlier epoch is refused and its write lands once
 *   (`epochs.ts`).
 * - `diverged`: a device reopened on its deployment restored past what it wrote and written on
 *   empties its store, keeping its device-only row, and another's unsent write lands (`diverged.ts`).
 * - `foreign`: a store synced with one deployment opened against another empties and replays its
 *   outbox there, each write landing once, with no reconnect loop, as does one that read a fresh
 *   deployment before its own write stamped it (`foreign.ts`).
 * - `terminal`: a push answer the device cannot take ends replication with its typed code, reported
 *   once, with no reconnect for it; writes stay kept and land once the network's return meets the
 *   deployment anew (`terminal.ts`).
 * - `gone`: a device's offline write to a note a hosted mutation deletes, whose fields the
 *   deployment collects, ends archived `rejected` and nothing waits for the field (`gone.ts`).
 * - `raw`: writes run without the replicated functions, with the Convex CLI (`raw.ts`).
 * - `reread`: {@link Settled}: a row the device inserted, which the deployment's copy of
 *   a query answered without before the row reached it, is read by every later call of the query,
 *   online, offline and in a store reopened (`reread.ts`).
 * - `refile`: {@link Transition}: a device's outline and page of blocks never list different
 *   blocks in one update across the refile of the blocks it adds (`refile.ts`).
 * - `lineage`: `lineage.ts`.
 * - `swapped`: {@link Transition}: a device's rows and their file URLs never number different
 *   rows in one update while a turn's URLs mint under the next turn, and each turn's answers
 *   cross from the store's thread in one message (`swapped.ts`).
 * - `stale`: {@link Call}: a query call after a released watch, after none, before its inserts
 *   settle and offline lists every block the device inserted, as does a watch opened after
 *   (`stale.ts`).
 * - `offline` (browsers): `drain` with the returning device's network going down and up
 *   (`context.setOffline`) while its store stays open, which its page hears as `offline` and
 *   `online`: it must report offline, and every keystroke it typed meanwhile lands once it is back.
 * - `restart` (browsers): two devices type while the deployment restarts under them (`run.ts` stops
 *   the backend and starts it on the same ports and storage): each must lose it and reconnect on
 *   its backoff, and every keystroke lands.
 * - `failover` (browsers): two devices, the first holding two tabs: every `FAILOVER`th keystroke
 *   its leader tab ends (closing, in Chromium crashing, or suspending, in turn) while the tab it
 *   types in follows it, which must take the store and keep its writes, {@link FailoverRule},
 *   {@link HandoffRule} and {@link LeaveRule}; a suspended tab resumes as the one it types in. A promotion whose open failed is counted with its error, and the device opens again
 *   in fresh tabs so the rest still run.
 * - `carried` (browsers): the follower's worker meets the store's files held as it takes the store,
 *   every write it had posted carried across (`carried.ts`).
 * - `reload` (browsers): a device whose last write stored a file ends its page by a reload offline
 *   or online, a navigation or a hide: the store must reopen with nothing thrown on the page, and
 *   the write land once back (`reload.ts`).
 * - `kinds`: three devices apply `bench/merge/src/merge/apps.rs`'s edit mix to one row holding
 *   every kind: rich text, text, count, set, map, an object with a list, a tree, a plain key and a
 *   list of row ids, a list of row ids of its own, and a page of blocks, each edit written by a
 *   nested mutation after a caught one that threw.
 * - `kinds-typed`: `kinds` below saturation: each device writes one record a second, an editing
 *   rate of structured fields (a toggle, a count, a tag), so the three together offer about 3 a
 *   second to one row, under the 3.5 a second the deployment commits.
 * - `drain-kinds`: `kinds` with `drain`'s returning device: its offline edits go in pushes past one
 *   read-ahead segment, so each call folds a writer's records of every kind at its boundary.
 *
 * Every typist types at its own rate, drawn from 5–8 keystrokes a second with Poisson arrivals,
 * runs at a cursor that jumps with probability 1/20 and backspaces with probability 1/10, each
 * draw from a generator seeded by `EMBEDDED_CHECKS_SEED` (7 by default) and the device; the
 * deployment's own writer types at `EMBEDDED_CHECKS_HOSTED_RATE` keystrokes a second (6). Each
 * typed scalar is a marker of its own (a CJK ideograph naming its device and keystroke), so every
 * other device's watch sees when it arrived (`visible`: keystroke → shown on another device).
 *
 * The checks assert no merge outcome: the whole-system oracle owns what became of each
 * keystroke. A run ends when every device is idle and shows the deployment's value, which bounds
 * the cost window it reports, never a verdict, and prints what the work cost against plain
 * Convex's control on the plain preview (`bench/runner/functions.ts`, `Verdicts.table`): failed
 * pushes, write conflicts per edit and those failed after their retries, documents read and
 * written per record, bytes each device received, and the latency a keystroke shows at on another
 * device, a write answers at, and a drain settles at. A device that cannot go on (a throw, or a
 * wait its bound ended), a record the deployment refused `EMBEDDED_INVARIANT` (read off the
 * function log as it lands, from the pushes that began once this check did), a run past its guard
 * or one whose devices committed no write ends the check red with the reason (`verdict.ts`,
 * `device.ts`). It writes `PREFIX.backend.SCALE.WORKLOAD.json` and exits 1 when red.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const plain = env.EMBEDDED_BENCH_PLAIN_URL;
const workload = env.EMBEDDED_LINEAR_PHASE ?? "";
const scale = Number(env.EMBEDDED_LINEAR_SCALES ?? 1000);
/** `NAME-edit`: the workload `NAME` driven through the positional `notes:edit`, the replaced-path stress. */
const edited = workload.endsWith("-edit");
const named = edited ? workload.slice(0, -"-edit".length) : workload;
const sized = /^(drain|drain-text)-([1-9]\d*)$/.exec(named);
const operations = Number(sized?.[2] ?? env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const settleMs = Number(env.EMBEDDED_CHECKS_SETTLE_MS ?? 60_000);
const STALL_REPORT_MS = 2000;
const drawSeed = Number(env.EMBEDDED_CHECKS_SEED ?? 7);
const guardMs = Number(env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000);
const hostedRate = Number(env.EMBEDDED_CHECKS_HOSTED_RATE ?? 6);
/** The browser each device runs in (`run.ts --host browser`), else each is a Node process. */
const browser = env.EMBEDDED_CHECKS_BROWSER;
const host = browser ?? "node";
/** The browser devices' built page (`bench/tabs.config.ts`). */
const built = env.EMBEDDED_CHECKS_PAGE;
/** Keystrokes of `failover`'s first device between the ends of its leader tab. */
const FAILOVER = 25;
const ENDINGS: readonly Exit[] = ["close", "crash", "suspend"];

/** How each check's devices type. */
interface Spec {
  readonly devices: number;
  readonly notes: number;
  /** The notes each device types into, in turn. */
  readonly into: (device: number) => number[];
  readonly drain?: boolean;
  /** The devices type into the notes' plain text rather than their rich text. */
  readonly plain?: boolean;
  /** The one device opens with no deployment, inserts the note and types before it replicates. */
  readonly late?: boolean;
  readonly kinds?: boolean;
  /** Records a second each typist writes, in place of a draw from 5 to 8. */
  readonly rate?: number;
  /** The deployment types beside the devices, as writer `devices`. */
  readonly hosted?: boolean;
  /** The returning device's network goes down and up while its store stays open. */
  readonly network?: boolean;
  /** The deployment restarts while the devices type. */
  readonly restart?: boolean;
  /** Every `failover`th keystroke of the first device, its leader tab ends. */
  readonly failover?: number;
}

const one = () => [0];
const spread = /^typists-([1-9]\d*)(?:-fields-([1-9]\d*))?$/.exec(named);
const SPECS: Record<string, Spec> = {
  converge: { devices: 3, notes: 1, into: one },
  drain: { devices: 2, notes: 1, into: one, drain: true },
  "drain-text": { devices: 2, notes: 1, into: one, drain: true, plain: true },
  late: { devices: 1, notes: 1, into: one, late: true },
  hosted: { devices: 2, notes: 1, into: one, hosted: true },
  kinds: { devices: 3, notes: 6, into: one, kinds: true },
  "kinds-typed": { devices: 3, notes: 6, into: one, kinds: true, rate: 1 },
  "drain-kinds": { devices: 2, notes: 6, into: one, kinds: true, drain: true },
  offline: { devices: 2, notes: 1, into: one, drain: true, network: true },
  restart: { devices: 2, notes: 1, into: one, restart: true },
  failover: { devices: 2, notes: 1, into: one, failover: FAILOVER },
  // Each its own devices and rows (`search.ts`, `files.ts`, `forged.ts`, `actions.ts`, `parts.ts`,
  // `nested.ts`, `unread.ts`, `signin.ts`, `refs.ts`, `spread.ts`, `reads.ts`, `stored.ts`, `idle.ts`,
  // `held.ts`, `paged.ts`, `open.ts`, `gone.ts`, `raw.ts`, `reread.ts`, `refile.ts`, `stale.ts`, `swapped.ts`, `unions.ts`): the rest of this file never
  // reads them.
  search: { devices: 3, notes: 0, into: one },
  "search-hosted": { devices: 0, notes: 0, into: one },
  batched: { devices: 0, notes: 0, into: one },
  "converge-plain": { devices: 0, notes: 0, into: one },
  ties: { devices: 0, notes: 0, into: one },
  files: { devices: 3, notes: 0, into: one },
  forged: { devices: 0, notes: 0, into: one },
  actions: { devices: 1, notes: 0, into: one },
  parts: { devices: 1, notes: 0, into: one },
  nested: { devices: 1, notes: 0, into: one },
  joined: { devices: 1, notes: 0, into: one },
  ceiling: { devices: 1, notes: 0, into: one },
  parity: { devices: 1, notes: 0, into: one },
  unread: { devices: 1, notes: 0, into: one },
  removed: { devices: 2, notes: 0, into: one },
  disclosed: { devices: 1, notes: 0, into: one },
  tailed: { devices: 0, notes: 0, into: one },
  disclose: { devices: 1, notes: 0, into: one },
  unlanded: { devices: 1, notes: 0, into: one },
  logs: { devices: 1, notes: 0, into: one },
  principal: { devices: 1, notes: 0, into: one },
  shared: { devices: 0, notes: 0, into: one },
  "shared-plain": { devices: 0, notes: 0, into: one },
  carry: { devices: 0, notes: 0, into: one },
  "carry-plain": { devices: 0, notes: 0, into: one },
  keyrings: { devices: 0, notes: 0, into: one },
  sealed: { devices: 0, notes: 0, into: one },
  sealedpeer: { devices: 0, notes: 0, into: one },
  directory: { devices: 0, notes: 0, into: one },
  signin: { devices: 1, notes: 0, into: one },
  refs: { devices: 1, notes: 0, into: one },
  owners: { devices: 1, notes: 0, into: one },
  spread: { devices: 2, notes: 0, into: one },
  blocks: { devices: 2, notes: 0, into: one },
  callsize: { devices: 1, notes: 0, into: one },
  nest: { devices: 1, notes: 0, into: one },
  minted: { devices: 2, notes: 0, into: one },
  epochs: { devices: 3, notes: 0, into: one },
  diverged: { devices: 1, notes: 0, into: one },
  foreign: { devices: 1, notes: 0, into: one },
  terminal: { devices: 1, notes: 0, into: one },
  settled: { devices: 1, notes: 0, into: one },
  handshake: { devices: 1, notes: 0, into: one },
  reads: { devices: 1, notes: 0, into: one },
  opening: { devices: 1, notes: 0, into: one },
  stored: { devices: 1, notes: 0, into: one },
  idle: { devices: 1, notes: 0, into: one },
  ended: { devices: 1, notes: 0, into: one },
  seeked: { devices: 1, notes: 0, into: one },
  reclaim: { devices: 1, notes: 0, into: one },
  untyped: { devices: 1, notes: 0, into: one },
  thrown: { devices: 1, notes: 0, into: one },
  posted: { devices: 1, notes: 0, into: one },
  held: { devices: 1, notes: 0, into: one },
  watch: { devices: 1, notes: 0, into: one },
  refused: { devices: 1, notes: 0, into: one },
  withheld: { devices: 1, notes: 0, into: one },
  pulled: { devices: 1, notes: 0, into: one },
  mismatch: { devices: 1, notes: 0, into: one },
  reset: { devices: 1, notes: 0, into: one },
  restore: { devices: 0, notes: 0, into: one },
  reload: { devices: 1, notes: 0, into: one },
  carried: { devices: 1, notes: 0, into: one },
  paged: { devices: 1, notes: 0, into: one },
  persisted: { devices: 1, notes: 0, into: one },
  resumed: { devices: 1, notes: 0, into: one },
  priority: { devices: 1, notes: 0, into: one },
  open: { devices: 1, notes: 0, into: one },
  listed: { devices: 1, notes: 0, into: one },
  lazy: { devices: 1, notes: 0, into: one },
  edited: { devices: 1, notes: 0, into: one },
  touched: { devices: 1, notes: 0, into: one },
  gap: { devices: 1, notes: 0, into: one },
  cold: { devices: 1, notes: 0, into: one },
  relaunch: { devices: 1, notes: 0, into: one },
  written: { devices: 1, notes: 0, into: one },
  gone: { devices: 1, notes: 0, into: one },
  reconnect: { devices: 2, notes: 0, into: one },
  midrun: { devices: 1, notes: 0, into: one },
  raw: { devices: 1, notes: 0, into: one },
  reread: { devices: 1, notes: 0, into: one },
  refile: { devices: 1, notes: 0, into: one },
  cutfold: { devices: 1, notes: 0, into: one },
  readlag: { devices: 1, notes: 0, into: one },
  lineage: { devices: 2, notes: 0, into: one },
  swapped: { devices: 1, notes: 0, into: one },
  stale: { devices: 1, notes: 0, into: one },
  taken: { devices: 1, notes: 0, into: one },
  stalled: { devices: 1, notes: 0, into: one },
  copied: { devices: 2, notes: 0, into: one },
  letgo: { devices: 1, notes: 0, into: one },
  pushes: { devices: 1, notes: 0, into: one },
  inserts: { devices: 1, notes: 0, into: one },
  behind: { devices: 2, notes: 0, into: one },
  "behind-limit": { devices: 2, notes: 0, into: one },
  seeds: { devices: 2, notes: 0, into: one },
  large: { devices: 1, notes: 0, into: one },
  "hosted-list": { devices: 0, notes: 0, into: one },
  unions: { devices: 1, notes: 0, into: one },
  plain: { devices: 2, notes: 0, into: one },
  structured: { devices: 4, notes: 0, into: one },
};
const spec: Spec | undefined =
  spread === null
    ? SPECS[sized === null ? named : sized[1]!]
    : {
        devices: Number(spread[1]),
        notes: Number(spread[2] ?? 1),
        into: (device) => [device % Number(spread[2] ?? 1)],
      };
/** The device that comes back: drain's second, which goes offline first, and late's only one. */
const returning = spec?.late === true ? 0 : 1;
/** The field a check's keystrokes, reads and archives name: the plain text where its spec says. */
const on: Record<string, boolean> = spec?.plain === true ? { plain: true } : {};

/** The text a device holding a note whole shows of it: `notes:text`'s, from the row it stores. */
const noted = (row: unknown): unknown =>
  spec?.plain === true ? record(row)?.plain : record(record(row)?.body)?.text;
if (browser !== undefined && built === undefined)
  throw new Error("browser devices need EMBEDDED_CHECKS_PAGE, the page bench/tabs.config.ts built");
if (url === undefined || spec === undefined)
  throw new Error(
    `the product checks need EMBEDDED_BENCH_URL and EMBEDDED_LINEAR_PHASE, one of ${Object.keys(SPECS).join(", ")}, typists-N or typists-N-fields-F`,
  );
/** What the browser checks' devices and their parent read of the spec. */
const { failover, network, restart } = spec;
const deployment: string = url;

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const edit = makeFunctionReference<"mutation">("notes:edit");
const write = makeFunctionReference<"mutation">("notes:write");
const retitle = makeFunctionReference<"mutation">("notes:retitle");
const list = makeFunctionReference<"query">("notes:list");
const text = makeFunctionReference<"query">("notes:text");
const whole = makeFunctionReference<"query">("notes:whole");
const kindsSeed = makeFunctionReference<"mutation">("kinds:seed");
const kindsEdit = makeFunctionReference<"mutation">("kinds:edit");
const kindsGet = makeFunctionReference<"query">("kinds:get");
const kindsNotes = makeFunctionReference<"query">("kinds:notes");
const plainSeed = makeFunctionReference<"mutation">("controls:seed");
const plainSet = makeFunctionReference<"mutation">("controls:set");
const plainPoint = makeFunctionReference<"query">("controls:point");
const plainCreate = makeFunctionReference<"mutation">("plain:create");
const plainEdit = makeFunctionReference<"mutation">("plain:edit");

/** The first marker; device d's keystroke k is `MARKS + d * operations + k`, typed as `scalar` of it. */
const MARKS = 0x4e00;
/** Private-use scalars: plane 15 then plane 16, minus each plane's two noncharacters. */
const PLANE15 = 0xf0000;
const PLANE16 = 0x100000;
const PLANE_SCALARS = 0xfffe;
const SCALARS = 2 * PLANE_SCALARS;
/** The scalar marker `id` is typed as: unique to its device and keystroke, 131,068 a run. */
const scalar = (id: number): number =>
  id - MARKS < PLANE_SCALARS ? PLANE15 + id - MARKS : PLANE16 + id - MARKS - PLANE_SCALARS;
/** Characters drain-text's rewrites hold at least: past `copyRebase`'s span bytes. */
const BULK = 4096;
/** Convex's code for a mutation every retry of which lost its OCC race (convex-backend `OCC_ERROR`). */
const OCC_EXHAUSTED = "OptimisticConcurrencyControlFailure";

const KINDS = [
  "text",
  "rich",
  "list",
  "tree",
  "map",
  "set",
  "count",
  "cell",
  "doc",
  "ids",
  "order",
];
/** The collaborative fields of the tables the devices hold. */
/** Every writer that types markers: the devices, and the deployment's own writer when it types. */
const writers = spec.devices + (spec.hosted ? 1 : 0);
if (writers * operations > SCALARS)
  throw new Error(`the product checks' markers cover ${SCALARS} keystrokes across devices`);
const now = () => performance.timeOrigin + performance.now();
/** A JSON replacer writing every object's keys in one order. */
const sorted = (_: string, held: unknown): unknown =>
  held !== null && typeof held === "object" && !Array.isArray(held)
    ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : 1)))
    : held;
/** The marker a scalar was typed as, or `undefined` for one no keystroke typed. */
const marker = (ch: string): number | undefined => {
  const code = ch.codePointAt(0)!;
  const at =
    code >= PLANE15 && code < PLANE15 + PLANE_SCALARS
      ? code - PLANE15
      : code >= PLANE16 && code < PLANE16 + PLANE_SCALARS
        ? code - PLANE16 + PLANE_SCALARS
        : -1;
  return at >= 0 && at < writers * operations ? MARKS + at : undefined;
};
/** The ids of the notes a `notes:list` page holds, or `undefined` for another answer. */
const decodeNoteIds = (answer: unknown): string[] | undefined => {
  if (typeof answer !== "object" || answer === null || !("page" in answer)) return undefined;
  if (!Array.isArray(answer.page)) return undefined;
  const page: unknown[] = answer.page;
  const ids: string[] = [];
  for (const note of page) {
    if (typeof note !== "object" || note === null || !("_id" in note)) return undefined;
    if (typeof note._id !== "string") return undefined;
    ids.push(note._id);
  }
  return ids;
};
/** The mutations a device's connection state counts in flight. */
const inflightOf = (state: unknown): number => {
  const count = record(record(state)?.session)?.inflightMutations;
  return typeof count === "number" ? count : 0;
};
const quantiles = (values: readonly number[]) => {
  const sorted = [...values].sort((a, b) => a - b);
  const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
  return { p50: at(0.5), p90: at(0.9), p99: at(0.99), count: sorted.length };
};

type Order =
  | { go: "type"; at: number }
  | { go: "offline" }
  | { go: "online" }
  | { go: "mark" }
  | { go: "count" }
  | { go: "control"; id: string }
  | { go: "settle" }
  | { go: "show" }
  | { go: "stall" }
  | { go: "close" };
/** What a device reports: each answer to an order, and each change of what it shows. */
type Report =
  | { done: "ready"; ids: string[] }
  | {
      done: "typed";
      born: [number, number][];
      removed: number[];
      local: number[];
      errors: string[];
      /** Each end of the device's leader tab, and whether the tab it typed in took over. */
      promotions: Promotion[];
      stranded: number[];
    }
  | { done: "offline"; replicaId: string | undefined }
  | { done: "online" }
  | { done: "counted"; jumps: number; ticks: number }
  | { done: "watching" }
  | { done: "controlled"; states: number }
  | {
      done: "settled";
      idle: boolean;
      /** The mutations the device counted in flight once settled. */
      inflight: number;
      state: unknown;
      fault: string | undefined;
      /** How often a browser device's replication left `online`. */
      drops: number | undefined;
      /** The texts the device showed of its notes since `mark`, each a state another writer's drain made visible. */
      jumps: number;
      /** The watch's answers since `mark`, changed or not: what the observer was told. */
      ticks: number;
    }
  | { done: "showing"; shown: string[]; seen: [number, number][]; owes: boolean }
  | { done: "closed"; calls: Sent[]; received: { bytes: number; frames: number } }
  /** The device could not go on: what it was doing, and why it is not replicating. */
  | { done: "failed"; error: string };

const role = env.EMBEDDED_CHECKS_DEVICE;
const verdict = new Verdict(out, scale, workload, host);
if (role === undefined) verdict.watch();
if (workload === "search") {
  const check = new SearchCheck({ url, scale, operations, out, stores, settleMs, guardMs });
  if (role === undefined) await check.parent(fileURLToPath(import.meta.url));
  else if (role === "writer") await check.writer(env.EMBEDDED_CHECKS_RUN!);
  else await check.device(Number(role), env.EMBEDDED_CHECKS_RUN!);
} else if (workload === "search-hosted") {
  await new SearchHostedCheck({ url, scale, out }).run();
} else if (workload === "files") {
  const check = new FilesCheck({ url, scale, operations, out, stores, settleMs, guardMs });
  if (role === undefined)
    await check.parent(fileURLToPath(import.meta.url), linearSizes(env).fileBytes);
  else await check.device(Number(role), env.EMBEDDED_CHECKS_RUN!);
} else if (workload === "actions") {
  await new ActionsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "forged") {
  await new ForgedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "nested") {
  await new NestedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "joined") {
  await new JoinedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "ceiling") {
  await new CeilingCheck({ url, scale, operations, out, stores, settleMs, guardMs, plain }).run();
} else if (workload === "parity") {
  await new CeilingCheck({
    url,
    scale,
    operations,
    out,
    stores,
    settleMs,
    guardMs,
    plain,
  }).parity();
} else if (workload === "parts") {
  await new PartsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "removed") {
  await new RemovedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "unread") {
  await new UnreadCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "disclosed") {
  await new DisclosedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "tailed") {
  await new TailedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "disclose") {
  await new DiscloseCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "unlanded") {
  await new UnlandedCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser === undefined || built === undefined ? undefined : { name: browser, built },
  ).run();
} else if (workload === "logs") {
  await new LogsCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser === undefined || built === undefined ? undefined : { name: browser, built },
  ).run();
} else if (workload === "shared") {
  await (
    browser === undefined || built === undefined
      ? new SharedCheck({ url, scale, operations, out, stores, settleMs, guardMs })
      : new ShareCheck(
          { url, scale, operations, out, stores, settleMs, guardMs },
          { name: browser, built },
        )
  ).run();
} else if (workload === "shared-plain") {
  await new SharedCheck({ url, scale, operations, out, stores, settleMs, guardMs }, true).run();
} else if (workload === "carry") {
  await new CarryCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "carry-plain") {
  await new CarryCheck({ url, scale, operations, out, stores, settleMs, guardMs }, true).run();
} else if (workload === "principal") {
  await new PrincipalCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "keyrings") {
  await new KeyringsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "sealed") {
  await new SealedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "sealedpeer") {
  await new SealedPeerCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "directory") {
  await new DirectoryCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "signin") {
  await new SigninCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "owners") {
  await new OwnersCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "refs") {
  await new RefsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "spread") {
  await new SpreadCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "blocks") {
  await new BlocksCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "minted") {
  await new MintedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "epochs") {
  await new EpochsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "diverged") {
  await new DivergedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "foreign") {
  const foreign = env.EMBEDDED_BENCH_FOREIGN_URL;
  if (foreign === undefined) throw new Error("foreign needs EMBEDDED_BENCH_FOREIGN_URL");
  await new ForeignCheck({ url, scale, operations, out, stores, settleMs, guardMs }, foreign).run();
} else if (workload === "terminal") {
  await new TerminalCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "settled") {
  await new SettledCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser === undefined || built === undefined ? undefined : { name: browser, built },
  ).run();
} else if (workload === "handshake") {
  await new HandshakeCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser === undefined || built === undefined ? undefined : { name: browser, built },
  ).run();
} else if (workload === "reads") {
  await new ReadsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "opening") {
  await new OpeningCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "stored") {
  await new StoredCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "reload") {
  if (browser === undefined || built === undefined)
    throw new Error("reload runs on browser devices");
  await new ReloadCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser,
    built,
    Number(env.EMBEDDED_CHECKS_RELOADS ?? 20),
  ).run();
} else if (workload === "carried") {
  if (browser === undefined || built === undefined)
    throw new Error("carried runs on browser devices");
  await new CarriedCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    browser,
    built,
  ).run();
} else if (workload === "idle") {
  await new IdleCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "ended") {
  await new EndedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "seeked") {
  await new SeekedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "nest") {
  await new NestCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "callsize") {
  await new CallSizeCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "reclaim") {
  await new ReclaimCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "posted") {
  await new PostedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "untyped" || workload === "thrown") {
  await new UntypedCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    workload === "thrown",
  ).run();
} else if (workload === "ties") {
  await new TiesCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "copied") {
  await new CopiedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "watch") {
  await new WatchCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "refused") {
  await new RefusedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "withheld") {
  await new WithheldCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "pulled") {
  await new PulledCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "mismatch") {
  await new MismatchCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "converge-plain") {
  await new ConvergePlainCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "batched") {
  await new BatchedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "reset") {
  await new ResetCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "restore") {
  await new RestoreCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (
  workload === "paged" ||
  workload === "persisted" ||
  workload === "resumed" ||
  workload === "priority"
) {
  await new PagedCheck({ url, scale, operations, out, stores, settleMs, guardMs }, workload).run();
} else if (workload === "open") {
  await new OpenCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "listed") {
  await new ListedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "lazy") {
  await new LazyCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "edited") {
  await new EditedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "touched") {
  await new TouchedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "cold") {
  await new ColdCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "gap") {
  await new GapCheck({ url, scale, operations, out, stores, settleMs, guardMs, plain }).run();
} else if (workload === "relaunch") {
  await new RelaunchCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "written") {
  await new WrittenCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "held") {
  await new HeldCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "large") {
  await new LargeCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "hosted-list") {
  await new HostedListCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "unions") {
  await new UnionsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "plain") {
  await new PlainCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "structured") {
  await new StructuredCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "reread") {
  await new RereadCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "lineage") {
  await new LineageCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "readlag") {
  await new ReadlagCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "cutfold") {
  await new CutfoldCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "refile") {
  await new RefileCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "swapped") {
  await new SwappedCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "stale") {
  await new StaleCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "stalled") {
  await new StalledCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "taken") {
  await new TakenCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "letgo") {
  await new LetgoCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "pushes") {
  await new PushesCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "inserts") {
  await new InsertsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "behind" || workload === "behind-limit") {
  await new BehindCheck(
    { url, scale, operations, out, stores, settleMs, guardMs },
    workload === "behind-limit",
  ).run();
} else if (workload === "seeds") {
  await new SeedsCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "gone") {
  await new GoneCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "reconnect") {
  await new ReconnectCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "midrun") {
  await new MidrunCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (workload === "raw") {
  await new RawCheck({ url, scale, operations, out, stores, settleMs, guardMs }).run();
} else if (role === undefined) await parent();
else await device(Number(role));

/** One device: opens, types on `type`, and answers each order with what it did and showed. */
async function device(index: number): Promise<void> {
  // A device whose parent is gone, however it went, has no one to report to: it ends.
  process.on("disconnect", () => process.exit(1));
  const run = env.EMBEDDED_CHECKS_RUN!;
  const into = spec!.into(index);
  /** The device's replica id, read off the calls it sends. */
  let replicaId: string | undefined;
  const at = join(stores, `checks-${run}-d${index}`);
  const wire = new PushWire();
  /** What the deployment sent this device over its socket, every frame. */
  const received = { bytes: 0, frames: 0 };
  const trace =
    env.EMBEDDED_BENCH_WIRE === undefined
      ? undefined
      : new WireTrace(env.EMBEDDED_BENCH_WIRE, index);
  const tabs =
    browser === undefined || built === undefined
      ? undefined
      : new BrowserReplica(browser, at, built, deployment, failover === undefined ? 1 : 2);
  /** The device on this process's store thread, its replica id read off the first call naming it. */
  const threaded = (): Replica => {
    const device: Replica = new Replica(join(at, "store.db"), url!, {
      taps: {
        received: (message) => {
          received.bytes += message.length;
          received.frames += 1;
          wire.received(message);
          trace?.received(message);
        },
        sent: (message) => {
          wire.sent(message);
          trace?.sent(message);
          if (replicaId !== undefined) return;
          replicaId = /"replicaId":"([0-9a-f]{32})"/.exec(message)?.[1];
        },
      },
    });
    return device;
  };
  const replica: ReplicaPort = tabs ?? threaded();
  const browsing = (): BrowserReplica => {
    if (tabs === undefined) throw new Error(`${workload} runs on browser devices`);
    return tabs;
  };
  const send = (report: Report, sent?: () => void) =>
    process.send!(report, undefined, undefined, sent);
  const me = new Device(replica, settleMs);
  me.watch();
  const seen = new Map<number, number>();
  let ids: string[] = [];
  let reporting: ReturnType<typeof setInterval> | undefined;
  /**
   * What the device shows, and whether it still owes a write not yet sent or answered.
   */
  const report = async (seenNow: [number, number][]) => {
    const owes = await replica.ahead();
    send({ done: "showing", shown, seen: seenNow, owes });
  };
  let marking = false;
  let jumps = 0;
  let ticks = 0;
  let shown: string[] = [];
  /** What the device's own keystrokes compute from: its latest shown text, then its own write's. */
  const view: string[] = [];
  let showing = false;
  const stops: (() => void)[] = [];
  /** Hold the run's notes and watch what this device shows, until the prefill has landed. */
  const attach = async () => {
    for (const stop of stops.splice(0)) stop();
    const held = await me.within(
      () => "the run's notes to land",
      replica.until(
        list,
        { run, paginationOpts: { numItems: spec!.notes, cursor: null } },
        (answer) => decodeNoteIds(answer)?.length === spec!.notes,
      ),
    );
    ids = decodeNoteIds(held) ?? [];
    if (spec!.kinds) {
      // An `ids` edit reads the run's notes, and a mutation builds every field of a row it reads:
      // the device holds them, fields loaded, for as long as it edits.
      await me.within(
        () => "the run's notes to load",
        new Promise<void>((ready) => {
          stops.push(
            replica.watch(kindsNotes, { run }, (answer) => {
              if (Array.isArray(answer) && answer.length === spec!.notes) ready();
            }),
          );
        }),
      );
      await me.within(
        () => "the kinds row to land",
        new Promise<void>((ready) => {
          stops.push(
            replica.watch(kindsGet, { run }, (row) => {
              if (row === null) return;
              shown = [JSON.stringify(row)];
              if (showing) void report([]);
              ready();
            }),
          );
        }),
      );
      return;
    }
    shown = ids.map(() => "");
    await me.within(
      () => "the notes' text to land",
      Promise.all(
        into.map(
          (note) =>
            new Promise<void>((ready) => {
              stops.push(
                replica.watch(whole, { id: ids[note]! }, (row) => {
                  const answer = noted(row);
                  if (typeof answer !== "string") return;
                  const at = now();
                  if (marking) ticks += 1;
                  if (marking && shown[note] !== answer) jumps += 1;
                  shown[note] = answer;
                  view[note] = answer;
                  for (const ch of answer) {
                    const typed = marker(ch);
                    if (typed === undefined || seen.has(typed)) continue;
                    if (Math.floor((typed - MARKS) / operations) !== index) seen.set(typed, at);
                  }
                  if (showing) void report([]);
                  if (Array.from(answer).length >= (spec!.late ? 0 : scale)) ready();
                }),
              );
            }),
        ),
      ),
    );
  };
  if (spec!.late) {
    await replica.open(false);
    await replica.mutation(seed, { run, count: spec!.notes });
  } else await replica.open(true);
  await attach();
  let random = drawSeed + index * 7919;
  const pick = (bound: number) => {
    random = (random * 1103515245 + 12345) % 2147483648;
    return bound <= 0 ? 0 : random % (bound + 1);
  };
  const uniform = () => pick(999_999) / 1_000_000;
  const len = (note: number) => Array.from(view[note] ?? "").length;
  const typeAll = async (startedAt: number) => {
    const born: [number, number][] = [];
    const removed: number[] = [];
    const local: number[] = [];
    const errors: string[] = [];
    const promotions: Promotion[] = [];
    const stranded: number[] = [];
    const rate = spec!.rate ?? 5 + pick(300) / 100;
    const cursors = new Map(into.map((note) => [note, pick(len(note))]));
    let due = startedAt;
    let typed: Promise<void>[] = [];
    for (let at = 0; at < operations; at += 1) {
      due += (-Math.log(1 - uniform()) * 1000) / rate;
      await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
      if (failover !== undefined && index === 0 && at % failover === failover - 1) {
        // Closing, crashing and suspending in turn; the keystrokes in flight cross the failover.
        const ending = ENDINGS[promotions.length % ENDINGS.length] ?? "close";
        promotions.push(
          await me.within(
            () => "the leader tab's failover",
            browsing().failover(ending, () =>
              replica.query(list, { run, paginationOpts: { numItems: 1, cursor: null } }),
            ),
          ),
        );
        await attach();
      }
      const arrived = now();
      const record = MARKS + index * operations + at;
      if (spec!.kinds) {
        const kind = KINDS[pick(KINDS.length - 1)]!;
        const params = [pick(999_999), pick(999_999), pick(999_999), pick(999_999)];
        typed.push(
          replica.mutation(kindsEdit, { run, kind, params }).then(
            () => {
              local.push(now() - arrived);
            },
            (error: unknown) => {
              errors.push(String(error).slice(0, 200));
            },
          ),
        );
        continue;
      }
      const note = into[at % into.length]!;
      let cursor = cursors.get(note)!;
      if (pick(19) === 0) cursor = pick(len(note));
      cursor = Math.min(cursor, len(note));
      const back = cursor > 0 && pick(9) === 0;
      if (!back) born.push([record, arrived]);
      if (!edited) {
        const chars = Array.from(view[note] ?? "");
        const gone = back ? chars.splice(cursor - 1, 1)[0] : undefined;
        if (!back) chars.splice(cursor, 0, String.fromCodePoint(scalar(record)));
        const after = chars.join("");
        view[note] = after;
        const answered = (
          spec!.plain === true
            ? replica.mutation(retitle, { id: ids[note]!, title: after })
            : replica.mutation(write, {
                id: ids[note]!,
                body: { text: after, marks: [] },
              })
        ).then(
          () => {
            local.push(now() - arrived);
            const was = gone === undefined ? undefined : marker(gone);
            if (was !== undefined) removed.push(was);
          },
          (error: unknown) => {
            if (error instanceof Stranded) stranded.push(record);
            else if (String(error).includes("EMBEDDED_INVARIANT"))
              send({ done: "failed", error: String(error).slice(0, 200) });
            else errors.push(String(error).slice(0, 200));
          },
        );
        typed.push(answered);
        cursors.set(note, cursor + (back ? -1 : 1));
        continue;
      }
      typed.push(
        replica
          .mutation(edit, {
            id: ids[note]!,
            pos: back ? cursor - 1 : cursor,
            remove: back ? 1 : 0,
            text: back ? "" : String.fromCodePoint(scalar(record)),
            mode: "type",
            ...on,
          })
          .then(
            (answer) => {
              local.push(now() - arrived);
              const { removed: gone } = answer as { after: string; removed: string };
              for (const ch of gone) {
                const was = marker(ch);
                if (was !== undefined) removed.push(was);
              }
            },
            (error: unknown) => {
              if (error instanceof Stranded) stranded.push(record);
              else if (String(error).includes("EMBEDDED_INVARIANT"))
                send({ done: "failed", error: String(error).slice(0, 200) });
              else errors.push(String(error).slice(0, 200));
            },
          ),
      );
      cursors.set(note, cursor + (back ? -1 : 1));
    }
    await Promise.all(typed);
    send({
      done: "typed",
      born,
      removed,
      local,
      errors,
      promotions,
      stranded,
    });
  };
  process.on("message", (order: Order) => {
    void (async () => {
      if (order.go === "type") await typeAll(order.at);
      else if (order.go === "offline") {
        // A device goes offline once it is idle: its pins have landed, so the field keeps the
        // base every record it types offline stands on.
        await replica.idle();
        if (network) await me.within(() => "the device to go offline", browsing().network(false));
        else {
          await replica.close();
          await replica.open(false);
        }
        send({ done: "offline", replicaId });
      } else if (order.go === "online") {
        if (network)
          await me.within(() => "the device to come back online", browsing().network(true));
        else {
          await replica.close();
          await replica.open(true);
          await attach();
        }
        send({ done: "online" });
      } else if (order.go === "mark") {
        marking = true;
        jumps = 0;
        ticks = 0;
      } else if (order.go === "count") {
        send({ done: "counted", jumps, ticks });
      } else if (order.go === "control") {
        let states = 0;
        let latest: string | undefined;
        await new Promise<void>((ready) => {
          stops.push(
            replica.watch(whole, { id: order.id }, (row) => {
              const answer = noted(row);
              if (typeof answer !== "string") return;
              if (latest !== undefined && latest !== answer) {
                states += 1;
                send({ done: "controlled", states });
              }
              latest = answer;
              ready();
            }),
          );
        });
        send({ done: "watching" });
      } else if (order.go === "settle") {
        await me.settled();
        const state = replica.state();
        send({
          done: "settled",
          idle: true,
          inflight: inflightOf(state),
          state,
          fault: me.reason,
          drops: tabs?.drops,
          jumps,
          ticks,
        });
      } else if (order.go === "stall") {
        await me.stall();
      } else if (order.go === "show") {
        showing = true;
        await report([...seen]);
        // Whether the device still owes a write changes without its watch answering again (its own
        // record's entries land as it already shows them), so it reports again until it closes.
        reporting = setInterval(() => void report([]), 250);
      } else if (order.go === "close") {
        clearInterval(reporting);
        await replica.destroy();
        send({ done: "closed", calls: wire.calls, received }, () => process.exit(0));
      }
    })();
  });
  send({ done: "ready", ids });
}

/** Seeds the run, drives one process a device through the check, and reports what they showed. */
async function parent(): Promise<void> {
  const stage = { at: "start", detail: (): string => "" };
  let scanned = 0;
  const begun = Date.now() / 1000;
  void new Marks(`${out}.backend.functions.jsonl`)
    .until(begun, (events) => {
      const fresh = events.slice(scanned);
      scanned = events.length;
      return fresh.some(
        ({ identifier, executionTimestamp, logLines }) =>
          identifier === "embedded:push" &&
          Number(executionTimestamp) >= begun &&
          JSON.stringify(logLines).includes("EMBEDDED_INVARIANT"),
      );
    })
    .then(
      () => verdict.fail(`the deployment refused a record EMBEDDED_INVARIANT at ${stage.at}`),
      () => undefined,
    );
  const guard = setTimeout(() => {
    console.error(stage.detail());
    send({ go: "stall" });
    setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage.at}`),
      STALL_REPORT_MS,
    );
  }, guardMs);
  const { devices: count, notes } = spec!;
  const run = crypto.randomUUID().slice(0, 8);
  const hosted = new ConvexHttpClient(url!);
  const live = new ConvexClient(url!);
  const until = <T>(
    query: FunctionReference<"query">,
    args: Record<string, unknown>,
    done: (answer: T) => boolean,
  ): Promise<void> =>
    new Promise((resolve) => {
      let stop = () => {};
      let ended = false;
      stop = live.onUpdate(query, args, (answer) => {
        if (ended || !done(answer as T)) return;
        ended = true;
        stop();
        resolve();
      });
    });
  stage.at = "seed";
  let hostedIds = spec!.late
    ? []
    : ((await hosted.mutation(seed, { run, count: notes })) as GenericId<"notes">[]);
  const prefill = spec!.kinds ? 0 : scale;
  for (const id of hostedIds)
    for (let at = 0; at < prefill; at += 50_000)
      await hosted.mutation(type, {
        id,
        text: "abcdefghijklmnopqrstuvwxyz ".repeat(1852).slice(0, Math.min(50_000, prefill - at)),
        ...on,
      });
  if (spec!.kinds) await hosted.mutation(kindsSeed, { run });

  const script = fileURLToPath(import.meta.url);
  const reports: Report[][] = [];
  const children: ReturnType<typeof fork>[] = [];
  const reap = () => {
    for (const child of children) if (child.exitCode === null) child.kill();
  };
  // Every way out (an end, a failure, the guard's exit, a signal) takes the devices with it.
  process.on("exit", reap);
  for (const signal of ["SIGTERM", "SIGINT"] as const)
    process.on(signal, () => {
      reap();
      process.exit(1);
    });
  const listeners: ((index: number, report: Report) => void)[] = [];
  for (let index = 0; index < count; index += 1) {
    reports.push([]);
    const child = fork(script, [], {
      env: { ...env, EMBEDDED_CHECKS_DEVICE: String(index), EMBEDDED_CHECKS_RUN: run },
    });
    child.on("exit", (code) => {
      if (code !== 0) verdict.fail(`device ${index} exited ${code} at ${stage.at}`);
    });
    child.on("message", (report: Report) => {
      if (report.done === "failed")
        verdict.fail(`device ${index} failed at ${stage.at}: ${report.error}`);
      reports[index]!.push(report);
      for (const listener of listeners.slice()) listener(index, report);
    });
    children.push(child);
  }
  /** Resolves with the first report of kind `done` from each of `from` (every device). */
  const all = <K extends Report["done"]>(
    done: K,
    from: number[] = children.map((_, at) => at),
  ): Promise<Extract<Report, { done: K }>[]> =>
    new Promise((resolve) => {
      const got = new Map<number, Extract<Report, { done: K }>>();
      const listener = (index: number, report: Report) => {
        if (report.done !== done || got.has(index) || !from.includes(index)) return;
        got.set(index, report as Extract<Report, { done: K }>);
        if (got.size === from.length) {
          listeners.splice(listeners.indexOf(listener), 1);
          resolve(from.map((at) => got.get(at)!));
        }
      };
      listeners.push(listener);
      for (const [index, held] of reports.entries())
        for (const report of held) listener(index, report);
    });
  const send = (order: Order, to: number[] = children.map((_, at) => at)) => {
    for (const at of to) children[at]!.send(order);
  };
  /**
   * The deployment's own writer: `operations` keystrokes at a typist's pace through the replicated
   * mutation, run by no device, its cursor kept on the text each write answers.
   */
  /**
   * The hosted writer's last write: the marker it typed, or the one its backspace took. A hosted
   * mutation returns once its write is queued, and the sequencer places it after, so the devices
   * agree only with a deployment that shows it.
   */
  let hostedLast: { code: number; present: boolean } | undefined;
  /** `hosted`'s reads after each hosted write: how long each took. */
  const readBack = { ms: [] as number[] };
  const phases = { committed: [] as [number, number][], read: [] as [number, number[]][] };
  /**
   * The hosted writer's keystrokes Convex refused once every retry lost its optimistic concurrency
   * race: plain Convex's outcome for two mutations on one document, counted in the `occ` column's
   * failed count, never red.
   */
  let hostedOcc = 0;
  const typeHosted = async (startedAt: number): Promise<Extract<Report, { done: "typed" }>> => {
    const born: [number, number][] = [];
    const removed: number[] = [];
    const errors: string[] = [];
    let length = scale;
    let cursor = 0;
    let due = startedAt;
    let random = 104_729;
    const pick = (bound: number) => {
      random = (random * 1103515245 + 12345) % 2147483648;
      return bound <= 0 ? 0 : random % (bound + 1);
    };
    for (let at = 0; at < operations; at += 1) {
      due += (-Math.log(1 - pick(999_999) / 1_000_000) * 1000) / hostedRate;
      await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
      if (pick(19) === 0) cursor = pick(length);
      cursor = Math.min(cursor, length);
      const back = cursor > 0 && pick(9) === 0;
      const typedMarker = MARKS + count * operations + at;
      if (!back) born.push([typedMarker, now()]);
      try {
        const answer = (await hosted.mutation(edit, {
          id: hostedIds[0]!,
          pos: back ? cursor - 1 : cursor,
          remove: back ? 1 : 0,
          text: back ? "" : String.fromCodePoint(scalar(typedMarker)),
          mode: "type",
          ...on,
        })) as { after: string; removed: string };
        length = Array.from(answer.after).length;
        if (!back) phases.committed.push([typedMarker, now()]);
        for (const ch of answer.removed) {
          const was = marker(ch);
          if (was !== undefined) removed.push(was);
        }
        // A backspace is witnessed only when it took a marker: a seed character is not unique.
        const took = Array.from(answer.removed)[0];
        hostedLast = back
          ? took === undefined || marker(took) === undefined
            ? undefined
            : { code: took.codePointAt(0)!, present: false }
          : { code: scalar(typedMarker), present: true };
        if (hostedLast !== undefined) {
          const asked = now();
          const read = (await hosted.query(text, { id: hostedIds[0]!, ...on })) as string | null;
          readBack.ms.push(now() - asked);
          phases.read.push([asked, Array.from(read ?? "").flatMap((ch) => marker(ch) ?? [])]);
        }
      } catch (error) {
        if (Code.decode(error) === OCC_EXHAUSTED) hostedOcc += 1;
        else errors.push(String(error).slice(0, 200));
        if (!back) born.pop();
      }
      cursor += back ? -1 : 1;
    }
    return {
      done: "typed",
      stranded: [],
      born,
      removed,
      local: [],
      errors,
      promotions: [],
    };
  };

  /**
   * The plain Convex control on the plain preview: a client a device calls `plain:edit`, a read,
   * a caught nested throw and a nested write of one row, at the device's rate and count, so the
   * plain preview's function log counts the conflicts plain Convex meets for the same workload;
   * the edits Convex refused once every retry lost its race are counted here.
   */
  const typePlain = async (
    url: string,
    startedAt: number,
  ): Promise<{ failed: number; local: number[] }> => {
    const seeder = new ConvexHttpClient(url);
    const paper = await seeder.mutation(plainCreate, { run: `${run}-kinds` });
    let failed = 0;
    const local: number[] = [];
    await Promise.all(
      Array.from({ length: spec!.devices }, async (_, device) => {
        const client = new ConvexClient(url);
        let random = 7 + device * 7919;
        const uniform = () => {
          random = (random * 1103515245 + 12345) % 2147483648;
          return (random % 1_000_000) / 1_000_000;
        };
        const rate = spec!.rate ?? 5 + uniform() * 3;
        const sent: Promise<void>[] = [];
        let due = startedAt;
        for (let at = 0; at < operations; at += 1) {
          due += (-Math.log(1 - uniform()) * 1000) / rate;
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
          const arrived = now();
          sent.push(
            client.mutation(plainEdit, { paper, run: `${run}-${device}-${at}` }).then(
              () => {
                local.push(now() - arrived);
              },
              (error: unknown) => {
                if (Code.decode(error) === OCC_EXHAUSTED || String(error).includes(OCC_EXHAUSTED))
                  failed += 1;
              },
            ),
          );
        }
        await Promise.all(sent);
        await client.close();
      }),
    );
    return { failed, local };
  };

  stage.at = "open";
  await all("ready");
  const extra: Record<string, unknown> = {};
  if (spec!.drain) {
    send({ go: "offline" }, [returning]);
    await all("offline", [returning]);
  }
  if (spec!.plain === true) {
    for (let at = 0; at < 3; at += 1) {
      const id = hostedIds[0]!;
      const before = Array.from(((await hosted.query(text, { id, ...on })) as string) ?? "").length;
      const fill = String.fromCodePoint(0x61 + at).repeat(Math.max(BULK, before + 1));
      await hosted.mutation(edit, { id, pos: 0, remove: before, text: fill, ...on });
      await until<string | null>(text, { id, ...on }, (shown) => shown === fill);
    }
  }
  /**
   * Asks `run.ts`, which runs the backend, to restart it; resolves with how long the deployment
   * was gone, once it answers again.
   */
  const askRestart = (): Promise<number> =>
    new Promise((resolve, reject) => {
      const asked = now();
      if (process.send === undefined) {
        reject(new Error("the restart check needs run.ts's channel to the backend"));
        return;
      }
      process.once("message", (answer: unknown) => {
        const restarted =
          typeof answer === "object" && answer !== null && "restarted" in answer
            ? answer.restarted
            : false;
        if (restarted === true) resolve(now() - asked);
        else reject(new Error("the backend did not restart"));
      });
      process.send({ restart: true });
    });
  let started = now();
  let drainSince = 0;
  stage.at = "type";
  send({ go: "type", at: started });
  const typedHosted = spec!.hosted ? typeHosted(started) : undefined;
  const typedPlain =
    plain !== undefined && !spec!.drain && !spec!.late && !restart && failover === undefined
      ? typePlain(plain, started)
      : undefined;
  const restarted = restart ? askRestart() : undefined;
  const typed = await all("typed");
  const hostedTyped = await typedHosted;
  if (typedPlain !== undefined) {
    const control = await typedPlain;
    extra.plain = { failed: control.failed, local: quantiles(control.local) };
  }
  if (restarted !== undefined) extra.restartMs = await restarted;
  const finished = now();
  const promotions = typed.flatMap((report) => report.promotions);
  const unpromoted = promotions.filter((promotion) => !promotion.promoted);
  if (failover !== undefined)
    extra.failovers = {
      count: promotions.length,
      failed: unpromoted.length,
      crashed: promotions.filter((promotion) => promotion.ending === "crash").length,
      suspended: promotions.filter((promotion) => promotion.ending === "suspend").length,
      stranded: promotions.reduce((sum, promotion) => sum + promotion.stranded, 0),
      unwarned: promotions.reduce((sum, promotion) => sum + promotion.unwarned, 0),
      ms: quantiles(promotions.map((promotion) => promotion.ms)),
      errors: [...new Set(unpromoted.map((promotion) => promotion.error))].slice(0, 3),
    };
  if (spec!.drain || spec!.late) {
    stage.at = "drain";
    drainSince = Date.now() / 1000;
    started = now();
    send({ go: "mark" });
    send({ go: "online" }, [returning]);
    await all("online", [returning]);
    extra.drainOnlineMs = now() - started;
  }
  stage.at = "settle";
  send({ go: "settle" });
  const settled = await all("settled");
  if (spec!.drain || spec!.late) extra.drainSettledMs = now() - started;
  if (spec!.late) {
    const listed = (await hosted.query(list, {
      run,
      paginationOpts: { numItems: notes, cursor: null },
    })) as { page: { _id: GenericId<"notes"> }[] };
    hostedIds = listed.page.map((note) => note._id);
  }

  stage.at = "agree";
  const deployed = async (): Promise<string[]> =>
    spec!.kinds
      ? [JSON.stringify(await hosted.query(kindsGet, { run }))]
      : ((await Promise.all(hostedIds.map((id) => hosted.query(text, { id, ...on })))) as string[]);
  const normalize = (value: string, ids: readonly string[]): string => {
    if (!spec!.kinds) return value;
    const row = JSON.parse(value) as Record<string, unknown> | null;
    if (row === null) return "null";
    const fields = Object.fromEntries(
      Object.entries(row).filter(([key]) => key !== "_id" && key !== "_creationTime"),
    );
    const nested = (fields.nested ?? {}) as Record<string, unknown>;
    const held = nested.ids as string[] | undefined;
    if (held !== undefined) fields.nested = { ...nested, ids: held.map((id) => ids.indexOf(id)) };
    const order = fields.order as string[] | undefined;
    if (order !== undefined) fields.order = order.map((id) => ids.indexOf(id));
    return JSON.stringify(fields, sorted);
  };
  const ready = await all("ready");
  const latest = new Map<number, string[]>();
  const owing = new Map<number, boolean>();
  let target = await deployed();
  const watching: (() => void)[] = [];
  // A device is idle once every push it sent is answered; the sequencer may still be placing
  // records and the feeds bringing them, so every check waits until the values agree.
  const agree = new Promise<void>((resolve) => {
    const taken = new Set(typed.flatMap((report) => report.removed));
    const check = () => {
      const shows = (code: number) =>
        Array.from(target[0] ?? "").some((ch) => ch.codePointAt(0) === code);
      const landed =
        hostedLast === undefined ||
        (hostedLast.present
          ? shows(hostedLast.code) || taken.has(marker(String.fromCodePoint(hostedLast.code)) ?? -1)
          : !shows(hostedLast.code));
      const agreed = children.every(
        (_, index) =>
          owing.get(index) === false &&
          (spec!.kinds
            ? latest.get(index)?.[0] !== undefined &&
              normalize(latest.get(index)![0]!, ready[index]!.ids) ===
                normalize(target[0]!, hostedIds)
            : spec!.into(index).every((note) => latest.get(index)?.[note] === target[note])),
      );
      if (!landed || !agreed) return;
      // No device owes a write: the deployment's value is read again, so a poll older than the
      // writes the devices settled can pass none of them.
      void deployed().then((read) => {
        target = read;
        if (sameTarget()) resolve();
      });
    };
    const sameTarget = () =>
      children.every((_, index) =>
        spec!.kinds
          ? normalize(latest.get(index)![0]!, ready[index]!.ids) ===
            normalize(target[0]!, hostedIds)
          : spec!.into(index).every((note) => latest.get(index)?.[note] === target[note]),
      );
    listeners.push((index, report) => {
      if (report.done !== "showing") return;
      latest.set(index, [...report.shown]);
      owing.set(index, report.owes);
      check();
    });
    // The deployment may still move after the devices settle: its answers are watched until they agree.
    if (spec!.kinds)
      watching.push(
        live.onUpdate(kindsGet, { run }, (row) => {
          target = [JSON.stringify(row)];
          check();
        }),
      );
    else
      for (const [at, id] of hostedIds.entries())
        watching.push(
          live.onUpdate(text, { id, ...on }, (shown) => {
            target = target.with(at, shown as string);
            check();
          }),
        );
  });
  stage.detail = () =>
    JSON.stringify([...latest].map(([index, shown]) => [index, shown.map((t) => t.length)]));
  const showing = all("showing");
  send({ go: "show" });
  const seen = (await showing).map((report) => report.seen);
  await agree;
  for (const stop of watching) stop();
  let control = 0;
  let told = { jumps: 0, ticks: 0 };
  if (spec!.drain) {
    const observers = children.map((_, at) => at).filter((at) => at !== returning);
    send({ go: "count" }, observers);
    const counted = await all("counted", observers);
    told = {
      jumps: Math.max(...counted.map((held) => held.jumps)),
      ticks: Math.max(...counted.map((held) => held.ticks)),
    };
    const [watched] = (await hosted.mutation(seed, {
      run: `${run}-control`,
      count: 1,
    })) as string[];
    send({ go: "control", id: watched! }, observers);
    await all("watching", observers);
    await hosted.mutation(edit, {
      id: watched!,
      pos: 0,
      remove: 0,
      text: "c",
      mode: "type",
      ...on,
    });
    control = Math.min(...(await all("controlled", observers)).map((held) => held.states));
  }
  const ended = now();
  const final = await deployed();
  if (spec!.drain && spec!.kinds !== true) {
    const control = plain === undefined ? hosted : new ConvexHttpClient(plain);
    const [seeded] = (await control.mutation(plainSeed, { run, count: 1 })) as string[];
    const body = final[0] ?? "";
    const began = now();
    for (let at = 0; at < operations; at += 1)
      await control.mutation(plainSet, { id: seeded!, body: `${at}${body}` });
    extra.plainDrainMs = now() - began;
    if (plain !== undefined) {
      const writer = new ConvexClient(plain);
      const watcher = new ConvexClient(plain);
      const [row] = (await writer.mutation(plainSeed, { run: `${run}-ws`, count: 1 })) as string[];
      const shown: number[] = [];
      let from = 0;
      const all = new Promise<void>((resolve) => {
        watcher.onUpdate(plainPoint, { run: `${run}-ws`, nonce: 0 }, (held: unknown) => {
          const at = Number.parseInt(String(Object(held).body), 10);
          if (from === 0 || Number.isNaN(at) || !String(Object(held).body).includes("~")) return;
          for (let next = shown.length; next <= at; next += 1) shown.push(now() - from);
          if (shown.length >= operations) resolve();
        });
      });
      await new Promise((resolve) => setTimeout(resolve, 1000));
      from = now();
      await Promise.all(
        Array.from({ length: operations }, (_, at) =>
          writer.mutation(plainSet, { id: row!, body: `${at}~${body}` }),
        ),
      );
      const answered = now() - from;
      await all;
      extra.plainSocket = { answeredMs: answered, visible: quantiles(shown) };
      await writer.close();
      await watcher.close();
    }
  }

  stage.at = "close";
  const closed = all("closed");
  send({ go: "close" });
  const closedAll = await closed;
  if (spec!.drain && spec!.kinds !== true) {
    const wire = new PushWire();
    wire.calls.push(...(closedAll[returning]?.calls ?? []));
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    await marks.fence(hosted);
    const calls = PushCalls.report(wire, marks.lines(drainSince));
    extra.pushCalls = calls;
    extra.drainCalls = (closedAll[returning]?.calls ?? [])
      .filter((call) => call.records > 0)
      .map((call) => ({
        wall: call.wall,
        at: call.at,
        ms: call.ms ?? 0,
        records: call.records,
        bytes: call.bytes,
        failed: call.failed !== undefined,
      }));
    console.info(`pushCalls: ${JSON.stringify({ ...calls, all: undefined })}`);
  }

  const writes = hostedTyped === undefined ? typed : [...typed, hostedTyped];
  const unwarned = promotions.reduce((sum, promotion) => sum + promotion.unwarned, 0);
  const records = typed.reduce((sum, report) => sum + report.local.length, 0);
  const checks = closedAll.map((report, index) => ({
    device: index,
    receivedBytes: report.received.bytes,
    receivedFrames: report.received.frames,
    failedWrites: typed[index]!.errors.length,
    errors: typed[index]!.errors.slice(0, 3),
    inflight: settled[index]!.inflight,
  }));
  const failures = [
    ...checks.flatMap((check) => [
      ...(check.inflight === 0
        ? []
        : [`device ${check.device} went idle counting ${check.inflight} mutations in flight`]),
      ...(check.failedWrites === 0
        ? []
        : [
            `device ${check.device}'s own run failed ${check.failedWrites} keystrokes: ${check.errors[0] ?? ""}`,
          ]),
    ]),
    ...(records === 0 ? ["the devices committed no write"] : []),
    ...(restart
      ? settled.flatMap((held, index) =>
          held.drops === 0 ? [`device ${index} never lost the deployment to its restart`] : [],
        )
      : []),
    ...(failover !== undefined && promotions.length === 0 ? ["no leader tab ended"] : []),
    ...(unwarned === 0 ? [] : [`${unwarned} writes left with their tab, its page warning of none`]),
    ...(unpromoted.length === 0
      ? []
      : [
          `${unpromoted.length} of ${promotions.length} promotions failed: ${unpromoted[0]?.error ?? ""}`,
        ]),
  ];
  if (failover !== undefined)
    extra.stranded = typed.reduce((sum, report) => sum + report.stranded.length, 0);
  if (hostedTyped !== undefined) {
    extra.hostedOcc = hostedOcc;
    extra.hostedFailed = hostedTyped.errors.length;
    extra.readBack = { writes: readBack.ms.length, ms: quantiles(readBack.ms) };
  }

  const born = new Map<number, number>();
  for (const report of writes)
    for (const [typedMarker, at] of report.born) born.set(typedMarker, at);
  const visible: number[] = [];
  for (const held of seen)
    for (const [typedMarker, at] of held) {
      const from = born.get(typedMarker);
      if (from !== undefined) visible.push(at - from);
    }
  if (spec!.drain)
    extra.returned = seen.map((held) =>
      quantiles(
        held.flatMap(([typedMarker, at]) => {
          const from = born.get(typedMarker);
          return from === undefined ? [] : [at - Math.max(from, drainSince * 1000)];
        }),
      ),
    );
  const keystrokes = spec!.drain ? operations : operations * count;
  const row: Row = {
    browser: host,
    scale,
    workload,
    ops: keystrokes,
  };
  const report = {
    browser: host,
    rows: [row],
    timed: [started / 1000, ended / 1000],
    check: {
      pass: failures.length === 0,
      failures,
      ...(spec!.drain
        ? {
            clean: {
              states: told.jumps,
              calls: (closedAll[returning]?.calls ?? []).filter((call) => call.records > 0).length,
              ticks: told.ticks,
              control,
            },
          }
        : {}),
      driver: edited ? "notes:edit (replaced-path stress)" : "notes:write and notes:retitle",
      devices: checks,
    },
    visible: quantiles(visible),
    local: quantiles(typed.flatMap((held) => held.local)),
    convergeMs: ended - finished,
    ...extra,
  };
  if (out !== undefined) {
    const path = `${out}.backend.${scale}.${workload}.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
    await writeFile(
      `${out}.backend.${scale}.${workload}.phases.json`,
      JSON.stringify({ operations, drainSince, born: [...born], seen, ...phases }),
    );
  }
  console.info(`check ${workload}: ${JSON.stringify(report.check)}`);
  clearTimeout(guard);
  await live.close();
  process.exit(failures.length === 0 ? 0 : 1);
}
