/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race merge`
 * (`bench/walker.config.ts` bundles it):
 *
 * - `scale` runs the quadratics audit's TypeScript gates, each at `n` and `10n`
 *   (`walker/scale.ts`);
 * - `chunk search <seeds>`, `chunk marks <seeds>`,
 *   `chunk hostile`, `chunk codec` and `chunk lists <seeds>` run the chunk core's
 *   adversarial search, with and without marks, its hostile span, its codec fixtures and the
 *   lists search, as `bench/merge/src/merge/chunk.rs` does (`walker/chunk.ts`,
 *   `walker/chunklists.ts`): every line must match;
 * - `fold replay <trace.json>...` runs each trace through the order-independent fold, as
 *   `bench/merge/src/merge/fold.rs replay` does (`walker/fold.ts`): every line must match;
 * - `fence` holds `Marks.fence` to its log's events over a stand-in for `convex logs`: many fences
 *   in one checker, and one the stand-in is killed in (`walker/fence.ts`);
 * - `publish` counts what republishing a watched answer of `n` and `10n` rows spends, as
 *   `walker/publish.ts` does (H1, H7, H8);
 * - `runs` counts the runs one push's placing holds and its pages store at `n` and `10n` typed or
 *   wholly replaced records, as `walker/runs.ts` does;
 * - `walk [arm]` and `walkparity [arm]`: a run's cost a record at `n` and `10n`, and its two
 *   paths' parity, every arm or the one named;
 * - `unplaced`: the records a push runs alone when its run holds one unplaced record;
 * - `hosted` counts the runs, writers and bytes a text's pages hold after `n` and `10n` hosted
 *   single-character writes, as `walker/hosted.ts` does;
 * - `dots` counts the deployment dots and ids minted twice over a stale tail and a field written
 *   twice in one hosted call, and an adoption's reads, as `walker/dots.ts` does;
 * - `located` holds the compile's positions to the whole-text compile over drawn histories and
 *   counts what one write's compile spends on chains, marks and a heading, as
 *   `walker/located.ts` does;
 * - `shells` counts the results an answer reads under one optimistic update over `n` and `10n`
 *   watched queries, and the calls a device runs whose optimistic update a listener missed or
 *   kept past the run's answer, as `walker/shells.ts` does;
 * - `known` counts the fingerprint bytes a re-run's pieces take and the rows its answer carries
 *   over a held page of `n` and `10n` rows, as `walker/known.ts` does;
 * - `joins` counts a join's one-row change bytes, its open against its result, and answers a
 *   join of about 10 MiB, as `walker/joins.ts` does;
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
 * - `lensed` counts the fold work one hosted list write spends at a frontier excluding `b` and
 *   `10b` rows, as `walker/lensed.ts` does;
 * - `written` counts what a shared run of `r` and `10r` records patching one row touches a
 *   record, as `walker/written.ts` does (S3);
 * - `attached` runs `r` and `10r` records naming a hosted `_storage` id in one shared run, each
 *   applying, and counts the system `normalizeId` calls a record, as `walker/attached.ts` does (F1);
 * - `lifted` runs a record over a held head its row does not hold, whose handler reads each of
 *   `n` and `10n` rows around a nested call reading or writing it, as `walker/lifted.ts` does (S14);
 * - `large` counts the bytes a record reading ten held texts of `EMBEDDED_LARGE_TEXT` characters,
 *   writing six and then calling a nested mutation reads beside plain Convex's reads of the same
 *   handler, as `walker/large.ts` does;
 * - `unheld` counts the rows a record naming no field keeps its run's held write of, `n` and
 *   `10n` rows, as `walker/unheld.ts` does (S13);
 * - `born` counts the rows a call inserted that keep a later record's held write, `n` and `10n`
 *   rows, as `walker/born.ts` does (S16);
 * - `unminted` counts the records adding list items, a rewrite of 1 and 12 items and an append
 *   after it, whose replayed write applies as authored, and their log row's bytes, as
 *   `walker/unminted.ts` does;
 * - `inserted` counts and times what a record's replay spends an insert past the plain handler's,
 *   `n` and `10n` inserts, as `walker/inserted.ts` does;
 * - `presence` removes, empties and writes again a held text and a held map in hosted runs,
 *   unstarted and started, and checks the stored row's key at each step against Removed
 *   (`walker/presence.ts`);
 * - `split` opens a page whose rows exceed one transaction's reads or one return and reads its
 *   pending pieces, counting each run's and read's return, as `walker/split.ts` does;
 * - `posts` counts the messages one mutation crosses between a page and its worker with `n` and
 *   `10n` watches open, as `walker/posts.ts` does (B7);
 * - `ingress` counts the input buffers and text moves `n` and `10n` turns of one frame each
 *   spend, as `walker/ingress.ts` does (H3, H10);
 * - `cuts [n]` counts what a list's cut allocates, removes and places between two renderings of
 *   `n` and `10n` items, as `walker/cuts.ts` does;
 * - `outcome <trace> [plain]` replays an outcome trace through the deployment's step, the
 *   outcome domain's TypeScript port (`walker/outcome.ts`).
 * - `pages <trace> [plain]` replays a pages trace through the deployment's step, the pages
 *   domain's TypeScript port (`walker/pages.ts`).
 * - `keyrings [members]` runs the keyrings check's forged and honest appends, and a `Reset`'s
 *   call, over the component's `append` (`walker/keyrings.ts`); `keyrings rooms` its invite
 *   seeds alone; `keyrings paged [sizes]` counts
 *   the index ranges each call of a paged audience spends at 1,000 and 10,000 members.
 * - `layouts <path>` reads the frozen sealed vectors `bench-core scale layouts <path>` wrote
 *   through the TypeScript port of their layout, each as the Rust port read it
 *   (`walker/layouts.ts`).
 */
import { FenceGate } from "./walker/fence";
import { FoldReplay } from "./walker/fold";
import { ChunkParity } from "./walker/chunk";
import { PublishCost } from "./walker/publish";
import { ShellCost } from "./walker/shells";
import { RunsCost } from "./walker/runs";
import { CaughtCost } from "./walker/caught";
import { PushingCost } from "./walker/pushes";
import { BoundCost } from "./walker/bound";
import { SeatCost } from "./walker/seats";
import { SliceCost } from "./walker/sliced";
import { PreparedCost } from "./walker/prepared";
import { FindCost } from "./walker/finds";
import { CollectCost } from "./walker/collected";
import { BacklogCost } from "./walker/backlog";
import { LensCost } from "./walker/lensed";
import { WrittenCost } from "./walker/written";
import { AttachedCost } from "./walker/attached";
import { UnheldCheck } from "./walker/unheld";
import { BornCheck } from "./walker/born";
import { UnmintedCheck } from "./walker/unminted";
import { InsertCost } from "./walker/inserted";
import { LiftedCheck } from "./walker/lifted";
import { StoodCost } from "./walker/stood";
import { LargeCost } from "./walker/large";
import { PresenceCheck } from "./walker/presence";
import { WalkCost } from "./walker/walkcost";
import { WalkParity } from "./walker/walkparity";
import { HostedCost } from "./walker/hosted";
import { DotReuse } from "./walker/dots";
import { LocatedCheck } from "./walker/located";
import { CloneCost } from "./walker/clones";
import { PostCost } from "./walker/posts";
import { CarryCost } from "./walker/carry";
import { IngressCost } from "./walker/ingress";
import { CutCost } from "./walker/cuts";
import { SownParts } from "./walker/parts";
import { SownCost } from "./walker/sown";
import { Retained } from "./walker/retained";
import { KnownCost } from "./walker/known";
import { JoinCost } from "./walker/joins";
import { SplitCost } from "./walker/split";
import { AddressCost } from "./walker/addressed";
import { Scale } from "./walker/scale";
import { UnplacedRun } from "./walker/unplaced";
import { NamedSpell } from "./walker/named";
import { OutcomeTrace } from "./walker/outcome";
import { PagesTrace } from "./walker/pages";
import { KeyringAppends } from "./walker/keyrings";
import { Layouts } from "./walker/layouts";

const [command, ...rest] = process.argv.slice(2);
if (command === "scale") {
  const { lines, flat } = await Scale.run();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "outcome" && rest[0] !== undefined) {
  OutcomeTrace.run(rest[0], rest[1] === "plain");
} else if (command === "pages" && rest[0] !== undefined) {
  PagesTrace.run(rest[0], rest[1] === "plain");
} else if (command === "keyrings" && rest[0] === "rooms") {
  if (!(await KeyringAppends.rooms())) process.exitCode = 1;
} else if (command === "keyrings" && rest[0] === "paged") {
  const sizes = rest.slice(1).map(Number);
  if (!(await KeyringAppends.paged(sizes.length === 0 ? [1_000, 10_000] : sizes)))
    process.exitCode = 1;
} else if (command === "keyrings") {
  if (!(await KeyringAppends.run(rest[0] === undefined ? undefined : Number(rest[0]))))
    process.exitCode = 1;
} else if (command === "chunk") {
  if (!ChunkParity.run(rest)) process.exitCode = 1;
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
  const { lines, flat } = await WalkCost.lines(rest[0]);
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "unplaced") {
  const { lines, flat } = await UnplacedRun.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "walkparity") {
  const { lines, flat } = await WalkParity.lines(rest[0]);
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
} else if (command === "joins") {
  const { lines, flat } = await JoinCost.lines();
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
} else if (command === "lensed") {
  const { lines, flat } = LensCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "written") {
  const { lines, flat } = await WrittenCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "attached") {
  const { lines, flat } = await AttachedCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "presence") {
  if (!(await PresenceCheck.run())) process.exitCode = 1;
} else if (command === "lifted") {
  const { lines, flat } = await LiftedCheck.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "stood") {
  const { lines, flat } = await StoodCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "large") {
  const { lines, flat } = await LargeCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "unheld") {
  const { lines, flat } = await UnheldCheck.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "unminted") {
  const { lines, flat } = await UnmintedCheck.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "born") {
  const { lines, flat } = await BornCheck.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "inserted") {
  const { lines, flat } = await InsertCost.lines();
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
} else if (command === "retained") {
  const { lines, held } = await Retained.run(rest.length === 0 ? [100, 1_000] : rest.map(Number));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!held) process.exitCode = 1;
} else if (command === "parts") {
  const { lines, held } = await SownParts.run(Number(rest[0] ?? 200));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!held) process.exitCode = 1;
} else if (command === "layouts") {
  if (!new Layouts(rest[0] ?? "").check()) process.exitCode = 1;
} else if (command === "cuts") {
  const { lines, flat } = CutCost.lines(Number(rest[0] ?? 800));
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else {
  process.stderr.write(
    "usage: walker scale | walker chunk … | walker fold replay <trace.json>...\n",
  );
  process.exitCode = 1;
}
