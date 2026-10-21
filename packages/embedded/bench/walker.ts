/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race merge`
 * (`bench/walker.config.ts` bundles it):
 *
 * - `v2 <writers> <k> <trace.json>...` replays each trace through the v2 engine's text, as
 *   `crates/bench/src/merge/parity.rs v2` does: writers typing records in turn, `k` in flight
 *   each (`walker/v2.ts`), one JSON line per trace whose digests must match; `v2 rich <writers> <k>
 *   <trace.json>...` replays them into a rich text, marking spans as it goes; `v2 reclaims <every>
 *   [rich] <writers> <k> <trace.json>...` reclaims the device about to type every `every`-th
 *   transaction first, as `parity.rs v2 reclaims` does;
 * - `v2 head <none|op|batch> <trace.json>...` times each patch of a sequential trace placed as a record at the head,
 *   as `crates/bench` `V2` does (`walker/head.ts`);
 * - `v2 marks` counts the pages one rich text batch loads from a head reopened with every page
 *   unloaded, at 10³ to 10⁵ scalars and a mark every tenth (`walker/markcost.ts`);
 * - `v2 component <writers> <k> <patches|all> <trace.json>...` types each trace through the
 *   component's text path over an in-memory deployment that counts every transaction
 *   (`walker/component.ts`); with `EMBEDDED_NAMED_AUDIT=1` every batch is followed by an audit of
 *   the `tracks` rows, each dropped run's purge question answered from every writer's rows, from
 *   the rows of writers not loaded and from the order, which must never part (`audited`); it and
 *   the modes below built on it refuse a concurrent trace, whose transactions no device types;
 * - `v2 lazyb <size> <edits> <sequential|random|multi|tombstones>...` reads a push's `B` over a text
 *   of each shape at `size` characters while `edits` versions land, and the `ids` rows each lookup
 *   reads (`walker/lazyb.ts`);
 * - `v2 richcost <marks> <size>...` places `marks` single-mark records on a rich text of each size
 *   and counts the pages each batch reads (G18 on the deployment, with `EMBEDDED_RICH=1`);
 * - `v2 tracks <standing>...` counts one batch of a record placed beside `standing` writers'
 *   standing marks, which must cost the same at every count;
 * - `v2 select <size> <excluded>...` places one offline select-all delete over a text others
 *   typed `excluded` separate characters into meanwhile, and counts its batch (G8);
 * - `v2 reclaim <writers> <k> <patches|all> <every> <trace.json>...` is `v2 component` with the
 *   device of every `every`-th record taking a fresh writer under its root once it is placed (G2);
 * - `v2 drain <online> <records> <every> <call,...> <trace.json>...` types `online` records, then
 *   `records` offline pushed in calls of each size, every `every`-th written otherwise (G13, G5);
 * - `v2 scale <dir>` runs the quadratics audit's gates, each at `n` and `10n`, over the traces
 *   `crates/bench/src/merge/parity.rs scale <dir>` wrote (`walker/scale.ts`);
 * - `v2 transitive` pushes a record whose `B` folds one standing on a floor below its own base,
 *   after that one resolved, and answers whether it merged (docs/laws/retention.md, pins);
 * - `v2 replace <records> <call> <trace.json>...` replaces a writer's fold cursor mid-drain and
 *   answers what the replacement wrote and the pages retained before and after collection;
 * - `v2 refold` pushes a record whose `since` names records of its writer placed at or below its
 *   base, one of them a run the head has since dropped and purged, and answers whether it merged;
 * - `v2 below <records> <call> <trace.json>...` has a device push records that stood below the
 *   floor, a call at a time, after the text they read was rewritten, dropped and purged
 *   (docs/laws/retention.md);
 * - `v2 kindcost <list|tree|doc> <size>...` seeds a field of each size and counts what one write of
 *   each shape spends reading its `B`, compiling, placing and collecting (`walker/kindcost.ts`);
 * - `v2 kinds3 <kind> <writers> <steps> <every> <seed>...` types a field of another kind through the
 *   component's path (`Base`, `Compile`, `Composite`) over an in-memory deployment, devices on the
 *   v2 `Field`; every device must end on the head (`walker/composite.ts`); with `EMBEDDED_RECLAIM=n`
 *   a device takes a fresh writer under its root after every `n`-th of its pushes;
 * - `v2 composites <size>...` seeds a list of each size, appended and typed at scattered places,
 *   and counts what one write of an item spends placing, reading its `B` and compiling
 *   (`walker/composites.ts`);
 * - `v2 chains` counts the nodes a read through a dropped chain and a `named` raise over it walk, at
 *   chains of 0 to 10⁴ runs, as `crates/bench/src/scale/chains.rs` does (G9,
 *   `walker/chains.ts`);
 * - `kinds run <script.json>...` runs each kinds history through model A on the v2 field, as
 *   `crates/bench/src/merge/kinds.rs run` does (`walker/kinds.ts`): every line must match;
 * - `publish` counts what republishing a watched answer of `n` and `10n` rows spends, as
 *   `walker/publish.ts` does (H1, H7, H8);
 * - `shells` counts the results an answer reads under one optimistic update over `n` and `10n`
 *   watched queries, as `walker/shells.ts` does;
 * - `failover` counts what a leader change with `n` and `10n` followers and `k` mutations in flight
 *   spends, as `walker/failover.ts` does;
 * - `ingress` counts the input buffers and text moves `n` and `10n` turns of one frame each
 *   spend, as `walker/ingress.ts` does (H3, H10);
 * - `frames` prints the wire fixtures, as `crates/bench/src/derive/frames.rs` does;
 * - `wasi <bench.wasm> <argument>...` runs the Rust half (`bench merge parity <argument>...`) built
 *   for `wasm32-wasip1`, so the walker compiled for a 32-bit WebAssembly target is held to the same
 *   digests as the native build.
 */
import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { WASI } from "node:wasi";

import { frames } from "./walker/frames";
import { Kinds } from "./walker/kinds";
import { Chains } from "./walker/chains";
import { CompositeCost } from "./walker/composites";
import { KindCost } from "./walker/kindcost";
import { MarkCost } from "./walker/markcost";
import { Simulation } from "./walker/component";
import { Kinds3 } from "./walker/composite";
import { LazyB } from "./walker/lazyb";
import { Head } from "./walker/head";
import { Race } from "./walker/v2";
import { PublishCost } from "./walker/publish";
import { ShellCost } from "./walker/shells";
import { CloneCost } from "./walker/clones";
import { AuthSwitchCost } from "./walker/authswitch";
import { FailoverCost } from "./walker/failover";
import { IngressCost } from "./walker/ingress";
import { Scale } from "./walker/scale";

const [command, ...rest] = process.argv.slice(2);
if (command === "v2" && rest[0] === "head" && rest[1] !== undefined) {
  const roots = rest[1] === "op" || rest[1] === "batch" ? rest[1] : "none";
  for (const path of rest.slice(2))
    process.stdout.write(
      `${JSON.stringify(Head.replay(path, readFileSync(path, "utf8"), roots))}\n`,
    );
} else if (command === "v2" && rest[0] === "component" && rest.length > 4) {
  const [, writers, k, limit, ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(await Simulation.replay(path, Number(writers), Number(k), limit === "all" ? Number.POSITIVE_INFINITY : Number(limit)))}\n`,
    );
} else if (command === "v2" && rest[0] === "lazyb" && rest.length > 3) {
  const [, size, edits, ...kinds] = rest;
  for (const kind of kinds)
    process.stdout.write(`${JSON.stringify(await LazyB.run(kind, Number(size), Number(edits)))}\n`);
} else if (command === "v2" && rest[0] === "richcost" && rest.length > 2) {
  const [, marks, ...sizes] = rest;
  for (const size of sizes)
    process.stdout.write(
      `${JSON.stringify(await Simulation.richcost(Number(size), Number(marks)))}\n`,
    );
} else if (command === "v2" && rest[0] === "tracks" && rest.length > 1) {
  for (const standing of rest.slice(1))
    process.stdout.write(`${JSON.stringify(await Simulation.tracks(Number(standing)))}\n`);
} else if (command === "v2" && rest[0] === "select" && rest.length > 2) {
  const [, size, ...counts] = rest;
  for (const excluded of counts)
    process.stdout.write(
      `${JSON.stringify(await Simulation.select(Number(size), Number(excluded)))}\n`,
    );
} else if (command === "v2" && rest[0] === "reclaim" && rest.length > 5) {
  const [, writers, k, limit, every, ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(await Simulation.replay(path, Number(writers), Number(k), limit === "all" ? Number.POSITIVE_INFINITY : Number(limit), Number(every)))}\n`,
    );
} else if (command === "v2" && rest[0] === "drain" && rest.length > 5) {
  const [, online, records, every, calls, ...paths] = rest;
  for (const path of paths)
    for (const row of await Simulation.drain(
      path,
      Number(online),
      Number(records),
      Number(every),
      (calls ?? "").split(",").map(Number),
    ))
      process.stdout.write(`${JSON.stringify(row)}\n`);
} else if (command === "v2" && rest[0] === "scale" && rest[1] !== undefined) {
  const { lines, flat } = await Scale.run(rest[1]);
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "v2" && rest[0] === "transitive") {
  process.stdout.write(`${JSON.stringify(await Simulation.transitive())}\n`);
} else if (command === "v2" && rest[0] === "replace" && rest.length > 3) {
  const [, records, call, ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(await Simulation.replace(path, Number(records), Number(call)))}\n`,
    );
} else if (command === "v2" && rest[0] === "refold") {
  process.stdout.write(`${JSON.stringify(await Simulation.refold())}\n`);
} else if (command === "v2" && rest[0] === "below" && rest.length > 3) {
  const [, records, call, ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(await Simulation.below(path, Number(records), Number(call)))}\n`,
    );
} else if (command === "v2" && rest[0] === "kinds3" && rest.length > 5) {
  const [, kind, writers, steps, every, ...seeds] = rest;
  for (const seed of seeds)
    process.stdout.write(
      `${JSON.stringify(await Kinds3.run(kind ?? "", Number(writers), Number(steps), Number(every), Number(seed), Number(process.env.EMBEDDED_DIVERGE ?? 0), Number(process.env.EMBEDDED_RECLAIM ?? 0)))}\n`,
    );
} else if (command === "v2" && rest[0] === "kindcost" && rest.length > 2) {
  const [, kind, ...sizes] = rest;
  for (const size of sizes)
    for (const row of await KindCost.run(kind ?? "", Number(size)))
      process.stdout.write(`${JSON.stringify(row)}\n`);
} else if (command === "v2" && rest[0] === "composites" && rest.length > 1) {
  for (const size of rest.slice(1))
    for (const scattered of [false, true])
      process.stdout.write(
        `${JSON.stringify({ size: Number(size), scattered, ...(await CompositeCost.run(Number(size), scattered)) })}\n`,
      );
} else if (command === "v2" && rest[0] === "chains") {
  for (const line of Chains.lines()) process.stdout.write(`${line}\n`);
} else if (command === "v2" && rest[0] === "marks") {
  for (const line of MarkCost.lines()) process.stdout.write(`${line}\n`);
} else if (command === "v2" && rest[0] === "reclaims" && rest.length > 4) {
  const [, every = "7", ...others] = rest;
  const rich = others[0] === "rich";
  const [writers = "10", k = "8", ...paths] = rich ? others.slice(1) : others;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(Race.replay(path, Number(writers), Number(k), rich, Number(every)))}
`,
    );
} else if (command === "v2" && rest[0] === "rich" && rest.length > 3) {
  const [, writers = "10", k = "8", ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(Race.replay(path, Number(writers), Number(k), true))}\n`,
    );
} else if (command === "v2" && rest.length > 2) {
  const [writers = "10", k = "8", ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(Race.replay(path, Number(writers), Number(k), false))}\n`,
    );
} else if (command === "kinds" && rest[0] === "run") {
  if (!Kinds.run(rest.slice(1))) process.exitCode = 1;
} else if (command === "publish") {
  const { lines, flat } = await PublishCost.lines();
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
} else if (command === "authswitch") {
  const { lines, flat } = await AuthSwitchCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "failover") {
  const { lines, flat } = await FailoverCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "ingress") {
  const { lines, flat } = await IngressCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "frames") {
  for (const line of await frames()) process.stdout.write(`${line}\n`);
} else if (command === "wasi" && rest[0] !== undefined) {
  const [module, ...args] = rest;
  // Each trace's directory is preopened under its own path, so the module opens the paths it is
  // handed as the native build does.
  const preopens = Object.fromEntries(
    args.filter((arg) => arg.startsWith("/")).map((arg) => [dirname(arg), dirname(arg)]),
  );
  const wasi = new WASI({
    version: "preview1",
    args: ["bench", "merge", "parity", ...args],
    preopens,
  });
  const compiled = await WebAssembly.compile(readFileSync(module));
  const instance = await WebAssembly.instantiate(compiled, {
    wasi_snapshot_preview1: wasi.wasiImport,
  });
  process.exitCode = wasi.start(instance);
} else {
  process.stderr.write(
    "usage: walker v2 … | walker kinds run <script.json>... | walker frames | walker wasi <bench.wasm> <argument>...\n",
  );
  process.exitCode = 1;
}
