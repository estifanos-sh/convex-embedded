/**
 * The TypeScript half of the walker's parity harness and its cost calibration, run on Node by
 * `tool bench --race merge` (`bench/walker.config.ts` bundles it):
 *
 * - `replay [--list] <trace.json>...` replays each editing trace from nothing and prints one JSON
 *   line per trace, as `crates/sequence/examples/parity.rs replay` does: every digest must match.
 *   `--list` replays it as a list whose items' values are the trace's characters;
 * - `cost <out.json>` measures the deployment's replay of one record against an older base, and
 *   writes the measurements and the worst-case cost function fitted to them;
 * - `order <first seed> <histories> [events] [max writers]` checks that every path a replica merges
 *   by gives one content, whatever order it learned the events in (`walker/order.ts`);
 * - `v2 <writers> <k> <trace.json>...` replays each trace through the v2 engine's text, as
 *   `crates/sequence/examples/parity.rs v2` does: writers typing records in turn, `k` in flight
 *   each (`walker/v2.ts`), one JSON line per trace whose digests must match; `v2 rich <writers> <k>
 *   <trace.json>...` replays them into a rich text, marking spans as it goes; `v2 reclaims <every>
 *   [rich] <writers> <k> <trace.json>...` reclaims the device about to type every `every`-th
 *   transaction first, as `parity.rs v2 reclaims` does;
 * - `v2 head <none|op|batch> <trace.json>...` times each patch of a sequential trace placed as a record at the head,
 *   as `crates/race` `V2` does (`walker/head.ts`);
 * - `v2 marks` counts the pages one rich text batch loads from a head reopened with every page
 *   unloaded, at 10³ to 10⁵ scalars and a mark every tenth (`walker/markcost.ts`);
 * - `v2 component <writers> <k> <patches|all> <trace.json>...` types each trace through the component's text path
 *   over an in-memory deployment that counts every transaction (`walker/component.ts`);
 * - `v2 lazyb <size> <edits> <sequential|random|multi|tombstones>...` reads a push's `B` over a text
 *   of each shape at `size` characters while `edits` versions land, and the `ids` rows each lookup
 *   reads (`walker/lazyb.ts`);
 * - `v2 richcost <marks> <size>...` places `marks` single-mark records on a rich text of each size
 *   and counts the pages each batch reads (G18 on the deployment, with `EMBEDDED_RICH=1`);
 * - `v2 select <size> <excluded>...` places one offline select-all delete over a text others
 *   typed `excluded` separate characters into meanwhile, and counts its batch (G8);
 * - `v2 reclaim <writers> <k> <patches|all> <every> <trace.json>...` is `v2 component` with the
 *   device of every `every`-th record taking a fresh writer under its root once it is placed (G2);
 * - `v2 drain <online> <records> <every> <call,...> <trace.json>...` types `online` records, then
 *   `records` offline pushed in calls of each size, every `every`-th written otherwise (G13, G5);
 * - `v2 chains` counts the nodes a read through a dropped chain and a `named` raise over it walk, at
 *   chains of 0 to 10⁴ runs, as `crates/sequence/examples/kinds` `chains` does (G9,
 *   `walker/chains.ts`);
 * - `kinds v2 <script.json>...` runs each kinds history with the v2 field held to the deployment
 *   record for record, as `crates/sequence/examples/kinds v2` does (`walker/fields.ts`), one line
 *   per placement, collection and expiry, then the gates' counts: every line must match;
 * - `frames` prints the wire fixtures, as `crates/sequence/examples/frames.rs` does;
 * - `wasi <parity.wasm> <argument>...` runs the Rust half built for `wasm32-wasip1`, so the walker
 *   compiled for a 32-bit WebAssembly target is held to the same digests as the native build.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { WASI } from "node:wasi";

import { Branch } from "../src/sequence/branch";
import { Log } from "../src/sequence/log";
import { type Out, Walker } from "../src/sequence/walker";
import { Cost } from "./walker/cost";
import { frames } from "./walker/frames";
import { cost as kindsCost, Kinds } from "./walker/kinds";
import { order } from "./walker/order";
import { Chains } from "./walker/chains";
import { MarkCost } from "./walker/markcost";
import { Simulation } from "./walker/component";
import { LazyB } from "./walker/lazyb";
import { Head } from "./walker/head";
import { Race } from "./walker/v2";

interface Txn {
  readonly parents?: readonly number[];
  /** Position, deleted count, inserted text, and (in a generated history) the deleted text. */
  readonly patches: readonly (readonly [number, number, string, unknown?])[];
}

/** FNV-1a over 32 bits, as the Rust half computes it. */
class Digest {
  #hash = 0x811c9dc5;

  bytes(bytes: Iterable<number>): void {
    for (const byte of bytes) this.#hash = Math.imul(this.#hash ^ byte, 0x01000193) >>> 0;
  }

  u32(value: number): void {
    this.bytes([value & 0xff, (value >>> 8) & 0xff, (value >>> 16) & 0xff, (value >>> 24) & 0xff]);
  }

  get value(): number {
    return this.#hash;
  }
}

const encoder = new TextEncoder();

/** What a replayed sequence holds: a text's characters, or a list's items. */
interface Element<C> {
  of(character: string): C;
  digest(element: C, digest: Digest): void;
}

const character: Element<string> = {
  of: (value) => value,
  digest: (element, digest) => digest.bytes(encoder.encode(element)),
};

/** A list item whose value is the trace's character, as the Rust half's `u32`. */
const item: Element<number> = {
  of: (value) => value.codePointAt(0) ?? 0,
  digest: (element, digest) => digest.u32(element),
};

function outsDigest<C>(outs: readonly Out<C>[], element: Element<C>): number {
  const digest = new Digest();
  for (const out of outs) {
    if (out.kind === "insert") {
      digest.bytes([1]);
      digest.u32(out.pos);
      for (const held of out.content) element.digest(held, digest);
      digest.bytes([0xff]);
    } else {
      digest.bytes([2]);
      digest.u32(out.pos);
      digest.u32(out.len);
    }
  }
  return digest.value;
}

function elementsDigest<C>(elements: readonly C[], element: Element<C>): number {
  const digest = new Digest();
  for (const held of elements) element.digest(held, digest);
  return digest.value;
}

/** A trace's log, each transaction standing on its parents' frontiers, and each one's frontier. */
function traceLog<C>(
  txns: readonly Txn[],
  element: Element<C>,
): { readonly log: Log<C>; readonly lasts: number[][] } {
  const log = new Log<C>();
  const lasts: number[][] = [];
  txns.forEach((txn, at) => {
    let parents: number[];
    if (txn.parents === undefined) parents = at === 0 ? [] : [...(lasts[at - 1] ?? [])];
    else {
      const union = txn.parents.flatMap((parent) => lasts[parent] ?? []);
      parents = txn.parents.length > 1 ? log.history.dominators(union) : union;
    }
    for (const [pos, remove, insert, removed] of txn.patches) {
      if (remove > 0) {
        const start = log.push(parents, {
          kind: "delete",
          pos,
          len: remove,
          forward: true,
          content:
            typeof removed === "string" ? Array.from(removed).map((held) => element.of(held)) : [],
        });
        parents = [start + remove - 1];
      }
      if (insert !== "") {
        const content = Array.from(insert).map((held) => element.of(held));
        const start = log.push(parents, { kind: "insert", pos, content });
        parents = [start + content.length - 1];
      }
    }
    lasts.push(parents);
  });
  return { log, lasts };
}

const same = <C>(a: readonly C[], b: readonly C[]): boolean =>
  a.length === b.length && a.every((held, at) => held === b[at]);

/**
 * Render the content at some transactions' frontiers from the head, and check each against a
 * replay to that frontier from nothing, as the Rust half does.
 */
function renders<C>(
  log: Log<C>,
  lasts: readonly number[][],
  head: readonly C[],
  element: Element<C>,
): { readonly count: number; readonly digest: number; readonly matches: boolean } {
  const step = Math.max(1, Math.floor(lasts.length / 40));
  const digest = new Digest();
  let count = 0;
  let matches = true;
  for (let at = 0; at < lasts.length; at += step) {
    const version = lasts[at] as number[];
    const rendered = Walker.render(log, log.graph.heads, head, { branch: head.length }, version);
    if (rendered === undefined) return { count: 0, digest: 0, matches: true };
    const fresh = new Branch<C>();
    fresh.merge(log, version);
    matches &&= same(rendered, fresh.content.toArray());
    for (const held of rendered) element.digest(held, digest);
    digest.bytes([0xff]);
    count++;
  }
  return { count, digest: digest.value, matches };
}

function replay<C>(path: string, element: Element<C>): Record<string, unknown> {
  const loaded = JSON.parse(readFileSync(path, "utf8")) as {
    readonly endContent: string;
    readonly txns: readonly Txn[];
  };
  const { log, lasts } = traceLog(loaded.txns, element);
  const started = performance.now();
  const outs: Out<C>[] = [];
  const branch = Branch.checkout(log, outs);
  const ms = performance.now() - started;
  const head = branch.content.toArray();
  const rendered = renders(log, lasts, head, element);
  const end = Array.from(loaded.endContent).map((held) => element.of(held));
  return {
    renders: rendered.count,
    renderDigest: rendered.digest,
    renderMatches: rendered.matches,
    trace: path,
    events: log.graph.next,
    outputs: outs.length,
    digest: outsDigest(outs, element),
    text: elementsDigest(head, element),
    end: same(head, end),
    ms,
  };
}

const [command, ...rest] = process.argv.slice(2);
if (command === "replay") {
  const list = rest[0] === "--list";
  for (const path of list ? rest.slice(1) : rest) {
    const row = list ? replay(path, item) : replay(path, character);
    process.stdout.write(`${JSON.stringify(row)}\n`);
  }
} else if (command === "v2" && rest[0] === "head" && rest[1] !== undefined) {
  const roots = rest[1] === "op" || rest[1] === "batch" ? rest[1] : "none";
  for (const path of rest.slice(2))
    process.stdout.write(`${JSON.stringify(Head.replay(path, roots))}\n`);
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
} else if (command === "kinds" && rest[0] === "v2") {
  if (!Kinds.v2(rest.slice(1))) process.exitCode = 1;
} else if (command === "kinds" && rest[0] === "run") {
  if (!Kinds.run(rest.slice(1))) process.exitCode = 1;
} else if (command === "kinds" && rest[0] === "cost") {
  const [kind = "text", size = "1000", edits = "40", seed = "7"] = rest.slice(1);
  for (const row of kindsCost(kind, Number(size), Number(edits), Number(seed)))
    process.stdout.write(`${JSON.stringify(row)}\n`);
} else if (command === "frames") {
  for (const line of await frames()) process.stdout.write(`${line}\n`);
} else if (command === "order") {
  const [first = "1", count = "1000", events = "120", most = "8"] = rest;
  if (!order(Number(first), Number(count), Number(events), Number(most))) process.exitCode = 1;
} else if (command === "cost" && rest[0] !== undefined) {
  writeFileSync(rest[0], JSON.stringify(Cost.calibrate(), null, 2));
} else if (command === "wasi" && rest[0] !== undefined) {
  const [module, ...args] = rest;
  // Each trace's directory is preopened under its own path, so the module opens the paths it is
  // handed as the native build does.
  const preopens = Object.fromEntries(
    args.filter((arg) => arg.startsWith("/")).map((arg) => [dirname(arg), dirname(arg)]),
  );
  const wasi = new WASI({ version: "preview1", args: ["parity", ...args], preopens });
  const compiled = await WebAssembly.compile(readFileSync(module));
  const instance = await WebAssembly.instantiate(compiled, {
    wasi_snapshot_preview1: wasi.wasiImport,
  });
  process.exitCode = wasi.start(instance);
} else {
  process.stderr.write(
    "usage: walker replay [--list] <trace.json>... | walker kinds run|v2 <script.json>... | walker cost <out.json> | walker wasi <parity.wasm> <argument>...\n",
  );
  process.exitCode = 1;
}
