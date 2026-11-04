/**
 * The TypeScript half of the engines' parity harness, run on Node by `run.ts --race merge`
 * (`bench/walker.config.ts` bundles it):
 *
 * - `v2 <writers> <k> <trace.json>...` replays each trace through the v2 engine's text, as
 *   `crates/bench/src/merge/parity.rs v2` does: writers typing records in turn, `k` in flight
 *   each (`walker/v2.ts`), one JSON line per trace whose digests must match; `v2 rich <writers> <k>
 *   <trace.json>...` replays them into a rich text, marking spans as it goes; `v2 void <limit>
 *   <writers> <k> <trace.json>...` voids a record whose placement exceeds `limit` fragments;
 * - `v2 origin <append|own|mixed> <k,...>` runs the same-origin generator at each `k` (spike S2);
 * - `v2 scale <dir>` runs the quadratics audit's gates, each at `n` and `10n`, over the traces
 *   `crates/bench/src/merge/parity.rs scale <dir>` wrote (`walker/scale.ts`);
 * - `v2 kinds3 <kind> <writers> <steps> <every> <seed>...` types a field of another kind through the
 *   component's path (`Base`, `Compile`, `Composite`) over an in-memory deployment, devices on the
 *   v2 `Field`; every device must end on the head (`walker/composite.ts`); with `EMBEDDED_RECLAIM=n`
 *   a device takes a fresh writer under its root after every `n`-th of its pushes;
 * - `v2 paged <kind> <writers> <steps> <every> <seed>...` types as `kinds3` does, every field the
 *   component opens in part paired with the same version opened whole and every call made on both,
 *   which must answer alike (`walker/paged.ts`); `EMBEDDED_RECLAIM` and `EMBEDDED_DIVERGE` as there;
 * - `v2 own <kind> <rounds>` holds a writer's own runs to the floor once it stops writing a list
 *   another writes on (`walker/own.ts`);
 * - `v2 chains` counts the nodes a read through a dropped chain and a `named` raise over it walk, at
 *   chains of 0 to 10⁴ runs, as `crates/bench/src/scale/chains.rs` does (G9,
 *   `walker/chains.ts`);
 * - `kinds run <script.json>...` runs each kinds history through model A on the v2 field, as
 *   `crates/bench/src/merge/kinds.rs run` does (`walker/kinds.ts`): every line must match;
 * - `fold replay <trace.json>...` runs each trace through the order-independent fold, as
 *   `crates/bench/src/merge/fold.rs replay` does (`walker/fold.ts`): every line must match;
 * - `publish` counts what republishing a watched answer of `n` and `10n` rows spends, as
 *   `walker/publish.ts` does (H1, H7, H8);
 * - `shells` counts the results an answer reads under one optimistic update over `n` and `10n`
 *   watched queries, as `walker/shells.ts` does;
 * - `failover` counts what a leader change with `n` and `10n` followers and `k` mutations in flight
 *   spends, as `walker/failover.ts` does;
 * - `ingress` counts the input buffers and text moves `n` and `10n` turns of one frame each
 *   spend, as `walker/ingress.ts` does (H3, H10);
 * - `opens` counts what opening a snapshot of a list of `n` and `10n` items spends, as
 *   `walker/opens.ts` does (C10);
 * - `renders` counts the index ranges a hosted read's render of `n` and `10n` rows reads a row, and
 *   the documents a 64-row page's rerun over them reads, as `walker/renders.ts` does (R1, R2);
 * - `block <dir>` writes the inputs `Block.encode` packs, which `crates/bench/src/scale/block.rs`
 *   unpacks as a device does (`walker/block.ts`);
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
import { FoldReplay } from "./walker/fold";
import { Chains } from "./walker/chains";
import { Simulation } from "./walker/component";
import { HeadCost } from "./walker/heads";
import { Kinds3 } from "./walker/composite";
import { Race } from "./walker/v2";
import { PublishCost } from "./walker/publish";
import { ShellCost } from "./walker/shells";
import { CloneCost } from "./walker/clones";
import { AuthSwitchCost } from "./walker/authswitch";
import { CarryCost } from "./walker/carry";
import { FailoverCost } from "./walker/failover";
import { IngressCost } from "./walker/ingress";
import { OpenCost } from "./walker/opens";
import { RenderCost } from "./walker/renders";
import { BlockCases } from "./walker/block";
import { Scale } from "./walker/scale";
import { PagedParity } from "./walker/paged";
import { OwnExpiry } from "./walker/own";
import { StaleWriter } from "./walker/stale";

const [command, ...rest] = process.argv.slice(2);
if (command === "v2" && rest[0] === "scale" && rest[1] !== undefined) {
  const { lines, flat } = await Scale.run(rest[1]);
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "v2" && rest[0] === "kinds3" && rest.length > 5) {
  const [, kind, writers, steps, every, ...seeds] = rest;
  for (const seed of seeds)
    process.stdout.write(
      `${JSON.stringify(await Kinds3.run(kind ?? "", Number(writers), Number(steps), Number(every), Number(seed), Number(process.env.EMBEDDED_DIVERGE ?? 0), Number(process.env.EMBEDDED_RECLAIM ?? 0)))}\n`,
    );
} else if (command === "v2" && rest[0] === "paged" && rest.length > 5) {
  const [, kind, writers, steps, every, ...seeds] = rest;
  for (const seed of seeds) {
    const run = await PagedParity.run(
      kind ?? "",
      Number(writers),
      Number(steps),
      Number(every),
      Number(seed),
      Number(process.env.EMBEDDED_DIVERGE ?? 0),
      Number(process.env.EMBEDDED_RECLAIM ?? 0),
    );
    process.stdout.write(`${JSON.stringify(run)}\n`);
    if (
      run.thrown !== null ||
      run.agreed !== true ||
      !Array.isArray(run.mismatches) ||
      run.mismatches.length > 0
    )
      process.exitCode = 1;
  }
} else if (command === "v2" && rest[0] === "own" && rest.length > 2) {
  const [, kind = "list", rounds = "4"] = rest;
  process.stdout.write(`${JSON.stringify(await OwnExpiry.run(kind, Number(rounds)))}\n`);
} else if (command === "v2" && rest[0] === "standing") {
  for (const records of [200, 2_000])
    process.stdout.write(
      `${JSON.stringify({ records, tracks: await HeadCost.tracks(records) })}\n`,
    );
  for (const tombstones of [300, 3_000])
    process.stdout.write(
      `${JSON.stringify({ tombstones, standing: await HeadCost.standing(tombstones), drain: await HeadCost.drain(tombstones) })}\n`,
    );
} else if (command === "v2" && rest[0] === "stale" && rest.length > 3) {
  const [, devices = "4", steps = "60", ...seeds] = rest;
  for (const seed of seeds) {
    const run = await StaleWriter.run(Number(seed), Number(devices), Number(steps));
    process.stdout.write(`${JSON.stringify(run)}\n`);
    if (
      run.violation !== undefined ||
      run.thrown !== undefined ||
      run.diverged > 0 ||
      run.unforced > 0 ||
      (run.held === 0 && run.audited.due + run.audited.unreleased > 0)
    )
      process.exitCode = 1;
  }
} else if (command === "v2" && rest[0] === "handed") {
  process.stdout.write(`${JSON.stringify(await Simulation.handed())}\n`);
} else if (command === "v2" && rest[0] === "chains") {
  for (const line of Chains.lines()) process.stdout.write(`${line}\n`);
} else if (command === "v2" && rest[0] === "origin" && rest.length > 2) {
  const [, kind = "append", ks = "1"] = rest;
  for (const line of Race.origin(ks.split(",").map(Number), kind))
    process.stdout.write(`${JSON.stringify(line)}\n`);
} else if (command === "v2" && rest[0] === "void" && rest.length > 4) {
  const [, limit = "0", writers = "10", k = "8", ...paths] = rest;
  for (const path of paths)
    process.stdout.write(
      `${JSON.stringify(Race.replay(path, Number(writers), Number(k), false, 0, Number(limit)))}\n`,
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
} else if (command === "fold" && rest[0] === "replay") {
  FoldReplay.run(rest.slice(1));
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
} else if (command === "carry") {
  const { lines, flat } = await CarryCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  process.exit(flat ? 0 : 1);
} else if (command === "ingress") {
  const { lines, flat } = await IngressCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "opens") {
  const { lines, flat } = await OpenCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "renders") {
  const { lines, flat } = await RenderCost.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  if (!flat) process.exitCode = 1;
} else if (command === "block" && rest[0] !== undefined) {
  BlockCases.write(rest[0]);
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
