/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race merge`
 * (`bench/walker.config.ts` bundles it):
 *
 * - `scale` runs the quadratics audit's TypeScript gates, each at `n` and `10n`
 *   (`walker/scale.ts`);
 * - `chunk search <seeds> [control]`, `chunk marks <seeds> [untranslated|positional|reverse]`,
 *   `chunk hostile`, `chunk codec` and `chunk lists <seeds> [key]` run the chunk core's
 *   adversarial search, with and without marks, its hostile span, its codec fixtures and the
 *   lists search, as `crates/bench/src/merge/chunk.rs` does (`walker/chunk.ts`,
 *   `walker/chunklists.ts`): every line must match;
 * - `component [gate]` runs lane 6's gates of the chunked field's component code over a counted
 *   model of Convex's transactions (`walker/component.ts`);
 * - `chunkload <url> <log> [writers] [keys] [phases]` drives the bench app's chunked settle module
 *   on a preview and counts T1 to T3 from the function log a tail writes to `log`, at `w k`, `w
 *   10k` and `10w k`, or at each `writers:keys` of `phases` (`walker/chunkload.ts`);
 * - `fold replay <trace.json>...` runs each trace through the order-independent fold, as
 *   `crates/bench/src/merge/fold.rs replay` does (`walker/fold.ts`): every line must match;
 * - `fence` holds `Marks.fence` to its log's events over a stand-in for `convex logs`: many fences
 *   in one checker, and one the stand-in is killed in (`walker/fence.ts`);
 * - `fieldlog <url> <log>` drives the field log through `embedded:push` and `embedded:pull` against
 *   a backend whose function log `log` holds (`walker/fieldlog.ts`);
 * - `publish` counts what republishing a watched answer of `n` and `10n` rows spends, as
 *   `walker/publish.ts` does (H1, H7, H8);
 * - `runs` counts the runs one push's placing holds and its pages store at `n` and `10n` typed or
 *   wholly replaced records, as `walker/runs.ts` does;
 * - `walk` and `walkparity`: a run's cost a record at `n` and `10n`, and its two paths' parity;
 * - `unplaced`: the records a push runs alone when its run holds one unplaced record;
 * - `hosted` counts the runs, writers and bytes a text's pages hold after `n` and `10n` hosted
 *   single-character writes, as `walker/hosted.ts` does;
 * - `dots` counts the deployment dots and ids minted twice over a stale tail and a field written
 *   twice in one hosted call, and an adoption's reads, as `walker/dots.ts` does;
 * - `located` holds the compile's positions to the whole-text compile over drawn histories and
 *   counts what one write's compile spends on chains, marks and a heading, as
 *   `walker/located.ts` does;
 * - `shells` counts the results an answer reads under one optimistic update over `n` and `10n`
 *   watched queries, as `walker/shells.ts` does;
 * - `known` counts the fingerprint bytes a re-run's pieces take and the rows its answer carries
 *   over a held page of `n` and `10n` rows, as `walker/known.ts` does;
 * - `addressed` counts the `normalizeId` calls a bare-id read and patch make over `n` and `10n`
 *   tables, as `walker/addressed.ts` does;
 * - `bound` counts what one record's lineage lookups touch after `m` and `10m` records named a
 *   minted id each, as `walker/bound.ts` does (S10);
 * - `seats` counts what seating one nested call touches of a ledger after `v` and `10v` rows, as
 *   `walker/seats.ts` does (S9);
 * - `sliced` counts the tombstones each slice of a reset clearing `d` and `10d` rows walks, as
 *   `walker/sliced.ts` does (S12);
 * - `prepared` counts the rows `_settle:rows` reads and the records `fields/walk` walks a record a
 *   push call settles, over `n` and `10n` records forced into runs of two, as `walker/prepared.ts`
 *   does (S8);
 * - `finds` counts the elements `find` visits a placing of `u` and `10u` typed units and a cut of
 *   `m` and `10m` mark stretches, as `walker/finds.ts` does (G6, G7);
 * - `collected` counts the tombstones each step of a collect pass clearing `d` and `10d`
 *   documents a field walks, as `walker/collected.ts` does (G2);
 * - `backlog` counts the documents the fold passes read over `b` and `10b` rendered rows past
 *   the cursor of a text and of a list, as `walker/backlog.ts` does (3d, the list drain);
 * - `written` counts what a shared run of `r` and `10r` records patching one row touches a
 *   record, as `walker/written.ts` does (S3);
 * - `split` opens a page whose rows exceed one transaction's reads or one return and reads its
 *   pending pieces, counting each run's and read's return, as `walker/split.ts` does;
 * - `posts` counts the messages one mutation crosses between a page and its worker with `n` and
 *   `10n` watches open, as `walker/posts.ts` does (B7);
 * - `failover` counts what a leader change with `n` and `10n` followers and `k` mutations in flight
 *   spends, as `walker/failover.ts` does;
 * - `ingress` counts the input buffers and text moves `n` and `10n` turns of one frame each
 *   spend, as `walker/ingress.ts` does (H3, H10);
 * - `cuts [n]` counts what a list's cut allocates, removes and places between two renderings of
 *   `n` and `10n` items, as `walker/cuts.ts` does;
 * - `block <dir>` writes the inputs `Block.encode` packs, which `crates/bench/src/scale/block.rs`
 *   unpacks as a device does (`walker/block.ts`);
 * - `frames` prints the wire fixtures, as `crates/bench/src/derive/frames.rs` does.
 */
import { frames } from "./walker/frames";
import { FenceGate } from "./walker/fence";
import { FieldLog } from "./walker/fieldlog";
import { FoldReplay } from "./walker/fold";
import { ChunkParity } from "./walker/chunk";
import { ComponentGate } from "./walker/component";
import { ChunkLoad } from "./walker/chunkload";
import { decodeNamed } from "./linear/chunkkinds";
import { EmbeddedInvariantError } from "../src/lib/error";
import { PublishCost } from "./walker/publish";
import { ShellCost } from "./walker/shells";
import { RunsCost } from "./walker/runs";
import { CaughtCost } from "./walker/caught";
import { PushingCost } from "./walker/pushing";
import { BoundCost } from "./walker/bound";
import { SeatCost } from "./walker/seats";
import { SliceCost } from "./walker/sliced";
import { PreparedCost } from "./walker/prepared";
import { FindCost } from "./walker/finds";
import { CollectCost } from "./walker/collected";
import { BacklogCost } from "./walker/backlog";
import { WrittenCost } from "./walker/written";
import { WalkCost } from "./walker/walkcost";
import { WalkParity } from "./walker/walkparity";
import { HostedCost } from "./walker/hosted";
import { DotReuse } from "./walker/dots";
import { LocatedCheck } from "./walker/located";
import { CloneCost } from "./walker/clones";
import { PostCost } from "./walker/posts";
import { AuthSwitchCost } from "./walker/authswitch";
import { CarryCost } from "./walker/carry";
import { FailoverCost } from "./walker/failover";
import { IngressCost } from "./walker/ingress";
import { BlockCases } from "./walker/block";
import { CutCost } from "./walker/cuts";
import { SownParts } from "./walker/parts";
import { SownCost } from "./walker/sown";
import { KnownCost } from "./walker/known";
import { SplitCost } from "./walker/split";
import { AddressCost } from "./walker/addressed";
import { Scale } from "./walker/scale";
import { UnplacedRun } from "./walker/unplaced";
import { NamedSpell } from "./walker/named";

const [command, ...rest] = process.argv.slice(2);
if (command === "scale") {
  const { lines, flat } = await Scale.run();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "chunk") {
  if (!ChunkParity.run(rest)) process.exitCode = 1;
} else if (command === "component") {
  if (!(await ComponentGate.run(rest))) process.exitCode = 1;
} else if (command === "chunkload" && rest.length >= 2) {
  const [url = "", log = "", writers = "4", keys = "50", phases, kind = "text"] = rest;
  const named = decodeNamed(kind);
  if (named === undefined) throw new EmbeddedInvariantError(`chunkload: no kind ${kind}`);
  if (!(await ChunkLoad.run(url, log, Number(writers), Number(keys), phases, named)))
    process.exitCode = 1;
} else if (command === "named" && rest[0] !== undefined) {
  if (!NamedSpell.run(rest[0])) process.exitCode = 1;
} else if (command === "fold" && rest[0] === "replay") {
  FoldReplay.run(rest.slice(1));
} else if (command === "fence" && rest[0] === "emit") {
  FenceGate.emit();
} else if (command === "fence" && rest[0] === "check") {
  const [, log = "", mode = "loop", fences = "0"] = rest;
  await FenceGate.check(log, mode, Number(fences));
} else if (command === "fence") {
  if (!(await FenceGate.run(process.execPath, process.argv[1] ?? ""))) process.exitCode = 1;
} else if (command === "fieldlog" && rest.length === 2) {
  const [url = "", log = ""] = rest;
  if (!(await FieldLog.run(url, log))) process.exitCode = 1;
  process.exit();
} else if (command === "publish") {
  const { lines, flat } = await PublishCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "runs") {
  const { lines, flat } = RunsCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "caught") {
  const { lines, flat } = await CaughtCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "pushing") {
  const { lines, flat } = PushingCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "walk") {
  const { lines, flat } = await WalkCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "unplaced") {
  const { lines, flat } = await UnplacedRun.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "walkparity") {
  const { lines, flat } = await WalkParity.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "hosted") {
  const { lines, flat } = await HostedCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "dots") {
  const { lines, flat } = await DotReuse.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "located") {
  const { lines, flat } = await LocatedCheck.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "known") {
  const { lines, flat } = await KnownCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "addressed") {
  const { lines, flat } = await AddressCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "bound") {
  const { lines, flat } = await BoundCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "seats") {
  const { lines, flat } = SeatCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "sliced") {
  const { lines, flat } = await SliceCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "prepared") {
  const { lines, flat } = await PreparedCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "finds") {
  const { lines, flat } = await FindCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "collected") {
  const { lines, flat } = await CollectCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "backlog") {
  const { lines, flat } = await BacklogCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "written") {
  const { lines, flat } = await WrittenCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "split") {
  const { lines, flat } = await SplitCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "shells") {
  const { lines, flat } = await ShellCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "clones") {
  const { lines, flat } = await CloneCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "posts") {
  const { lines, flat } = await PostCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "authswitch") {
  const { lines, flat } = await AuthSwitchCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "failover") {
  const { lines, flat } = await FailoverCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "carry") {
  const { lines, flat } = await CarryCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  process.exit(flat ? 0 : 1);
} else if (command === "ingress") {
  const { lines, flat } = await IngressCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "sown") {
  const { lines, flat } = await SownCost.run(Number(rest[0] ?? 200));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "parts") {
  const { lines, held } = await SownParts.run(Number(rest[0] ?? 200));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!held) process.exitCode = 1;
} else if (command === "cuts") {
  const { lines, flat } = CutCost.lines(Number(rest[0] ?? 800));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "block" && rest[0] !== undefined) {
  BlockCases.write(rest[0]);
} else if (command === "frames") {
  for (const line of await frames()) process.stdout.write(`${line}\n`);
} else {
  process.stderr.write(
    "usage: walker scale | walker chunk … | walker fold replay <trace.json>... | walker frames\n",
  );
  process.exitCode = 1;
}
