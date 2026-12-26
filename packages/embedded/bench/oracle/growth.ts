/**
 * `sweep [kind] [axis]` (`sweep.ts`): the growth sweep, the quadratic gate (AGENTS.md, Principle 7).
 * Each size axis grows from an `s` of at least 100 to `10s` alone, the others held at their base,
 * over the same seeded history built by {@link Growth.history}: the items of the field, the
 * operations already applied (history), the records a device holds
 * unsent (queued), and the writers the field's dictionary names; and through {@link Carry}, the rows and the fields
 * of a row one record names. Every probed operation's counted work is attributed to its kind
 * (`Versions.metered`: index ranges, point reads, documents read and written, bytes written,
 * component calls and the bytes crossing them) and judged against each input it carries, apart:
 * the records of a push or a settle, and the row value's bytes for a counter an operation spends
 * on the row's value whole ({@link WHOLE}). A kind whose median count per unit of each input grows
 * more than twofold for a tenfold axis, and by at least {@link SLACK} counts, is red: it names the kind,
 * the axis, the counter, both values and the seed. The device side is the twin's
 * (`bench/store/src/twin/growth.rs`), over the same histories. JavaScript allocations are not
 * counted here; the device side counts the Rust allocator's.
 */
import type { ObjectFieldType, ValidatorJSON, Value } from "convex/values";
import { Seal } from "../../src/lib/seal";
import { equalValues, valueField, valueObject } from "../../src/sequence/values";

import { DocumentSize } from "../../src/lib/size";
import { LIMITS } from "../../src/lib/limits";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { validateJson } from "../../src/client/validate";
import { Applies } from "./applies";
import { Bundled } from "./bundled";
import { Carry, type Stand } from "./carry";
import { type Jotted, Replay, type Trailed } from "./replay";
import { MASK } from "./app";
import { Transport } from "../../src/server/transport";
import { FIELDED } from "./fielded";
import { type History, Random, type Step } from "./history";
import type { Kind } from "./model";
import type { Kind as Shape } from "../../src/sequence/schema";
import { type Metered, System } from "./system";
import { Versions } from "./store";
import { Hosted } from "./hosted";
import { Engine } from "../../src/component/engine";
import { Meter as Budget } from "../../src/component/meter";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Container } from "../../src/component/chunked/container";
import { Field } from "../../src/component/chunked/field";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Answers } from "../../src/component/chunked/answer";
import { Snapshot } from "../../src/component/chunked/snapshot";
import { Capture } from "../../src/server/capture";
import { Lineages } from "../../src/server/lineage";
import { Run } from "../../src/server/run";
import { Recorder } from "../../src/server/recorder";
import { UnitPlacement } from "../../src/component/placing";
import { Installation } from "../../src/server/installation";
import { Computed } from "../../src/server/computed";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { v } from "convex/values";
import { componentsGeneric } from "convex/server";
import type { GenericId } from "convex/values";
import type { EmbeddedComponent } from "../../src/server/define";
import { Mutation } from "../../src/server/mutation";
import { Readings } from "../../src/server/readings";
import { UnitRow } from "../../src/component/unitrow";
import { Reference } from "../../src/sequence/room/reference";
import { Minted } from "../../src/lib/minted";
import { Writer } from "../../src/lib/writer";
import { TableNumber } from "../../src/lib/table";
import { EMBEDDED, Embedded, type Unit, type Written } from "../../src/schema/embedded";
import { Pairs } from "../../src/schema/pairs";
import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";
import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Unframed } from "../../../../docs/spec/sync/peers.yaml";

export type Axis = "items" | "history" | "queued" | "writers";

/** Each axis's `s`; every other axis stands at {@link BASE} while one grows to `10s`. The items
 * start past a chunk's bound (`component/chunked/container.ts`, `BOUND`: 4,096 bytes), a list's
 * 400 items about three chunks and a text's 5,000 characters (three bytes each) about four, so
 * the run's own writes leave the chunk a write touches full at both sizes and only what grows
 * past it grows. */
export const AXES: readonly (readonly [Axis, number])[] = [
  ["items", 400],
  ["history", 100],
  ["queued", 100],
  ["writers", 100],
];
/** {@link Growth.answered}'s records, one a call, and its order's `s` in blocks: two chunks'
 * worth of ids at `s`. */
const ANSWERED = 8;
const ORDER = 200;
/** {@link Growth.chunked}: the rows of the smaller page, past every format bound at `10x`. */
const CHUNKED = 100;
/** {@link Growth.units}'s roomed rows one mutation writes, at `s`. */
const ROOMED = 100;
/** {@link Growth.carried}'s rows, and fields of a row, one record names, at `s`. */
const CARRIED = 100;
/** The rows a page {@link Growth.derived} reads, and ten times as many. */
const DERIVED = 100;
/** {@link Growth.judged}'s chain of records, one a call, at `s`. */
const CHAINED = 100;
/** {@link Growth.retired}'s kept re-key maps, grown tenfold twice, and the maps past the field its
 * shrink keeps: more than a transaction's `documentsWritten`. */
const MAPS = 100;
const SHRUNK = 20_000;
/** {@link Growth.crowded}: the held texts a push writes, enough that their folds draft more
 * documents than the maps one fold may read. */
const CROWDED = 8;
/** {@link Growth.trailing}: each run, and the rooms it is given: a `paired` run's pairs are about
 * 32 KB, so its rooms stand closer than that. */
const TRAILINGS: readonly (readonly [run: Trailed, rooms: number])[] = [
  ["held", 4],
  ["unheld", 4],
  ["beside", 4],
  ["before", 4],
  ["over", 4],
  ["nested", 4],
  ["hosted", 4],
  ["same", 4],
  ["later", 4],
  ["paired", 64],
  ["kept", 4],
];
/** {@link Growth.widened}: the characters its first run's refusal holds, and the bytes its second
 * leaves the admission row under a document's: past what the slot's fit keeps for the row's widest
 * retirement bounds and marks, by less than a logged counter adds, so the call that logs one pages the
 * receipt. */
const DENIED = 1000;
const SHORT = 60;
/** {@link Growth.forwarded}: the bytes each forwarded id leaves of a document, and whether its call
 * runs: 163 leaves its receipt one character of the widest, and 162 none. */
const IDS: readonly (readonly [short: number, fits: boolean])[] = [
  [163, true],
  [162, false],
  [0, false],
];
/** The settled pure records of a row's held texts {@link Growth.jotted} grows tenfold from. */
const JOTTED = 100;
const ANSWER = ["_embedded/transport/notes:split", `_embedded/transport/notes:${Transport.RUN}`];
/** A text's `s` on the items axis, in characters. */
const CHARACTERS = 5000;
/** A map's `s` on the items axis, in keys: its `10s` stays under Convex's 1,024 fields an
 * object. */
const KEYED = 100;
/** A text's characters while another axis grows: past a chunk's bound (`component/chunked/container.ts`,
 * `BOUND`: 4,096 bytes) at three bytes each, where the 20 it stood at were a few hundred bytes, so a
 * count per unit is the count's own growth and a step across the bound is not read as growth. */
const PAST = 1500;
/** What a field of `kind` holds while another axis grows: a map's {@link KEYED} keys (128 characters
 * each), a text's {@link PAST}, and a list's, tree's or object's items its own axis starts at. */
const held = (kind: Kind): number => (kind === "text" ? PAST : kind === "map" ? KEYED : 400);
const BASE: Readonly<Record<Exclude<Axis, "items">, number>> = {
  history: 0,
  queued: 0,
  writers: 2,
};
export const KINDS: readonly Kind[] = ["text", "list", "tree", "map", "object"];
/** The sources a unit holds in the sourced row ({@link Growth.sourced}). */
const SOURCED = 100;
/** Probe rounds: each probed kind's median is over this many operations. */
const ROUNDS = 6;
const SEED = 1;
/** The least a red count grows by, so a count of one more (a tree a level deeper) is not red. */
const SLACK = 2;
/** The counters each operation spends on the row's value whole, each judged against the operation's
 * records and the row's value bytes apart and red only where it outgrows both: a hosted write takes
 * the value whole and writes the row, reading only the chunks its changed runs cover
 * (docs/spec/fields/log.yaml, Intervals); a settle writes the row. A landing is judged by what its
 * answer carries in bytes and documents, each counter against its records and its answer bytes
 * apart, red only where it outgrows both, and the answer bytes themselves against inputs that are
 * not the wire: the bytes hold the runs and the characters it lands together, so a count that grows
 * with the writers or the items is judged against both (docs/spec/principles.yaml, Cost). Here the
 * answer bytes are the row's value: a push, and a refused write's push, hands its replayed handler
 * the row (the wire), and a sync's output is the field whole. Every other count of theirs is judged
 * per record. The device's sweep (`bench/store/src/twin/growth.rs`, `LANDS`, `REOPEN`) judges a
 * held reopen too, against the row's value bytes and the pending records and kept landing spans it
 * places again, as a held field keeps each landing since its first own record pending
 * (docs/spec/mutations/revisions.yaml, Shown); the deployment has no reopen. */
const WHOLE: ReadonlyMap<string, ReadonlySet<string>> = new Map([
  ["push", new Set(["wire"])],
  ["refuse", new Set(["wire"])],
  ["hosted", new Set(["wire"])],
  ["settle", new Set(["bytes", "wire"])],
  ["sync", new Set(["ranges", "gets", "read", "written", "bytes", "calls", "wire"])],
  ["sync:held", new Set(["ranges", "gets", "read", "written", "bytes", "calls", "wire"])],
]);
type Counter = keyof Versions["metered"];
const COUNTERS: readonly Counter[] = [
  "ranges",
  "gets",
  "read",
  "written",
  "bytes",
  "calls",
  "wire",
];

/** A write's pick that keeps the field's size: a set of a list or tree item, a map's assign, a
 * text's insert of one character and its delete in turn, an object's `items` set. */
const neutral = (kind: Kind, at: number): number => {
  switch (kind) {
    case "text":
      return at % 2 === 0 ? 0 : 0.7;
    case "list":
    case "tree":
      return 0.9;
    case "map":
      return 0.5;
    case "object":
      return 1.9 / 6;
  }
};

/** One probed operation's counts, the row value's bytes after it, and the records it carried. */
interface Sample {
  readonly counts: Readonly<Record<Counter, number>>;
  readonly bytes: number;
  readonly records: number;
}

/** A history's probed steps, by the operation kind each is judged as. */
export interface Grown {
  readonly history: History;
  readonly labels: readonly (string | undefined)[];
}

class Meter implements Metered {
  readonly samples = new Map<string, Sample[]>();
  #before: Versions["metered"] | undefined;

  constructor(private readonly labels: readonly (string | undefined)[]) {}

  begin(_: number, spent: Versions["metered"]): void {
    this.#before = { ...spent };
  }

  end(step: number, spent: Versions["metered"], value: Value, records: number): void {
    const label = this.labels[step];
    const before = this.#before;
    if (label === undefined || before === undefined) return;
    const counts = { ...spent };
    for (const counter of COUNTERS) counts[counter] -= before[counter];
    const held = this.samples.get(label) ?? [];
    held.push({ counts, bytes: DocumentSize.value(value), records });
    this.samples.set(label, held);
  }
}

/** One red: the kind, the axis, the counter, its per-operation medians at `s` and `10s` and the
 * per-unit growth. */
export interface Red {
  readonly side: string;
  readonly kind: string;
  readonly axis: string;
  readonly op: string;
  readonly counter: string;
  readonly small: number;
  readonly big: number;
  readonly growth: number;
  readonly units: readonly [number, number];
  readonly seed: number;
}

const median = (values: readonly number[]): number => {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length === 0
    ? 0
    : sorted.length % 2 === 1
      ? (sorted[mid] ?? 0)
      : ((sorted[mid - 1] ?? 0) + (sorted[mid] ?? 0)) / 2;
};

/** The independent inputs a counter is judged against, each apart ({@link WHOLE}): the records an
 * operation carries, and the bytes of the row's value. */
const RECORDS = (sample: Sample): number => Math.max(1, sample.records);
const BYTES = (sample: Sample): number => Math.max(1, sample.bytes);

/** Operations judged against another at the same size, never across sizes: a write of two
 * far-apart edits reads at most what two writes of one edit read (docs/spec/fields/log.yaml,
 * Intervals), however far apart; a tree's one-edit write reads its node's path to the root, which
 * the one-edit row judges across sizes. */
const PAIRED: ReadonlyMap<string, string> = new Map([["hosted:far", "hosted"]]);

/** The growth of one counter of one operation kind between `s` and `10s`: the medians of its
 * per-operation counts, of its units, and its per-unit growth. */
export class Judged {
  readonly small: number;
  readonly big: number;
  readonly units: readonly [number, number];
  readonly growth: number;

  constructor(
    small: readonly (readonly [number, number])[],
    big: readonly (readonly [number, number])[],
  ) {
    this.small = median(small.map(([count]) => count));
    this.big = median(big.map(([count]) => count));
    this.units = [median(small.map(([, units]) => units)), median(big.map(([, units]) => units))];
    const unit = (samples: readonly (readonly [number, number])[]): number =>
      median(samples.map(([count, units]) => count / units));
    const [a, b] = [unit(small), unit(big)];
    this.growth = a === 0 ? (b === 0 ? 1 : Number.POSITIVE_INFINITY) : b / a;
  }

  get red(): boolean {
    return this.growth > 2 && this.big - this.small * (this.units[1] / this.units[0]) >= SLACK;
  }
}

export class Growth {
  static history(this: void, kind: Kind, axis: Axis, n: number): Grown {
    const at = { ...BASE, items: held(kind), [axis]: n };
    const random = new Random(SEED);
    const refused = new Random(SEED + 1);
    const queued = new Random(SEED + 2);
    const steps: Step[] = [];
    const labels: (string | undefined)[] = [];
    let writes = 0;
    const take = (step: Step, label?: string): void => {
      steps.push(step);
      labels.push(label);
    };
    const write = (d: number, label?: string): void =>
      take({ t: "write", d, pick: neutral(kind, writes++), at: random.next(), run: 0.5 }, label);
    const devices = Math.max(2, at.writers);
    for (let d = 2; d < devices; d += 1) {
      write(d);
      take({ t: "push", d });
    }
    if (devices > 2) take({ t: "settle" });
    for (let cycle = 0; cycle < at.history; cycle += 1) {
      write(0);
      take({ t: "push", d: 0 });
      take({ t: "settle" });
    }
    if (at.history > 0) take({ t: "sync", d: 0 });
    for (let held = 0; held < at.queued; held += 1) {
      take({ t: "write", d: 1, pick: neutral(kind, writes++), at: queued.next(), run: 0.5 });
    }
    for (let round = 0; round < ROUNDS; round += 1) {
      write(0, "write");
      take({ t: "push", d: 0 }, "push");
      take({ t: "hosted", pick: neutral(kind, writes++), at: random.next(), stale: 0 }, "hosted");
      // docs/spec/fields/log.yaml, Intervals; docs/spec/fields/kinds.yaml, Diff
      const near = random.next() / 4;
      take(
        { t: "hosted", pick: neutral(kind, writes++), at: near, stale: 0, also: 1 - near },
        "hosted:far",
      );
      take({ t: "settle" }, "settle");
      take({ t: "sync", d: 0 }, "sync");
      take({ t: "refuse", d: 0, pick: neutral(kind, writes++), at: refused.next() }, "refuse");
      write(1, "write:held");
      take({ t: "sync", d: 1 }, "sync:held");
    }
    return {
      history: {
        seed: SEED,
        kind,
        size: at.items,
        devices,
        steps,
        unstarted: false,
        ...(kind === "map" ? { keys: at.items } : {}),
      },
      labels,
    };
  }

  /** Every probed kind's samples of `kind`'s history on `axis` at `n`, or its failure. */
  static async run(
    this: void,
    kind: Kind,
    axis: Axis,
    n: number,
    shape?: Shape,
  ): Promise<Map<string, Sample[]> | string> {
    const { history, labels } = Growth.history(kind, axis, n);
    const meter = new Meter(labels);
    const ran = await new System(history, false, meter, shape).run();
    if (ran.failure !== undefined)
      return `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`;
    return meter.samples;
  }

  /** Each red of `samples` at `s` against `10s`, and how many (kind, counter) pairs it judged. */
  static judge(
    this: void,
    small: ReadonlyMap<string, readonly Sample[]>,
    big: ReadonlyMap<string, readonly Sample[]>,
    found: (op: string, counter: Counter, judged: Judged) => void,
  ): number {
    let pairs = 0;
    for (const [op, at] of small) {
      if (PAIRED.has(op)) continue;
      const grown = big.get(op) ?? [];
      for (const counter of COUNTERS) {
        const inputs: readonly ((sample: Sample) => number)[] =
          WHOLE.get(op)?.has(counter) === true ? [RECORDS, BYTES] : [RECORDS];
        const pick = (samples: readonly Sample[], input: (sample: Sample) => number) =>
          samples.map((sample) => [sample.counts[counter], input(sample)] as const);
        const judged = inputs
          .map((input) => new Judged(pick(at, input), pick(grown, input)))
          .reduce((least, each) => (each.growth < least.growth ? each : least));
        if (judged.small === 0 && judged.big === 0) continue;
        pairs += 1;
        found(op, counter, judged);
      }
    }
    for (const [op, alone] of PAIRED)
      for (const [size, samples] of [
        ["s", small],
        ["10s", big],
      ] as const) {
        const [one, two] = [samples.get(alone), samples.get(op)];
        if (one === undefined || two === undefined) continue;
        for (const counter of ["ranges", "gets", "read", "bytes"] as const) {
          const pick = (taken: readonly Sample[]) =>
            taken.map((sample) => [sample.counts[counter], 1] as const);
          const judged = new Judged(pick(one), pick(two));
          if (judged.small === 0 && judged.big === 0) continue;
          pairs += 1;
          found(`${op} over ${alone} at ${size}`, counter, judged);
        }
      }
    return pairs;
  }

  /** The rows and the fields one record names, through {@link Carry}'s `wide`: each phase's
   * ranges and point reads and the documents written, per row or field, to `10s`, and of
   * started rows to the most a record names (docs/spec/fields/kinds.yaml, Commands). */
  static async carried(
    this: void,
    found: (red: Red) => void,
  ): Promise<{ pairs: number; worst: Red | undefined }> {
    let pairs = 0;
    let worst: Red | undefined;
    for (const axis of ["rows", "fields"] as const)
      for (const stand of ["unstarted", "started"] satisfies Stand[]) {
        const counted = async (n: number) => {
          const wide = await (axis === "rows" ? new Carry(1, n) : new Carry(n)).wide(stand);
          const spent = [wide.check, wide.log, wide.hold];
          return {
            ranges: spent.reduce((sum, each) => sum + each.ranges, 0),
            gets: spent.reduce((sum, each) => sum + each.gets, 0),
            written: Object.values(wide.written).reduce((sum, each) => sum + each, 0),
          };
        };
        const most = axis === "rows" && stand === "started" ? LIMITS.recordCommands : 10 * CARRIED;
        const [small, big] = [await counted(CARRIED), await counted(most)];
        for (const counter of ["ranges", "gets", "written"] as const) {
          const judged = new Judged([[small[counter], CARRIED]], [[big[counter], most]]);
          if (judged.small === 0 && judged.big === 0) continue;
          pairs += 1;
          const red: Red = {
            side: "deployment",
            kind: "list",
            axis,
            op: `push (${stand})`,
            counter,
            small: judged.small,
            big: judged.big,
            growth: judged.growth,
            units: judged.units,
            seed: 0,
          };
          if (worst === undefined || red.growth > worst.growth) worst = red;
          if (judged.red) found(red);
        }
      }
    return { pairs, worst };
  }

  /** {@link Unframed}: a mutation writing {@link ROOMED} and `10s` roomed rows, each with its
   * EMBEDDED render already among the run's renders, places each row's units in that render.
   * `reads`: the renders it reads, per row. */
  static async units(this: void, found: (red: Red) => void): Promise<Judged> {
    const placing: unknown = Reflect.get(Mutation.prototype, "units");
    const counted = async (n: number): Promise<number> => {
      let reads = 0;
      const rows = Array.from({ length: n }, (_, at) => ({
        table: "rows",
        rowId: `rows:${at + 1}`,
      }));
      const renders = new Proxy(
        rows.map(({ table, rowId }) => ({ table, rowId, field: EMBEDDED, value: {} })),
        {
          get(target, key, receiver) {
            if (typeof key === "string" && /^\d+$/.test(key)) reads += 1;
            return Reflect.get(target, key, receiver);
          },
        },
      );
      const written: Written[] = rows.map(({ table, rowId }) => ({
        table,
        rowId,
        unit: { unit: rowId, marks: new ArrayBuffer(0), sources: new ArrayBuffer(0), cells: [] },
      }));
      if (typeof placing !== "function") throw new TypeError("Mutation.units is gone");
      await Reflect.apply(placing, Object.create(Mutation.prototype), [{}, renders, written]);
      return reads;
    };
    const judged = new Judged(
      [[await counted(ROOMED), ROOMED]],
      [[await counted(10 * ROOMED), 10 * ROOMED]],
    );
    if (judged.red)
      found({
        side: "deployment",
        kind: "object",
        axis: "rows",
        op: "mutation units",
        counter: "reads",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: 0,
      });
    return judged;
  }

  /** {@link Replay}: a push's reserve of the row it writes after its handler, over one row
   * holding {@link CARRIED} and `10s` held fields, each named once as a replay names its held
   * entries (`server/replays.ts`, `run.owe`). `sized`: the bytes of the rows its reserve rebuilt,
   * per field; the row is rebuilt once, never once a field. */
  static async owed(this: void, found: (red: Red) => void): Promise<Judged> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const base: unknown = Reflect.get(Capture.prototype, "base");
    if (typeof base !== "function") throw new TypeError("Capture.base is gone");
    let sized = 0;
    Reflect.set(Capture.prototype, "base", async function (this: Capture, ...args: unknown[]) {
      const row: unknown = await Reflect.apply(base, this, args);
      if (row !== null) sized += DocumentSize.value(row);
      return row;
    });
    const counted = async (n: number): Promise<number> => {
      const names = Array.from({ length: n }, (_, at) => `f${at}`);
      const schema = defineEmbeddedSchema({
        notes: replicatedTable(Object.fromEntries(names.map((name) => [name, e.list(v.number())]))),
      });
      const installation = new Installation({ component, schema: new Computed(schema) });
      const rowId = "notes:1";
      const store = new Versions((table, _, id) =>
        table === "notes" && id === rowId
          ? { _id: id, _creationTime: 0, ...Object.fromEntries(names.map((name) => [name, [0]])) }
          : undefined,
      );
      sized = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [ctx, installation, undefined]);
        await run.owe(
          [],
          names.map(() => ({ table: "notes", rowId })),
        );
      });
      return sized;
    };
    try {
      const judged = new Judged(
        [[await counted(CARRIED), CARRIED]],
        [[await counted(10 * CARRIED), 10 * CARRIED]],
      );
      if (judged.red)
        found({
          side: "deployment",
          kind: "list",
          axis: "fields",
          op: "push owe",
          counter: "sized",
          small: judged.small,
          big: judged.big,
          growth: judged.growth,
          units: judged.units,
          seed: 0,
        });
      return judged;
    } finally {
      Reflect.set(Capture.prototype, "base", base);
    }
  }

  /** docs/spec/principles.yaml, Cost: one commit writing a row's scalar `n` times, then patching it
   * an `n`-element list: the values the commit looks at to resolve `db.vars.commitTs`, a write,
   * flat from `n` to `10n`. */
  static async stamping(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const visits = async (n: number): Promise<number> => {
      const store = new Versions(undefined, new Map([["notes", 10_001]]));
      await store.write(async (ctx) => {
        const id = await ctx.app.insert("notes", { n: 0, list: [] });
        for (let at = 1; at < n; at += 1) await ctx.app.patch("notes", id, { n: at });
        await ctx.app.patch("notes", id, { list: Array.from({ length: n }, (_, at) => at) });
      });
      return store.stamping.values / (n + 1);
    };
    const [small, big] = [await visits(100), await visits(1_000)];
    const red = big > 2 * Math.max(small, 1);
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a commit's scalar writes to one row and a list patch, values resolved a write 100 -> 1000: ${small.toFixed(1)} -> ${big.toFixed(1)}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/principles.yaml, Cost: a run that inserts, normalizes, gets and queries a row of each
   * of `n` declared tables: the table names it looks at to place each, flat from `n` to `10n`; and a
   * push's placements in each of `n` audience frames and its account frame read frames flat from `n`
   * to `10n`; and a row's one-field patches, set entries added a patch flat from `n` to `10n`
   * (docs/spec/sync/peers.yaml, Unframed). */
  static async placed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const looks = async (n: number): Promise<number> => {
      const names = Array.from({ length: n }, (_, at) => `t${at}`);
      const computed = new Computed(
        defineEmbeddedSchema(
          Object.fromEntries(names.map((name) => [name, replicatedTable({ n: v.number() })])),
        ),
      );
      let looked = 0;
      const counted = (tables: string[]): string[] =>
        new Proxy(tables, {
          get: (held, key): unknown => {
            if (typeof key === "string" && /^\d+$/.test(key)) looked += 1;
            return Reflect.get(held, key);
          },
        });
      const placements = {
        ...computed.placements,
        replicatedTables: counted(computed.placements.replicatedTables),
        localTables: counted(computed.placements.localTables),
      };
      const installation = new Installation({
        component,
        schema: {
          placements,
          placed: placements,
          names: computed.names,
          table: (name) => computed.table(name),
          merged: (name) => computed.merged(name),
        },
      });
      const store = new Versions(undefined, new Map(names.map((name, at) => [name, 10_001 + at])));
      let held = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [ctx, installation, undefined]);
        for (const name of names) {
          const id = await run.capture.insert(name, { n: 1 });
          const row = await run.capture.get(name, id);
          const first = await run.capture.query(name).first();
          if (run.capture.normalizeId(name, id) === id && row?.["n"] === 1 && first?._id === id)
            held += 1;
        }
      });
      if (held !== n) throw new TypeError(`placed ${held} of ${n} tables' rows`);
      return looked / n;
    };
    const [small, big] = [await looks(30), await looks(300)];
    const red = big > 2 * Math.max(small, 1);
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a run reaching each of its declared tables, table names looked at a table 30 -> 300: ${small.toFixed(1)} -> ${big.toFixed(1)}`,
    );
    const framed = (n: number): number => {
      let read = 0;
      const rooms = Array.from({ length: n }, (_, at) => `room${at}`);
      const frames = new Proxy(
        [...rooms, "ab".repeat(32)].map((room) => ({ room, bytes: new ArrayBuffer(60) })),
        {
          get: (held, key): unknown => {
            if (typeof key === "string" && /^\d+$/.test(key)) read += 1;
            return Reflect.get(held, key);
          },
        },
      );
      const placing = new UnitPlacement("ab".repeat(16), 0, frames);
      let found = 0;
      for (const room of rooms) {
        if (placing.at(room) !== undefined) found += 1;
        if (placing.accounted && placing.at(undefined) !== undefined) found += 1;
      }
      if (found !== 2 * n) throw new TypeError(`placed ${found} of ${2 * n} frames`);
      return read / (2 * n);
    };
    const [few, many] = [framed(100), framed(1000)];
    const crowded = many > 2 * Math.max(few, 1);
    print(
      `growth: ${crowded ? "RED deployment" : "deployment"} a push's placements of rows in each of its audience frames and its account frame, frames read a placement 100 -> 1000: ${few.toFixed(1)} -> ${many.toFixed(1)}`,
    );
    const lodges = async (n: number): Promise<number> => {
      const store = new Versions(undefined, new Map([["t0", 10_001]]));
      // oxlint-disable-next-line typescript/unbound-method -- applied to its own set, then restored
      const add = Set.prototype.add;
      let added = 0;
      let named = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [ctx, installed, undefined]);
        Set.prototype.add = function <T>(this: Set<T>, value: T): Set<T> {
          added += 1;
          return Reflect.apply(add, this, [value]);
        };
        try {
          for (let at = 0; at < n; at += 1)
            run.capture.lodge([{ table: "t0", rowId: "row", unit: "", cells: [`c${at}`] }], []);
          named = new Set(run.capture.lodging().flatMap(({ cells }) => cells)).size;
        } finally {
          Set.prototype.add = add;
        }
      });
      if (named !== n) throw new TypeError(`lodged ${named} of ${n} cells`);
      return added / n;
    };
    const installed = new Installation({
      component,
      schema: new Computed(
        defineEmbeddedSchema({
          rooms: replicatedTable({ name: v.string() }),
          seats: replicatedTable({ room: v.id("rooms"), user: e.readers("room") }),
          t0: replicatedTable({ room: e.audience(v.id("rooms")), n: v.number() }),
        }),
      ),
    });
    const enveloping = async (n: number): Promise<number> => {
      const store = new Versions(
        undefined,
        new Map([
          ["rooms", 10_001],
          ["t1", 10_002],
        ]),
      );
      let visited = 0;
      const schema = new Computed(
        defineEmbeddedSchema({
          rooms: replicatedTable({ name: v.string() }),
          seats: replicatedTable({ room: v.id("rooms"), user: e.readers("room") }),
          t1: replicatedTable({
            room: e.audience(v.id("rooms")),
            ...Object.fromEntries(
              Array.from({ length: n }, (_, at) => [
                `s${at}`,
                v.optional(e.sealed(v.string(), "room")),
              ]),
            ),
          }),
        }),
      );
      const table = schema.table.bind(schema);
      schema.table = (name) => {
        const held = table(name);
        return held?.sealedFields === undefined
          ? held
          : {
              ...held,
              sealedFields: held.sealedFields.map(
                (declared) =>
                  new Proxy(declared, {
                    get: (target, key) => {
                      if (key === "field") visited += 1;
                      return Reflect.get(target, key);
                    },
                  }),
              ),
            };
      };
      const sealing = new Installation({ component, schema });
      let named = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [ctx, sealing, undefined]);
        const room = await ctx.app.insert("rooms", { name: "" });
        sealing.sealed.get("t1");
        for (let at = 0; at < n; at += 1)
          await run.capture.insert("t1", { room, s0: new ArrayBuffer(64) });
        visited = 0;
        named = run.capture.lodging().filter(({ sealed }) => sealed?.length === 1).length;
      });
      if (named !== n) throw new TypeError(`${named} of ${n} rows named their envelope`);
      return visited / n;
    };
    const [narrow, wide] = [await enveloping(100), await enveloping(1000)];
    const scanned = wide > 2 * Math.max(narrow, 1);
    print(
      `growth: ${scanned ? "RED deployment" : "deployment"} the envelopes a push's rows are left holding, sealed declarations visited a row, 100 -> 1000 rows and declarations: ${narrow.toFixed(1)} -> ${wide.toFixed(1)}`,
    );
    const [joins, more] = [await lodges(100), await lodges(1000)];
    const copied = more > 2 * Math.max(joins, 1);
    print(
      `growth: ${copied ? "RED deployment" : "deployment"} a run's one-cell nested joins of one row, set entries added a join 100 -> 1000: ${joins.toFixed(1)} -> ${more.toFixed(1)}`,
    );
    const patches = async (n: number): Promise<number> => {
      const names = Array.from({ length: n }, (_, at) => `f${at}`);
      const wide = new Installation({
        component,
        schema: new Computed(
          defineEmbeddedSchema({
            wide: replicatedTable(
              Object.fromEntries(names.map((name) => [name, v.optional(v.number())])),
            ),
          }),
        ),
      });
      const store = new Versions(undefined, new Map([["wide", 10_001]]));
      // oxlint-disable-next-line typescript/unbound-method -- applied to its own set, then restored
      const add = Set.prototype.add;
      let added = 0;
      let named = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [{ db: ctx.app, meta: ctx.meta }, wide, undefined]);
        const id = await run.capture.insert("wide", {});
        Set.prototype.add = function <T>(this: Set<T>, value: T): Set<T> {
          added += 1;
          return Reflect.apply(add, this, [value]);
        };
        try {
          for (const name of names) await run.capture.patch("wide", id, { [name]: 1 });
        } finally {
          Set.prototype.add = add;
        }
        named = run.capture.cells.get("wide", id)?.cells.size ?? 0;
      });
      if (named !== n) throw new TypeError(`patched ${named} of ${n} cells`);
      return added / n;
    };
    const [patched, further] = [await patches(100), await patches(1000)];
    const gathered = further > 2 * Math.max(patched, 1);
    print(
      `growth: ${gathered ? "RED deployment" : "deployment"} a run's one-field patches of one row, set entries added a patch 100 -> 1000: ${patched.toFixed(1)} -> ${further.toFixed(1)}`,
    );
    return {
      failed:
        (red ? 1 : 0) +
        (crowded ? 1 : 0) +
        (scanned ? 1 : 0) +
        (copied ? 1 : 0) +
        (gathered ? 1 : 0),
    };
  }

  /** docs/spec/principles.yaml, Cost; docs/spec/fields/lineage.yaml, Shared: the pairs a nested call
   * is handed for `n` strings of its arguments over `n` declared tables, each string an id of a row
   * the run inserted or none an id: the map entries looked up a string, flat from `n` to `10n`. A
   * table that does not compile, with a field that does, fails no lookup of another table's row
   * (docs/spec/runtime/schema.yaml, Analyzed). */
  static async handed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const looks = async (n: number, ids: boolean): Promise<number> => {
      const names = Array.from({ length: n }, (_, at) => `t${at}`);
      const installation = new Installation({
        component,
        schema: new Computed(
          defineEmbeddedSchema(
            Object.fromEntries(names.map((name) => [name, replicatedTable({ n: v.number() })])),
          ),
        ),
      });
      const store = new Versions(undefined, new Map(names.map((name, at) => [name, 10_001 + at])));
      // oxlint-disable-next-line typescript/unbound-method -- applied to its own map, then restored
      const get = Map.prototype.get;
      let looked = 0;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [ctx, installation, undefined]);
        const pairs = names.map((table, at) => {
          const bits = new Uint8Array(16).fill(at + 1);
          return {
            table,
            id: TableNumber.encode(10_001 + at, bits),
            lineage: Minted.text(table, bits),
          };
        });
        run.capture.lineages.hand(pairs, []);
        const strings = pairs.map(({ id }, at) => (ids ? id : `word ${at}`));
        Map.prototype.get = function <K, V>(this: Map<K, V>, key: K): V | undefined {
          looked += 1;
          return Reflect.apply(get, this, [key]);
        };
        let named: readonly { id: string }[] = [];
        try {
          ({ named } = run.capture.lineages.given({ strings }));
        } finally {
          Map.prototype.get = get;
        }
        const want = ids ? strings.join() : "";
        if (named.map(({ id }) => id).join() !== want)
          throw new TypeError(`handed ${named.length} pairs of ${n} strings`);
      });
      return looked / n;
    };
    let failed = 0;
    for (const ids of [true, false]) {
      const [small, big] = [await looks(10, ids), await looks(100, ids)];
      const red = big > 2 * Math.max(small, 1);
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} the pairs a nested call is handed for the strings of its arguments, ${ids ? "each an id" : "none an id"}, map entries looked up a string, 10 strings and tables -> 100: ${small.toFixed(1)} -> ${big.toFixed(1)}`,
      );
    }
    return { failed };
  }

  /** docs/spec/sync/pages.yaml, Unreturned; principles.Cost ({@link Replay.derived}): a hosted read
   * derives a row's capability digests and refs only for a row its answer returns, so a page whose
   * answer returns none of the rows its handler read derives none, at 100 and 1,000 rows; the
   * page that returns them all is the control. */
  static async derived(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    for (const rows of [DERIVED, 10 * DERIVED]) {
      for (const { query, returned, digests, refs } of await new Replay(SEED).derived(rows)) {
        const red = query === "summed" && digests + refs > 0;
        if (red) failed += 1;
        print(
          `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${rows} rows read by notes:${query}, ${returned} returned: ${digests} capability digests and ${refs} refs derived, ${((digests + refs) / rows).toFixed(2)} a row read${query === "summed" ? " (want none)" : ""}`,
        );
      }
    }
    return { failed };
  }

  /** docs/spec/sync/peers.yaml, Housed; principles.Cost ({@link Replay.unitised}): a hosted read
   * answers a room's row with the units bytes it stores, decoding and encoding none, at 100 and
   * 1,000 rows. */
  static async unitised(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    for (const size of [DERIVED, 10 * DERIVED]) {
      const { rows, decoded, encoded, held, other } = await new Replay(SEED).unitised(size);
      const red = decoded + encoded > 0 || held !== rows || other > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${rows} rows of one room: ${decoded} units decoded and ${encoded} encoded, ${((decoded + encoded) / rows).toFixed(2)} a row (want none); ${held} rows answered with units, ${other} not as stored`,
      );
    }
    return { failed };
  }

  /** docs/spec/fields/disclosure.yaml, Capability; principles.Cost ({@link Replay.identified}): a
   * hosted read absorbs its reader's identity into its seals once a page, not once a row, at 100
   * and 1,000 rows, and each capability is the one the seal made before, byte for byte: signed out,
   * an empty identity, a non-ASCII one, an empty row id and digest, a 2^62 version, and two tags
   * of one row. */
  static async identified(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    const small = await new Replay(SEED).identified(DERIVED);
    const large = await new Replay(SEED).identified(10 * DERIVED);
    const red = large.extra > small.extra || small.capped === 0;
    if (red) failed += 1;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${small.capped} -> ${large.capped} sealed rows: ${small.extra} -> ${large.extra} texts sealed past each row's table, id and tags (want one a page, its reader's identity)`,
    );
    const seal = new Seal(new Uint8Array(32).map((_, at) => (at * 7 + 3) & 0xff));
    const cases: [string | undefined, string, string, string, bigint, string, string][] = [
      [undefined, "notes", "k57abc", "body", 5n, "d1", "3789c33e1f1b85ba53a3c43f4c90ae61d1"],
      [undefined, "pages", "", "title", 2n ** 62n, "", "393902f21ffbef7161cb4d77205120a8"],
      ["", "notes", "k57abc", "body", 5n, "d1", "3789c33e1f1b85ba53a3c43f4c90ae61d1"],
      ["", "pages", "", "title", 2n ** 62n, "", "393902f21ffbef7161cb4d77205120a8"],
      [
        "https://issuer|user-ü",
        "notes",
        "k57abc",
        "body",
        5n,
        "d1",
        "ee7c8bbb4868a4d0813c572799702eefd1",
      ],
      [
        "https://issuer|user-ü",
        "pages",
        "",
        "title",
        2n ** 62n,
        "",
        "d3dfa4adeb6f5b448ab553b13642cfa3",
      ],
    ];
    for (const [identity, table, rowId, name, upTo, disclosed, want] of cases) {
      const got = seal.cap(identity, { table, rowId, name }, upTo, disclosed);
      if (got === want) continue;
      failed += 1;
      print(
        `growth: RED deployment the capability of ${identity ?? "a signed-out reader"} on ${table} ${rowId} ${name} is ${got}, not ${want}`,
      );
    }
    const row = seal.row("id", { table: "notes", rowId: "r" });
    const tags = `${row.tag("a", 1n, "x")} ${row.tag("b", 2n, "y")}`;
    const want = "c9977974af130e215be556ba35412a5c edc4980019a58decf60fce27e3fb19f1";
    if (tags !== want) {
      failed += 1;
      print(`growth: RED deployment one row's two tags are ${tags}, not ${want}`);
    }
    return { failed };
  }

  /** docs/spec/fields/lineage.yaml, Packed; principles.Cost: the `refs` a hosted read answers a
   * row are a run of the entries its stored `pairs` already hold, in their order, so a read decodes
   * each id its row names once and writes no byte past the copy of the entries it keeps. Each case
   * is held to the bytes its expected refs pack to: every pair, a strict subset, none, an own
   * lineage, an id named twice and an id under a field typed another table. */
  static packed(this: void, print: (line: string) => void): { failed: number } {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const installation = new Installation({
      component,
      schema: new Computed(
        defineEmbeddedSchema({
          spaces: replicatedTable({ name: v.string() }),
          pages: replicatedTable({
            space: v.id("spaces"),
            parent: v.optional(v.id("pages")),
            links: v.optional(v.array(v.id("pages"))),
          }),
        }),
      ),
    });
    const SPACES = 10_001;
    const PAGES = 10_002;
    const id = (number: number, fill: number): string =>
      TableNumber.encode(number, new Uint8Array(16).fill(fill));
    const minted = (table: string, fill: number): string =>
      Minted.text(table, new Uint8Array(16).fill(fill));
    const space = { table: "spaces", id: id(SPACES, 1), lineage: minted("spaces", 11) };
    const page = { table: "pages", id: id(PAGES, 2), lineage: minted("pages", 12) };
    const own = { table: "pages", id: id(PAGES, 3), lineage: id(PAGES, 3) };
    const linked = { table: "pages", id: id(PAGES, 4), lineage: minted("pages", 14) };
    const other = { table: "spaces", id: id(SPACES, 5), lineage: minted("spaces", 15) };
    const cases: readonly (readonly [
      string,
      Record<string, unknown>,
      readonly (typeof space)[],
      readonly (typeof space)[],
    ])[] = [
      ["every pair", { space: space.id, parent: page.id }, [space, page], [space, page]],
      [
        "a strict subset",
        { space: space.id, parent: page.id },
        [space, page, linked, other],
        [space, page],
      ],
      ["none", { space: space.id }, [linked], []],
      ["an own lineage", { space: space.id, parent: own.id }, [space, own], [space]],
      [
        "an id named twice",
        { space: space.id, parent: page.id, links: [page.id, linked.id] },
        [space, page, linked],
        [space, page, linked],
      ],
      [
        "an id typed another table",
        { space: page.id, parent: linked.id },
        [page, linked],
        [linked],
      ],
    ];
    const packed = (row: Record<string, unknown>, pairs: Pairs): ArrayBuffer =>
      installation.refs("pages", row, pairs).packed.bytes;
    // oxlint-disable-next-line typescript/unbound-method -- restored below
    const parts = TableNumber.parts;
    // oxlint-disable-next-line typescript/unbound-method -- applied to its own array, then restored
    const slice = Uint8Array.prototype.slice;
    const bytes = Uint8Array;
    let failed = 0;
    for (const [name, row, block, want] of cases) {
      const pairs = Pairs.decode(Pairs.encode(block).bytes);
      const expected = new Uint8Array(Pairs.encode(want).bytes);
      packed(row, pairs);
      let decoded = 0;
      let written = 0;
      let inside = 0;
      TableNumber.parts = (held: string) => {
        decoded += 1;
        inside += 1;
        try {
          return Reflect.apply(parts, TableNumber, [held]);
        } finally {
          inside -= 1;
        }
      };
      const counted = (made: unknown): void => {
        const length: unknown = Reflect.get(Object(made), "byteLength");
        if (inside === 0 && typeof length === "number") written += length;
      };
      Reflect.set(
        globalThis,
        "Uint8Array",
        new Proxy(bytes, {
          construct(target, args, newTarget) {
            const made = Reflect.construct(target, args, newTarget);
            counted(made);
            return made;
          },
        }),
      );
      Uint8Array.prototype.slice = function (this: Uint8Array, ...args: [number?, number?]) {
        const made = Reflect.apply(slice, this, args);
        counted(made);
        return made;
      };
      let got: Uint8Array;
      try {
        got = new bytes(packed(Object.freeze({ ...row }), pairs));
      } finally {
        TableNumber.parts = parts;
        Reflect.set(globalThis, "Uint8Array", bytes);
        Uint8Array.prototype.slice = slice;
      }
      const named = Object.values(row).flat().length;
      const same = got.length === expected.length && got.every((byte, at) => byte === expected[at]);
      const red = !same || decoded > named || written > 2 * expected.length;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a hosted read's refs of a row whose pairs hold ${name}: ${same ? "the bytes its refs pack to" : "other bytes than its refs pack to"}, ids decoded ${decoded} of the ${named} it names (at most one each), bytes written ${written} for ${expected.length} answered (at most twice)`,
      );
    }
    return { failed };
  }

  /** docs/spec/storage/ids.md, Spelled: the ids a run asks `normalizeId` of to learn the number of
   * the last of `n` tables, and of one the deployment lacks, holding an id of neither. */
  static async numbered(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const installation = new Installation({
      component,
      schema: new Computed(defineEmbeddedSchema({ notes: replicatedTable({ n: v.number() }) })),
    });
    const asks = async (n: number, table: string, number?: number): Promise<number> => {
      const store = new Versions(
        undefined,
        new Map(Array.from({ length: n }, (_, at) => [`t${at}`, 10_001 + at])),
      );
      return await store.read(store.now, async (ctx) => {
        let asked = 0;
        const normalizeId = (table: string, id: string): string | null => {
          asked += 1;
          if (asked > 10 * n) throw new TypeError(`${table} of ${n} tables: past ${10 * n} ids`);
          return ctx.app.normalizeId(table, id);
        };
        const lineages: Lineages = Reflect.construct(Lineages, [
          { ...ctx, db: { ...ctx.app, normalizeId } },
          installation,
          { get: async () => null },
        ]);
        const learned = lineages.number(table);
        if (learned !== number) throw new TypeError(`${table} of ${n} tables: number ${learned}`);
        return asked;
      });
    };
    const [small, big] = [await asks(100, "t99", 10_100), await asks(1000, "t999", 11_000)];
    const lacked = await asks(100, "lacked").catch(String);
    const red = big > 2 * small || lacked !== small;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} the number of the last of 100 -> 1000 tables, ids asked of normalizeId: ${small} -> ${big}; of a table it lacks: ${lacked}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/fields/log.yaml, Hosted: a read of a row whose {@link CARRIED} and `10s` held fields its run wrote
   * before reading it. `copied`: the map entries its read walks, per field; the fields its ledger wrote leave one copy, never one a field. */
  static async unwritten(this: void, found: (red: Red) => void): Promise<Judged> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const iterate = Map.prototype[Symbol.iterator];
    const entries: unknown = Reflect.get(Map.prototype, "entries");
    if (typeof entries !== "function") throw new TypeError("Map.prototype.entries is gone");
    let copied = 0;
    const counting = function* (this: Map<unknown, unknown>): MapIterator<[unknown, unknown]> {
      for (const entry of Reflect.apply(entries, this, [])) {
        copied += 1;
        yield entry;
      }
    };
    const counted = async (n: number): Promise<number> => {
      const names = Array.from({ length: n }, (_, at) => `f${at}`);
      const schema = defineEmbeddedSchema({
        notes: replicatedTable(Object.fromEntries(names.map((name) => [name, e.list(v.number())]))),
      });
      const installation = new Installation({ component, schema: new Computed(schema) });
      const store = new Versions(undefined, new Map([["notes", 10_001]]));
      let read: unknown;
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [
          { db: ctx.app, meta: ctx.meta },
          installation,
          undefined,
        ]);
        const id = await run.capture.insert(
          "notes",
          Object.fromEntries(names.map((name) => [name, [0]])),
        );
        await run.capture.patch("notes", id, Object.fromEntries(names.map((name) => [name, [1]])));
        copied = 0;
        Reflect.set(Map.prototype, Symbol.iterator, counting);
        try {
          read = await run.capture.get("notes", id);
        } finally {
          Reflect.set(Map.prototype, Symbol.iterator, iterate);
        }
      });
      if (Reflect.get(Object(read), "f0")?.[0] !== 1)
        throw new TypeError(`unwritten read ${JSON.stringify(read)}, not its written fields`);
      return copied;
    };
    try {
      const judged = new Judged(
        [[await counted(CARRIED), CARRIED]],
        [[await counted(10 * CARRIED), 10 * CARRIED]],
      );
      if (judged.red)
        found({
          side: "deployment",
          kind: "list",
          axis: "fields",
          op: "written read",
          counter: "copied",
          small: judged.small,
          big: judged.big,
          growth: judged.growth,
          units: judged.units,
          seed: 0,
        });
      return judged;
    } finally {
      Reflect.set(Map.prototype, Symbol.iterator, iterate);
    }
  }

  /** {@link Inserted}: the first reads of a row the run inserted, a revision's alone, beside a get in
   * either order, two gets and a hundred reads at once and beside a delete, read the row once for the `_creationTime` Convex stamped, which each
   * answers; and a push's run that stores a row's plain unit at its insert reads back only the
   * fields plain Convex's row holds (docs/spec/sync/peers.yaml, Inserted). */
  static async stamped(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
    const schema = defineEmbeddedSchema({ notes: replicatedTable({ n: v.number() }) });
    const installation = new Installation({ component, schema: new Computed(schema) });
    const store = new Versions(undefined, new Map([["notes", 10_001]]));
    const reads: {
      name: string;
      read: (capture: Run["capture"], id: GenericId<string>) => Promise<unknown>[];
    }[] = [
      { name: "a revision's read", read: (capture, id) => [capture.visible("notes", id)] },
      {
        name: "a get beside a revision's read",
        read: (capture, id) => [capture.get("notes", id), capture.visible("notes", id)],
      },
      {
        name: "a revision's read beside a get",
        read: (capture, id) => [capture.visible("notes", id), capture.get("notes", id)],
      },
      {
        name: "a hundred gets and revision's reads",
        read: (capture, id) =>
          Array.from({ length: 100 }, (_, at) =>
            at % 2 === 0 ? capture.get("notes", id) : capture.visible("notes", id),
          ),
      },
      {
        name: "two gets",
        read: (capture, id) => [capture.get("notes", id), capture.get("notes", id)],
      },
    ];
    let failed = 0;
    let deleted: unknown = "unread";
    await store.write(async (ctx) => {
      const run: Run = Reflect.construct(Run, [
        { db: ctx.app, meta: ctx.meta },
        installation,
        undefined,
      ]);
      const id = await run.capture.insert("notes", { n: 0 });
      await run.capture.patch("notes", id, { n: 1 });
      const [, after] = await Promise.all([
        run.capture.delete("notes", id),
        run.capture.visible("notes", id),
      ]);
      deleted = after;
    });
    if (deleted !== null) failed += 1;
    print(
      `growth: ${deleted === null ? "deployment" : "RED deployment"} a revision's read beside a delete of a row its run inserted and patched: ${deleted === null ? "none" : JSON.stringify(deleted)}`,
    );
    for (const { name, read } of reads) {
      let documents = 0;
      let stamps: unknown[] = [];
      await store.write(async (ctx) => {
        const run: Run = Reflect.construct(Run, [
          { db: ctx.app, meta: ctx.meta },
          installation,
          undefined,
        ]);
        const id = await run.capture.insert("notes", { n: 0 });
        const before = ctx.used.documentsRead;
        const rows = await Promise.all(read(run.capture, id));
        stamps = rows.map((row): unknown => Reflect.get(Object(row), "_creationTime"));
        documents = ctx.used.documentsRead - before;
      });
      const stamp = stamps[0];
      const red =
        documents !== 1 ||
        typeof stamp !== "number" ||
        stamp <= 0 ||
        stamps.some((each) => each !== stamp);
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} ${name} at once, the first of a row its run inserted: ${documents} document(s) read, stamps ${[...new Set(stamps)].join(", ")} of ${stamps.length}`,
      );
    }
    const roomed = new Installation({
      component,
      schema: new Computed(
        defineEmbeddedSchema({
          rooms: replicatedTable({ name: v.string() }),
          seats: replicatedTable({ room: v.id("rooms"), user: e.readers("room") }),
          placed: replicatedTable({ room: e.audience(v.id("rooms")), n: v.number() }),
        }),
      ),
    });
    let units = 0;
    let shown: string[] = [];
    await store.write(async (ctx) => {
      const room = await ctx.db.insert("rooms", { name: "r" });
      const capture: Recorder = Reflect.construct(Recorder, [
        ctx,
        roomed,
        undefined,
        ctx.db,
        undefined,
        new UnitPlacement("ab".repeat(16), 0, []),
      ]);
      const id = await capture.insert("placed", { room, n: 0 });
      units = Embedded.decode(await ctx.db.get(id)).units.length;
      shown = [await capture.get("placed", id), await capture.visible("placed", id)].map((row) =>
        Object.keys(Object(row)).sort().join(","),
      );
    });
    const bare = shown.length === 2 && shown.every((keys) => keys === "_creationTime,_id,n,room");
    if (units !== 1 || !bare) failed += 1;
    print(
      `growth: ${units === 1 && bare ? "deployment" : "RED deployment"} a get and a revision's read of a row its push's run inserted and placed: ${units} unit(s) stored, fields read ${shown.join(" | ")}`,
    );
    return { failed };
  }

  /** docs/spec/mutations/admission.yaml, Marked: {@link Replay.marked}. */
  static async marked(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { failed, reads } = await new Replay(SEED).marked();
    const red = reads.mints > 0;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a writer's second insert, its first acknowledged: mints ranges read ${reads.mints}, none past its mark`,
    );
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print(
        "growth: deployment every id and amend filed behind a mark was found: a first push's, a moved record's, one moved twice, one beside a lower counter, an amend's across a reset",
      );
    return { failed: failed.length + (red ? 1 : 0) };
  }

  /** docs/spec/fields/kinds.yaml, Diff */
  static async covered(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const row = new Hosted({ kind: "text" });
    const base = ["a", "b", "c", "d"].map((each) => each.repeat(2500)).join("");
    const emptied = base.slice(0, 2500) + base.slice(5000);
    const edited = `${emptied.slice(0, 2498)}A${emptied.slice(2499, 2501)}B${emptied.slice(5101)}`;
    let red = false;
    for (const written of [base, emptied, edited]) red ||= (await row.write(written)) !== undefined;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a write on both sides of an emptied chunk renders what it wrote`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/fields/log.yaml, Reseeded */
  static async reseeded(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const row = new Hosted({
      kind: "list",
      item: { kind: "map", fields: [["t", { kind: "text" }]] },
    });
    const retexted = (t: string): Value => {
      const [item] = Array.isArray(row.value) ? row.value : [];
      return [{ ...Object(item), t }];
    };
    await row.write([{ t: "a" }]);
    await row.write(retexted("ab"));
    for (const outside of ["c", "d"]) {
      // Plain code writes the row, and the next hosted write re-seeds.
      row.value = retexted(outside);
      await row.write(retexted(`${outside}e`));
    }
    const held = await row.store.read(row.store.now, async (ctx) => {
      const docs: unknown[] = await ctx.db.query("chunkBodies").collect();
      return docs.flatMap((doc) => {
        const address: unknown = Reflect.get(Object(doc), "address");
        if (address === undefined) return [];
        const inc: unknown = Reflect.get(Object(doc), "inc");
        return [`${JSON.stringify(address)} ${String(inc)}`];
      });
    });
    const red = held.length < 3 || new Set(held).size !== held.length;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} an item's containers number past the generations before them: ${held.length} documents, ${new Set(held).size} apart`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/runtime/limits/fields.yaml, Fits */
  static async maximal(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const row = new Hosted({
      kind: "list",
      item: {
        kind: "map",
        fields: [
          ["a", { kind: "text" }],
          ["b", { kind: "text" }],
        ],
      },
    });
    const red = await row.write(Array.from({ length: 7900 }, () => ({ a: "x", b: "y" }))).then(
      () => !Array.isArray(row.value) || row.value.length !== 7900,
      () => true,
    );
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a list of 7,900 items of two collaborative texts is written whole`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/principles.yaml, Cost: the documents read by a write of one node's text, and by one
   * appending a node, in a tree and in a list of blocks each holding a rich text, at 400 and
   * 4,000. */
  static async itemised(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const counted = async (
      kind: "tree" | "list",
      n: number,
    ): Promise<[edit: number, append: number]> => {
      const row = new Hosted({
        kind,
        item: { kind: "map", fields: [["content", { kind: "rich" }]] },
      });
      const content = (text: string): Value => ({ marks: [], text });
      const blocks = (): Value[] => (Array.isArray(row.value) ? row.value : []);
      await row.write(Array.from({ length: n }, () => ({ content: content("x") })));
      const spent: number[] = [];
      for (const written of [
        () =>
          blocks().map((each, at) =>
            at === n / 2 ? { ...valueObject(each), content: content("xy") } : each,
          ),
        () => [...blocks(), { content: content("z") }],
      ]) {
        const next = written();
        const kept = await row.write(next);
        const shown = kept ?? next;
        const [wrote, shows] = [next, shown].map((each) =>
          Array.isArray(each) ? valueField(each[n / 2], "content") : undefined,
        );
        if (
          !Array.isArray(shown) ||
          shown.length !== next.length ||
          !equalValues(shows ?? null, wrote ?? null)
        )
          throw new EmbeddedInvariantError("growth: a block's write renders apart from it");
        spent.push(row.store.spent?.documentsRead ?? 0);
      }
      return [spent[0] ?? 0, spent[1] ?? 0];
    };
    let failed = 0;
    for (const kind of ["tree", "list"] as const) {
      const [small, big] = [await counted(kind, 400), await counted(kind, 4000)];
      const red = big.some((read, at) => read > 2 * (small[at] ?? 0));
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a write to one block of a ${kind} of rich texts, documents read, 400 -> 4000 blocks: edit ${small[0]} -> ${big[0]}, append ${small[1]} -> ${big[1]}`,
      );
    }
    return { failed };
  }

  /** docs/spec/fields/merge.yaml, Assigned: the containers built naming the items an insert of 400
   * blocks holds, and of 4,000. */
  static inserted(this: void, print: (line: string) => void): { failed: number } {
    const { item, read } = Container;
    let built = 0;
    Container.item = (...args) => {
      built += 1;
      return item(...args);
    };
    Container.read = (...args) => {
      built += 1;
      return read(...args);
    };
    const counted = (n: number): number => {
      built = 0;
      const blocks = Array.from({ length: n }, () => ({ content: { marks: [], text: "x" } }));
      const named = Field.named(
        { kind: "tree", item: { kind: "map", fields: [["content", { kind: "rich" }]] } },
        blocks,
      );
      if (!Array.isArray(named) || named.some((each) => valueField(each, "_id") === undefined))
        throw new EmbeddedInvariantError("growth: an inserted block without its _id");
      return built;
    };
    try {
      const [small, big] = [counted(400), counted(4000)];
      const red = big > 0;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} an insert of blocks, containers built, 400 -> 4000 blocks: ${small} -> ${big}`,
      );
      return { failed: red ? 1 : 0 };
    } finally {
      Container.item = item;
      Container.read = read;
    }
  }

  /** docs/spec/fields/log.yaml, Named: an inserted list's first and second one-block edits, at 400
   * blocks and 4,000, write no document per block; its chunk answer carries every block's text, and
   * each block no record wrote is byte for byte the first state a device lays of the same row. */
  static async untouched(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const kind: Shape = {
      kind: "list",
      item: { kind: "map", fields: [["content", { kind: "text" }]] },
    };
    const counted = async (n: number): Promise<[first: number, later: number, apart: number]> => {
      const row = new Hosted(kind);
      row.value = Field.named(
        kind,
        Array.from({ length: n }, (_, at) => ({ content: `block ${at}` })),
      );
      const spent: number[] = [];
      const edited = new Set<number>([n / 2, n / 2 + 1]);
      for (const block of edited) {
        const next = (Array.isArray(row.value) ? row.value : []).map((each, at) =>
          at === block ? { ...valueObject(each), content: `block ${at}, edited` } : each,
        );
        if (!equalValues((await row.write(next)) ?? next, next))
          throw new EmbeddedInvariantError("growth: a block's write renders apart from it");
        spent.push(row.store.spent?.documentsWritten ?? 0);
      }
      const answer = await row.store.read(row.store.now, async (ctx) =>
        new Answers(Reflect.construct(ConvexReads, [ctx])).chunks(
          Lineage.ref("notes", "notes:1", "body"),
          kind,
          row.value,
          undefined,
        ),
      );
      const laid = Field.seeded(
        new Snapshot(Snapshot.born("", 0n)),
        Field.first({ field: "", table: "", rowId: "", name: "" }, kind, row.value),
        kind,
        row.value,
      );
      await laid.adopted(row.value);
      await laid.lay();
      const carried = new Map(
        (answer.kind === "started" ? answer.nested : []).map((each) => [
          each.address.join("/"),
          each.docs ?? [],
        ]),
      );
      let apart = 0;
      const blocks = Array.isArray(row.value) ? row.value : [];
      for (const [at, each] of blocks.entries()) {
        const id = valueField(each, "_id");
        const address = [`$${typeof id === "string" ? id : ""}`, "content"];
        const docs = carried.get(address.join("/")) ?? [];
        const part = laid.parts.find((held) => held.address.join("/") === address.join("/"));
        const seeded = part?.container.router.entries.map(({ inc }) => part.container.bytes(inc));
        const same =
          docs.length > 0 &&
          (edited.has(at) ||
            (seeded?.length === docs.length &&
              docs.every(({ chunk }, i) =>
                equalValues(Uint8Array.from(chunk).buffer, seeded[i]?.slice().buffer ?? null),
              )));
        if (!same) apart += 1;
      }
      return [spent[0] ?? 0, spent[1] ?? 0, apart];
    };
    const [small, big] = [await counted(400), await counted(4000)];
    const red = big[0] > 400 || big[1] > 2 * small[1] || small[2] + big[2] > 0;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} one block of an inserted list, documents written, 400 -> 4000 blocks: first edit ${small[0]} -> ${big[0]}, second ${small[1]} -> ${big[1]}; answered containers apart from a device's first state ${small[2]} -> ${big[2]}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/principles.yaml, Cost: the engine calls of a write emptying a list, each a whole
   * pass over the documents lent to it, at 400 items and 4,000. */
  static async emptied(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const chunked = Engine.chunked;
    let calls = 0;
    Engine.chunked = (write) => {
      calls += 1;
      return chunked(write);
    };
    const counted = async (n: number): Promise<number> => {
      const row = new Hosted({ kind: "list", item: { kind: "value" } });
      await row.write(Array.from({ length: n }, (_, at) => `item ${at}`));
      calls = 0;
      await row.write([]);
      return calls;
    };
    try {
      const [small, big] = [await counted(400), await counted(4000)];
      const red = big > small + SLACK;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a list emptied, engine calls, 400 -> 4000 items: ${small} -> ${big}`,
      );
      return { failed: red ? 1 : 0 };
    } finally {
      Engine.chunked = chunked;
    }
  }

  /** docs/spec/sync/push.yaml, Batch: {@link Replay.several}. */
  static async several(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const failed = await new Replay(SEED).several();
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print(
        "growth: deployment a call of two records was refused and filed neither; each record's own call filed it",
      );
    return { failed: failed.length };
  }

  /** docs/spec/mutations/replay.yaml, Admitted; docs/spec/mutations/admission.yaml, Gap:
   * {@link Replay.gapped}. */
  static async gapped(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const failed = await new Replay(SEED).gapped();
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print(
        "growth: deployment a clean record its admission row answers was answered clock and out-of-order; a retired writer's records across gaps each answered a resend as first",
      );
    return { failed: failed.length };
  }

  /** {@link Respelled}, {@link Runs}: {@link ANSWERED} records, one a call, each inserting a block
   * and placing it in a held order after the block the record before it inserted, by that block's
   * id (the live `inserts` check's `papers:insert`), over an order of `s` and `10s` blocks.
   * `answered`: the bytes their runs answer, per record. A run that answers what it wrote whole
   * answers the order whole each record. `args`: the bytes their calls hand their runs per record
   * past the first {@link ANSWERED}, from twice as many: what each record adds, the order its
   * handler reads crossing once a run, as plain Convex's mutation reads its row once. */
  static async answered(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const counted = async (records: number, filled: number) => {
      const left = await new Replay(SEED).split(records, filled, true);
      const runs = ANSWER.flatMap((name) => {
        const run = left.crossed.get(name);
        return run === undefined ? [] : [run];
      });
      const sum = (key: "args" | "result" | "calls"): number =>
        runs.reduce((total, run) => total + run[key], 0);
      return {
        failure: left.failure,
        args: sum("args"),
        result: sum("result"),
        calls: sum("calls"),
      };
    };
    const sizes = [ORDER, 10 * ORDER] as const;
    const once = [await counted(ANSWERED, ORDER), await counted(ANSWERED, 10 * ORDER)] as const;
    const twice = [
      await counted(2 * ANSWERED, ORDER),
      await counted(2 * ANSWERED, 10 * ORDER),
    ] as const;
    for (const [at, n] of sizes.entries())
      for (const ran of [once[at], twice[at]])
        if (ran === undefined || ran.failure !== undefined || ran.calls === 0) {
          print(
            `growth: RED deployment list answered: at ${n} blocks ${ran?.failure === undefined ? "no record ran" : `${ran.failure.check}: ${ran.failure.message}`}`,
          );
          return { pairs: 0, failed: 1 };
        }
    const [small, big] = once;
    const [smaller, bigger] = twice;
    for (const [axis, what, a, b] of [
      ["answered", "their runs answer", small.result, big.result],
      ["args", "the call hands their runs", smaller.args - small.args, bigger.args - big.args],
    ] as const) {
      const judged = new Judged([[a, ANSWERED]], [[b, ANSWERED]]);
      print(
        `growth: deployment list ${axis} ${ORDER} -> ${10 * ORDER} blocks: ${ANSWERED} records in ${small.calls} -> ${big.calls} run(s), ${2 * ANSWERED} in ${smaller.calls} -> ${bigger.calls}; ${what} ${(a / ANSWERED).toFixed(0)} -> ${(b / ANSWERED).toFixed(0)} B a record (${judged.growth.toFixed(2)}x); their calls hand ${small.args} -> ${big.args} B`,
      );
      if (!judged.red) continue;
      found({
        side: "deployment",
        kind: "list",
        axis,
        op: "run",
        counter: "wire",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      });
    }
    return { pairs: 2, failed: 0 };
  }

  /** {@link Respelled}, {@link Runs}: a chain of {@link CHAINED} and `10x` as many records, one a
   * call, each placing the block it inserts after the one the record before it inserted, by
   * that block's id, so each record's write respells the one before it and the records past it
   * stand on its correction. `applies`: the records the calls' chunk fields apply, per record. */
  static async judged(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const counted = async (records: number) => {
      const applies = new Applies();
      const left = await new Replay(SEED).split(records, 0, true, applies);
      const calls = ANSWER.reduce((sum, name) => sum + (left.crossed.get(name)?.calls ?? 0), 0);
      return { failure: left.failure, applies: applies.count, calls };
    };
    const [small, big] = [await counted(CHAINED), await counted(10 * CHAINED)];
    for (const [n, ran] of [
      [CHAINED, small],
      [10 * CHAINED, big],
    ] as const)
      if (ran.failure !== undefined || ran.calls === 0) {
        print(
          `growth: RED deployment list judged: at ${n} records ${ran.failure === undefined ? "no record ran" : `${ran.failure.check}: ${ran.failure.message}`}; replay: sweep`,
        );
        return { pairs: 0, failed: 1 };
      }
    const judged = new Judged([[small.applies, CHAINED]], [[big.applies, 10 * CHAINED]]);
    print(
      `growth: deployment list judged ${CHAINED} -> ${10 * CHAINED} chained records: in ${small.calls} -> ${big.calls} run(s), ${small.applies} -> ${big.applies} applies, ${(small.applies / CHAINED).toFixed(1)} -> ${(big.applies / (10 * CHAINED)).toFixed(1)} a record (${judged.growth.toFixed(2)}x)`,
    );
    if (judged.red)
      found({
        side: "deployment",
        kind: "list",
        axis: "judged",
        op: "run",
        counter: "applies",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      });
    return { pairs: 1, failed: 0 };
  }

  /** docs/spec/fields/log.yaml, Hold: a `jot`, which defers its held write's fold, then
   * {@link CHAINED} and `10x` as many plain `label`s of its row, one record a call. `calls`: the function calls the pushes committed, per record (a trial throws, so
   * it rolls back uncounted); `applies`: the records the chunk fields apply, per record. */
  static async labels(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const counted = async (records: number) => {
      const applies = new Applies();
      const left = await new Replay(SEED).labels(records, applies);
      let calls = 0;
      for (const crossed of left.crossed.values()) calls += crossed.calls;
      const runs = left.crossed.get(ANSWER[1] ?? "")?.calls ?? 0;
      const trials = [...left.crossed].reduce(
        (sum, [name, { calls }]) => (name.endsWith("fields:push") ? sum + calls : sum),
        0,
      );
      return { failure: left.failure, applies: applies.count, calls, runs, trials };
    };
    const [small, big] = [await counted(CHAINED), await counted(10 * CHAINED)];
    for (const [n, ran] of [
      [CHAINED, small],
      [10 * CHAINED, big],
    ] as const)
      if (ran.failure !== undefined) {
        print(
          `growth: RED deployment labels: at ${n} labels ${ran.failure.check}: ${ran.failure.message}`,
        );
        return { pairs: 0, failed: 1 };
      }
    for (const counter of ["calls", "applies"] as const) {
      const judged = new Judged(
        [[small[counter], CHAINED + 1]],
        [[big[counter], 10 * CHAINED + 1]],
      );
      print(
        `growth: deployment labels, a jot then ${CHAINED} -> ${10 * CHAINED} labels of its row: ${small.runs} -> ${big.runs} run(s), ${small.trials} -> ${big.trials} committed fields:push call(s); ${counter} ${small[counter]} -> ${big[counter]}, ${(small[counter] / (CHAINED + 1)).toFixed(1)} -> ${(big[counter] / (10 * CHAINED + 1)).toFixed(1)} a record (${judged.growth.toFixed(2)}x)`,
      );
      if (!judged.red) continue;
      found({
        side: "deployment",
        kind: "text",
        axis: "labels",
        op: "push",
        counter,
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      });
    }
    return { pairs: 2, failed: 0 };
  }

  /** docs/spec/fields/log.yaml, Hold; docs/spec/principles.yaml, Cost: {@link JOTTED} and `10x` as
   * many settled pure records of a row's held texts, then one push naming one of them or all: the
   * dead index entries it walked in its writer's admission and the ranges it began; and a push
   * naming one text of eight begins no more ranges than of one. */
  static async jotted(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const cases = [
      [1, "one"],
      [8, "one"],
      [8, "all"],
    ] as const;
    const big = new Map<string, Record<Jotted, number>>();
    let pairs = 0;
    for (const [held, naming] of cases) {
      const of = `${held} held, naming ${naming}`;
      const ran = [
        await new Replay(SEED).jotted(JOTTED, held, naming),
        await new Replay(SEED).jotted(10 * JOTTED, held, naming),
      ] as const;
      const failed = ran.find((each) => each.failure !== undefined)?.failure;
      if (failed !== undefined) {
        print(`growth: RED deployment jotted, ${of}: ${failed.check}: ${failed.message}`);
        return { pairs, failed: 1 };
      }
      const [small, grown] = [ran[0].walked, ran[1].walked];
      big.set(of, grown);
      for (const op of ["admission", "ranges"] as const) {
        const judged = new Judged([[small[op], 1]], [[grown[op], 1]]);
        pairs += 1;
        print(
          `growth: ${judged.red ? "RED deployment" : "deployment"} jotted, ${of}, ${JOTTED} -> ${10 * JOTTED} settled pure records: ${op} ${small[op]} -> ${grown[op]} (${judged.growth.toFixed(2)}x)`,
        );
        if (judged.red)
          found({
            side: "deployment",
            kind: "text",
            axis: `jotted ${of}`,
            op: "push",
            counter: op,
            small: judged.small,
            big: judged.big,
            growth: judged.growth,
            units: judged.units,
            seed: SEED,
          });
      }
    }
    const [alone, among] = [big.get("1 held, naming one"), big.get("8 held, naming one")];
    pairs += 1;
    if (alone === undefined || among === undefined || among.ranges > alone.ranges) {
      print(
        `growth: RED deployment jotted: a push naming one of 8 held texts began ${among?.ranges} ranges, of 1 ${alone?.ranges}`,
      );
      return { pairs, failed: 1 };
    }
    print(
      `growth: deployment jotted: a push naming one of 8 held texts began ${among.ranges} ranges, of 1 ${alone.ranges}`,
    );
    // A push's reads hold each row's named fields once, however many of one row it names.
    const values: unknown = Reflect.get(Array.prototype, "values");
    if (typeof values !== "function") throw new TypeError("Array.prototype.values is gone");
    const iterate = Array.prototype[Symbol.iterator];
    let iterated = 0;
    const counting = function* (this: unknown[]): ArrayIterator<unknown> {
      for (const each of Reflect.apply(values, this, [])) {
        iterated += 1;
        yield each;
      }
    };
    const named = (n: number): number => {
      const rowIds = new Map<string, string>();
      for (let at = 0; at < n; at += 1) rowIds.set(`f${at}`, "row");
      iterated = 0;
      Reflect.set(Array.prototype, Symbol.iterator, counting);
      try {
        Reflect.construct(ConvexReads, [{ meta: { getSnapshotTs: () => 0n } }, rowIds]);
      } finally {
        Reflect.set(Array.prototype, Symbol.iterator, iterate);
      }
      return iterated;
    };
    const fields = new Judged([[named(JOTTED), JOTTED]], [[named(10 * JOTTED), 10 * JOTTED]]);
    pairs += 1;
    print(
      `growth: ${fields.red ? "RED deployment" : "deployment"} jotted, ${JOTTED} -> ${10 * JOTTED} named fields of one row: elements iterated reading them ${fields.small} -> ${fields.big} (${fields.growth.toFixed(2)}x a field)`,
    );
    return { pairs, failed: fields.red ? 1 : 0 };
  }

  /** docs/spec/fields/hosted.yaml, Write; docs/spec/storage/component/tables.md, Crossed
   * ({@link Replay.hosted}): what each keystroke of a run no device made reads and writes. */
  static async hosted(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const { failure, counted } = await new Replay(SEED).hosted();
    for (const line of counted) print(`growth: deployment hosted ${line}`);
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(`growth: RED deployment hosted: ${failure.check}: ${failure.message}`);
    return { pairs: 0, failed: 1 };
  }

  /** docs/spec/fields/merge.yaml, Floor ({@link Replay.retired}): a fold that retires re-key maps
   * reads the maps it deletes and one more, at {@link MAPS}, ten and a hundred times as many kept;
   * one whose maps outweigh the field by {@link SHRUNK} maps, more than a transaction may delete,
   * applies, each fold after it lowering the excess; and a follower and an edit across a drain
   * ({@link Replay.across}) see the floor it moves. */
  static async retired(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const ran: [number, number, number][] = [];
    for (const n of [MAPS, 10 * MAPS, 100 * MAPS]) {
      const { failure, read, deleted, refused } = await new Replay(SEED).retired(n, n * 40 + PAST);
      if (failure !== undefined || refused) {
        print(
          `growth: RED deployment retired at ${n} maps: ${failure === undefined ? "the edit was refused" : `${failure.check}: ${failure.message}`}`,
        );
        return { pairs: ran.length, failed: 1 };
      }
      print(
        `growth: deployment retired, ${n} kept maps: one retiring fold read ${read} maps and deleted ${deleted}`,
      );
      ran.push([n, read, deleted]);
    }
    let worst: Red | undefined;
    for (const [[a, read, deleted], [b, grownRead, grownDeleted]] of [
      [ran[0], ran[1]],
      [ran[1], ran[2]],
    ] as const) {
      if (a === undefined || b === undefined) continue;
      const judged = new Judged([[read, deleted + 1]], [[grownRead, grownDeleted + 1]]);
      print(
        `growth: ${judged.red ? "RED " : ""}deployment retired, ${a} -> ${b} kept maps: maps read a deleted map and one ${(read / (deleted + 1)).toFixed(2)} -> ${(grownRead / (grownDeleted + 1)).toFixed(2)} (${judged.growth.toFixed(2)}x)`,
      );
      const red: Red = {
        side: "deployment",
        kind: "text",
        axis: "maps",
        op: "retire",
        counter: "chunkMaps read",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      };
      if (judged.red && (worst === undefined || red.growth > worst.growth)) worst = red;
    }
    if (worst !== undefined) found(worst);
    const shrunk = await new Replay(SEED).retired(SHRUNK, PAST);
    if (shrunk.failure !== undefined) {
      print(
        `growth: RED deployment retired, ${SHRUNK} maps past the field: ${shrunk.failure.check}: ${shrunk.failure.message}`,
      );
      return { pairs: 3, failed: 1 };
    }
    print(
      `growth: deployment retired, ${SHRUNK} maps past the field: ${shrunk.refused ? "the edit was refused" : `the fold read ${shrunk.read} maps and deleted ${shrunk.deleted}; the edits after it ${shrunk.shrinking ? "each lowered" : "did not each lower"} the maps' excess${shrunk.drained === undefined ? "" : `, drained by ${shrunk.drained}`}`}`,
    );
    if (shrunk.refused || !shrunk.shrinking)
      found({
        side: "deployment",
        kind: "text",
        axis: "maps shrink",
        op: "retire",
        counter: "refused",
        small: 0,
        big: 1,
        growth: Number.POSITIVE_INFINITY,
        units: [1, 1],
        seed: SEED,
      });
    return { pairs: 3, failed: (await Growth.crowded(print)) + (await Growth.trailing(print)) };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged ({@link Replay.trailing}): a fold after a
   * patch its run owes reads the maps it retires, and the one past them, each as large as a document, only
   * as they fit what the whole commit and the step's reserve leave, and one more would not, at
   * the rooms {@link TRAILINGS} spreads over a document; at the last byte that leaves one map more
   * no room and the first that does; at the last byte that leaves the first map none and the first
   * that does; and a document under that, where a map read would fit nothing. */
  static async trailing(this: void, print: (line: string) => void): Promise<number> {
    let failed = 0;
    const step = Budget.STEP.bytesWritten ?? 0;
    const bytes = LIMITS.documentBytes;
    const ran = async (
      run: Trailed,
      room: number,
      fits: (left: number, retired: number) => boolean,
    ) => {
      const { failure, read, retired, written } = await new Replay(SEED).trailing(room, run);
      const left = LIMITS.bytesWritten - step - written - (retired + 1) * bytes;
      const red = failure !== undefined || !fits(left, retired) || (read > 0 && left < 0);
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} retired, a text written after a patch its run owes (${run}), ${room} B left: ${failure === undefined ? `${read} maps read and ${retired} retired, ${left} B left past them, the step and a commit of ${written} B` : `${failure.check}: ${failure.message}`}`,
      );
      return { edge: room + bytes - left, retired };
    };
    for (const [run, rooms] of TRAILINGS) {
      let ended = { edge: 0, retired: 0 };
      for (let at = 0; at < rooms; at += 1)
        ended = await ran(
          run,
          step + 3 * bytes + (at * bytes) / rooms,
          (left) => left >= 0 && left < bytes,
        );
      const { edge, retired } = ended;
      for (const more of [retired + 1, 1]) {
        const at = edge - (retired + 1 - more) * bytes;
        await ran(run, at - 1, (_left, held) => held === more - 1);
        await ran(run, at, (left, held) => held === more && left === 0);
      }
      await ran(run, edge - (retired + 1) * bytes, (_left, held) => held === 0);
    }
    return failed;
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged ({@link Replay.crowded}): a push writing
   * one text retires its maps, and one writing {@link CROWDED} texts retires the last's too, its
   * maps no longer past the field's bytes after the last push. */
  static async crowded(this: void, print: (line: string) => void): Promise<number> {
    let failed = 0;
    for (const texts of [1, CROWDED]) {
      const { failure, excess } = await new Replay(SEED).crowded(texts);
      const red = failure !== undefined || (excess.at(-1) ?? 1) > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} retired, the last of ${texts} texts each push writes: ${failure === undefined ? `its maps' bytes past the field's after each push ${excess.join(", ")}` : `${failure.check}: ${failure.message}`}`,
      );
    }
    return failed;
  }

  /** docs/spec/storage/outbox.md, Twice ({@link Replay.forwarded}): a call forwarded under an id
   * {@link IDS} short of a document runs and its admission row stays a document once it retires, and
   * one whose id leaves its receipt no room is refused `limitExceeded`, writing nothing. */
  static async forwarded(this: void, print: (line: string) => void): Promise<number> {
    let failed = 0;
    for (const [short, fits] of IDS) {
      const bytes = LIMITS.documentBytes - short;
      const { failure, answers, wrote, most, left } = await new Replay(SEED).forwarded(bytes);
      const answer = fits ? "answered" : "EMBEDDED_INADMISSIBLE limitExceeded";
      const red =
        failure !== undefined ||
        answers.some((each) => each !== answer) ||
        wrote > 0 !== fits ||
        left > 0 ||
        most > LIMITS.documentBytes;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} two calls forwarded under ids of ${bytes} B: ${failure === undefined ? `${answers.join(", ")}; ${wrote} documents written, receipts left ${left}, the admission row took ${most} B of ${LIMITS.documentBytes}` : `${failure.check}: ${failure.message}`}`,
      );
    }
    return failed;
  }

  /** docs/spec/mutations/admission.yaml, Slot: an admission row a settle fitted to
   * {@link SHORT} bytes short of a document stays a document as the pass that settle started names
   * a longer forwarded call, and the pass ends ({@link Replay.widened}); and as a call logs its
   * writer's first counter ({@link Replay.logged}). The refusal its slot held is answered again. */
  static async widened(this: void, print: (line: string) => void): Promise<number> {
    let failed = 0;
    for (const [name, run] of [
      [
        "a collection",
        async (data: number) => {
          const { left, collection, ...ran } = await new Replay(SEED).widened(data);
          return {
            ...ran,
            ended: left === 0 && collection === "idle",
            said: `, forwarded receipts left ${left}, collection ${collection}`,
          };
        },
      ],
      [
        "a logged counter",
        async (data: number) => {
          const ran = await new Replay(SEED).logged(data);
          return { ...ran, ended: ran.most < ran.fitted, said: "" };
        },
      ],
    ] as const) {
      const trial = await run(DENIED);
      const fit = LIMITS.documentBytes - SHORT;
      const ran = trial.failure === undefined ? await run(fit - (trial.fitted - DENIED)) : trial;
      const red =
        ran.failure !== undefined ||
        ran.fitted !== fit ||
        ran.most > LIMITS.documentBytes ||
        !ran.ended ||
        !ran.resent.startsWith("rejected") ||
        ran.resent !== trial.resent;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} ${name} over an admission row its settle fitted to ${ran.fitted} B: ${ran.failure === undefined ? `the row took ${ran.most} B of ${LIMITS.documentBytes}${ran.said}, the refusal's resend answered ${ran.resent}` : `${ran.failure.check}: ${ran.failure.message}`}`,
      );
    }
    return failed;
  }

  /** {@link Bundled}: the bytes each hosted function's module loads, reported. */
  static async bundled(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    let failed = 0;
    for (const module of Bundled.modules()) {
      const { bytes, by, files } = await Bundled.measure(module);
      if (bytes === 0) failed += 1;
      print(
        `growth: deployment bundled ${module} ${bytes} B: ${by
          .slice(0, 12)
          .map(([place, size]) => `${place} ${size}`)
          .join(", ")}; largest ${files
          .slice(0, 10)
          .map(([file, size]) => `${file} ${size}`)
          .join(", ")}`,
      );
    }
    return { pairs: 0, failed };
  }

  /** docs/spec/sync/peers.yaml, Sourced; docs/spec/principles.yaml, Cost: a unit's render keeps each
   * distinct source once, finding a source it kept by the source itself, so a unit of
   * {@link SOURCED} sources and one of `10x` compare as many byte arrays a source: the byte arrays
   * its render compares (`Uint8Array.prototype.every`, counted while it runs) are judged a source. */
  static sourced(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): { pairs: number; failed: number } {
    const compared = (count: number): number => {
      const held: Unit = {
        unit: "u",
        marks: new ArrayBuffer(0),
        sources: Writer.encode((out) => {
          out.count(count);
          for (let at = 0; at < count; at++)
            new Reference(
              { account: 1, device: 1 },
              at,
              new Uint8Array(32).map((_, byte) => (at >> (8 * (byte % 4))) & 0xff),
              { successions: 0, removals: 0 },
              1n,
            ).encode(out);
        }).slice().buffer,
        cells: Array.from({ length: count }, (_, at) => ({ cell: `c${at}`, source: at })),
      };
      let calls = 0;
      Object.defineProperty(Uint8Array.prototype, "every", {
        configurable: true,
        value(this: Uint8Array, predicate: (byte: number, at: number) => unknown): boolean {
          calls += 1;
          for (let at = 0; at < this.length; at++) if (!predicate(this[at] ?? 0, at)) return false;
          return true;
        },
      });
      try {
        new UnitRow({ unit: "u" }).unit(held, undefined, [{}], ["x"]);
      } finally {
        Reflect.deleteProperty(Uint8Array.prototype, "every");
      }
      return calls;
    };
    const [small, big] = [compared(SOURCED), compared(10 * SOURCED)];
    const judged = new Judged([[small, SOURCED]], [[big, 10 * SOURCED]]);
    print(
      `growth: deployment sourced ${SOURCED} -> ${10 * SOURCED} sources a unit: ${small} -> ${big} byte arrays compared (${judged.growth.toFixed(2)}x a source)`,
    );
    if (judged.red)
      found({
        side: "deployment",
        kind: "sourced",
        axis: "sources",
        op: "render",
        counter: "compared",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      });
    return { pairs: 1, failed: 0 };
  }

  /** docs/spec/runtime/client.yaml, Validated: the validators a refusal of an object lacking each of
   * `fields` required fields reads, declared last name first, its words naming the first. */
  static #lacking(this: void, fields: number): number {
    let reads = 0;
    const value: Record<string, ObjectFieldType> = {};
    for (let at = fields; at > 0; at -= 1)
      value[`f${String(at).padStart(4, "0")}`] = {
        get fieldType(): ValidatorJSON {
          reads += 1;
          return { type: "string" };
        },
        optional: false,
      };
    let words = "";
    try {
      validateJson({}, { type: "object", value }, (said) => said, { holds: () => false });
    } catch (error) {
      words = errorMessage(error);
    }
    if (!words.startsWith("Object is missing the required field `f0001`."))
      throw new EmbeddedInvariantError(
        `growth: a refusal named another field: ${words.slice(0, 80)}`,
      );
    return reads;
  }

  /** docs/spec/queries/watches.yaml, Arguments; docs/spec/queries/pagination.yaml, Asked: nested
   * queries and reads handed arguments plain Convex takes answer as its controls do. */
  static async argued(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const [few, many] = [Growth.#lacking(100) / 100, Growth.#lacking(1000) / 1000];
    print(
      `growth: device validated an object lacking 100 -> 1000 fields: ${few} -> ${many} validator reads a field`,
    );
    if (many > SLACK * few) {
      print(
        `growth: RED device validated: an object lacking 1000 required fields, declared last name first, read ${many} validators a field, ${few} at 100`,
      );
      return { pairs: 1, failed: 1 };
    }

    return { pairs: 0, failed: 0 };
  }

  /** docs/spec/queries/pagination.yaml, Asked: an open whose `endCursor` ends past its
   * `numItems` answered every row to that cursor, as Convex answers it; and
   * docs/spec/runtime/limits/transactions.yaml, Query: a page read after its handler's own index
   * ranges reach `PAGE_LIMITS` answered; and Guarded: a run's every crossing of the component
   * refused typed where it cannot start ({@link Replay.spent}); and
   * docs/spec/sync/pages.yaml, Chunked: a page whose answer outgrows the return limit while its
   * handler's value fits lands whole from its chunks, one whose value does not refused; and
   * docs/spec/queries/pagination.yaml, Journal: a query no subscription runs pins no end ({@link Replay.journaled}); and
   * docs/spec/runtime/client.yaml, Scanned: a page read to its last row at its row limit is done ({@link Replay.exhausted}), and one its
   * byte limit cut reads no further than its last row ({@link Replay.cut}). */
  static async ended(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const [few, many] = [Growth.#siblings(100) / 100, Growth.#siblings(1000) / 1000];
    print(
      `growth: deployment nested calls 100 -> 1000 siblings: ${few} -> ${many} tape words moved a call`,
    );
    if (many > SLACK * few) {
      print(
        `growth: RED deployment siblings: a run recording 1000 one-number nested calls moved ${many} tape words a call, ${few} at 100`,
      );
      return { pairs: 1, failed: 1 };
    }
    const [ten, hundred] = [await new Replay(SEED).fanned(10), await new Replay(SEED).fanned(100)];
    print(
      `growth: deployment nested calls 10 -> 100 over two modules: ${ten} -> ${hundred} bytes handed a call; loaded mask ${MASK} bytes (size)`,
    );
    print(
      `growth: deployment nested queries: ${await new Replay(SEED).queried()} bytes crossed a call, its arguments and answer (size)`,
    );
    if (hundred > SLACK * ten) {
      print(
        `growth: RED deployment loaded: a run of 100 nested calls over two modules handed ${hundred} bytes a call, ${ten} at 10`,
      );
      return { pairs: 1, failed: 1 };
    }
    const [some, more] = [await new Replay(SEED).swarmed(10), await new Replay(SEED).swarmed(100)];
    print(
      `growth: deployment nested calls 10 -> 100 started together: ${some} -> ${more} reserve sums a call`,
    );
    if (more > SLACK * some) {
      print(
        `growth: RED deployment swarmed: 100 nested calls started together added ${more} reserve sums a call, ${some} at 10`,
      );
      return { pairs: 1, failed: 1 };
    }

    return { pairs: 0, failed: 0 };
  }

  /** docs/spec/sync/pages.yaml, Nested: the tape words a run recording `calls` nested calls, each
   * of a one-number tape, moves as it takes them, counted through the array operations that
   * move them. */
  static #siblings(this: void, calls: number): number {
    const readings = new Readings(undefined);
    const prototype = Array.prototype;
    const { push, splice, slice } = prototype;
    const iterated = prototype[Symbol.iterator];
    let moved = 0;
    const countedPush = function (this: unknown[], ...items: unknown[]): number {
      moved += items.length;
      return Reflect.apply(push, this, items);
    };
    const countedSplice = function (this: unknown[], ...args: unknown[]): unknown[] {
      const out: unknown[] = Reflect.apply(splice, this, args);
      moved += out.length + Math.max(0, args.length - 2);
      return out;
    };
    const countedSlice = function (this: unknown[], ...args: unknown[]): unknown[] {
      const out: unknown[] = Reflect.apply(slice, this, args);
      moved += out.length;
      return out;
    };
    const countedIterate = function (this: unknown[]): Iterator<unknown> {
      moved += this.length;
      return Reflect.apply(iterated, this, []);
    };
    for (let at = 0; at < calls; at += 1) {
      const place = readings.nested();
      Reflect.set(prototype, "push", countedPush);
      Reflect.set(prototype, "splice", countedSplice);
      Reflect.set(prototype, "slice", countedSlice);
      Reflect.set(prototype, Symbol.iterator, countedIterate);
      try {
        readings.took([0], place.at);
      } finally {
        Reflect.set(prototype, "push", push);
        Reflect.set(prototype, "splice", splice);
        Reflect.set(prototype, "slice", slice);
        Reflect.set(prototype, Symbol.iterator, iterated);
      }
    }
    return moved;
  }

  /** docs/spec/sync/pages.yaml, Chunked: a page whose value sits just within Convex's return
   * limit crosses in as many chunks at {@link CHUNKED} rows as at `10x`: its chunk count is fixed
   * by Convex's limits, never by its rows. */
  static async chunked(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const counts: number[] = [];
    for (const rows of [CHUNKED, 10 * CHUNKED]) {
      const chunks = await new Replay(SEED).chunked(rows);
      if (typeof chunks !== "number") {
        print(
          `growth: RED deployment page chunks: at ${rows} rows ${chunks.check}: ${chunks.message}`,
        );
        return { pairs: 0, failed: 1 };
      }
      counts.push(chunks);
    }
    const [small = 0, big = 0] = counts;
    const judged = new Judged([[small, 1]], [[big, 1]]);
    print(
      `growth: deployment page chunks ${CHUNKED} -> ${10 * CHUNKED} rows: ${small} -> ${big} chunks (${judged.growth.toFixed(2)}x)`,
    );
    if (judged.growth > 1)
      found({
        side: "deployment",
        kind: "list",
        axis: "rows",
        op: "open",
        counter: "chunks",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: SEED,
      });
    return { pairs: 1, failed: 0 };
  }

  /** The items axis of {@link FIELDED}, a list and a tree whose items declare a collaborative
   * kind, over the plain list's and tree's histories at `s` and `10s` items. */
  static async fielded(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const [, s] = AXES.find(([axis]) => axis === "items") ?? ["items", 400];
    let pairs = 0;
    let failed = 0;
    for (const [name, kind, shape] of FIELDED) {
      const [small, big] = [
        await Growth.run(kind, "items", s, shape),
        await Growth.run(kind, "items", 10 * s, shape),
      ];
      if (typeof small === "string" || typeof big === "string") {
        failed += 1;
        const failure =
          typeof small === "string"
            ? `at ${s}: ${small}`
            : `at ${10 * s}: ${typeof big === "string" ? big : ""}`;
        print(
          `growth: RED deployment ${name} items: the history failed its checks ${failure}; replay: sweep`,
        );
        continue;
      }
      const parts: string[] = [];
      pairs += Growth.judge(small, big, (op, counter, judged) => {
        parts.push(
          `${op} ${counter} ${judged.small} -> ${judged.big} (${Number.isFinite(judged.growth) ? judged.growth.toFixed(2) : "from 0"}x)`,
        );
        if (judged.red)
          found({
            side: "deployment",
            kind: name,
            axis: "items",
            op,
            counter,
            small: judged.small,
            big: judged.big,
            growth: judged.growth,
            units: judged.units,
            seed: SEED,
          });
      });
      print(`growth: deployment ${name} items ${s} -> ${10 * s}: ${parts.join(", ")}`);
    }
    return { pairs, failed };
  }

  static line(this: void, red: Red, tag = "RED"): string {
    const fixed = (n: number): string => (Number.isInteger(n) ? String(n) : n.toFixed(1));
    return `growth: ${tag} ${red.side} ${red.kind} ${red.axis} ${red.op} ${red.counter}: ${fixed(red.small)} a op -> ${fixed(red.big)} (${Number.isFinite(red.growth) ? red.growth.toFixed(1) : "from 0"}x a unit; units ${fixed(red.units[0])} -> ${fixed(red.units[1])}); seed ${red.seed}, replay: ${KINDS.some((kind) => kind === red.kind) ? `sweep ${red.kind} ${red.axis}` : "sweep"}`;
  }

  /** The sweep over `kinds` and `axes`: every red printed, one line an axis; whether none was. */
  static async sweep(
    this: void,
    kinds: readonly Kind[] = KINDS,
    axes: readonly Axis[] = AXES.map(([axis]) => axis),
    print: (line: string) => void,
  ): Promise<boolean> {
    let reds = 0;
    const report = (red: Red): void => {
      reds += 1;
      print(Growth.line(red));
    };
    for (const [axis, s] of AXES) {
      if (!axes.includes(axis)) continue;
      let pairs = 0;
      let worst: Red | undefined;
      for (const kind of kinds) {
        const sized =
          axis !== "items" ? s : kind === "text" ? CHARACTERS : kind === "map" ? KEYED : s;
        const [small, big] = [
          await Growth.run(kind, axis, sized),
          await Growth.run(kind, axis, 10 * sized),
        ];
        const failed =
          typeof small === "string"
            ? `at ${sized}: ${small}`
            : typeof big === "string"
              ? `at ${10 * sized}: ${big}`
              : undefined;
        if (failed !== undefined || typeof small === "string" || typeof big === "string") {
          reds += 1;
          print(
            `growth: RED deployment ${kind} ${axis}: the history failed its checks ${failed ?? ""}; replay: sweep ${kind} ${axis}`,
          );
          continue;
        }
        pairs += Growth.judge(small, big, (op, counter, judged) => {
          const red: Red = {
            side: "deployment",
            kind,
            axis,
            op,
            counter,
            small: judged.small,
            big: judged.big,
            growth: judged.growth,
            units: judged.units,
            seed: SEED,
          };
          if (worst === undefined || red.growth > worst.growth) worst = red;
          if (judged.red) report(red);
        });
      }
      print(
        `growth: deployment ${axis} ${s} -> ${10 * s}${axis === "items" ? ` (a text's characters ${CHARACTERS} -> ${10 * CHARACTERS}, a map's keys ${KEYED} -> ${10 * KEYED})` : ""}: ${kinds.length} kind(s), ${pairs} (operation, counter) pairs judged; largest ${worst === undefined ? "none" : `${worst.kind} ${worst.op} ${worst.counter} ${worst.growth.toFixed(2)}x a unit`}`,
      );
    }
    if (kinds.length === KINDS.length && axes.includes("items")) {
      const fielded = await Growth.fielded(report, print);
      reds += fielded.failed;
      print(
        `growth: deployment items, a list and a tree whose items declare a cell: ${fielded.pairs} pairs judged`,
      );
    }
    if (kinds.length === KINDS.length && axes.includes("items")) {
      // `failed` counts a replay that failed its checks; a red row is `report`'s, never counted twice.
      const answered = await Growth.answered(report, print);
      reds += answered.failed;
      const chunked = await Growth.chunked(report, print);
      reds += chunked.failed;
      const judged = await Growth.judged(report, print);
      reds += judged.failed;
      const labels = await Growth.labels(report, print);
      reds += labels.failed;
      const jotted = await Growth.jotted(report, print);
      reds += jotted.failed;
      const sourced = Growth.sourced(report, print);
      reds += sourced.failed;
      reds += (await Growth.widened(print)) + (await Growth.forwarded(print));
      const hosted = await Growth.hosted(report, print);
      reds += hosted.failed;
      reds += (await Growth.retired(report, print)).failed;
      const bundled = await Growth.bundled(report, print);
      reds += bundled.failed;
      const ended = await Growth.ended(report, print);
      reds += ended.failed;
      const argued = await Growth.argued(report, print);
      reds += argued.failed;
      const stamped = await Growth.stamped(print);
      reds += stamped.failed;
      reds += (await Growth.marked(print)).failed;
      reds += (await Growth.covered(print)).failed;
      reds += (await Growth.reseeded(print)).failed;
      reds += (await Growth.maximal(print)).failed;
      reds += (await Growth.emptied(print)).failed;
      reds += (await Growth.itemised(print)).failed;
      reds += Growth.inserted(print).failed;
      reds += (await Growth.untouched(print)).failed;
      reds += (await Growth.several(print)).failed;
      reds += (await Growth.gapped(print)).failed;
      reds += (await Growth.stamping(print)).failed;
      reds += (await Growth.placed(print)).failed;
      reds += (await Growth.handed(print)).failed;
      reds += Growth.packed(print).failed;
      reds += (await Growth.derived(print)).failed;
      reds += (await Growth.identified(print)).failed;
      reds += (await Growth.unitised(print)).failed;
      reds += (await Growth.numbered(print)).failed;
    }
    if (kinds.length === KINDS.length && axes.length === AXES.length) {
      const units = await Growth.units(report);
      print(
        `growth: deployment roomed rows a mutation ${ROOMED} -> ${10 * ROOMED} (units): reads ${units.small} -> ${units.big}, ${units.growth.toFixed(2)}x a row`,
      );
      const owed = await Growth.owed(report);
      print(
        `growth: deployment held fields a row ${CARRIED} -> ${10 * CARRIED} (push owe): sized ${owed.small} -> ${owed.big} B, ${owed.growth.toFixed(2)}x a field`,
      );
      const unwritten = await Growth.unwritten(report);
      print(
        `growth: deployment held fields a row ${CARRIED} -> ${10 * CARRIED} (written read): copied ${unwritten.small} -> ${unwritten.big}, ${unwritten.growth.toFixed(2)}x a field`,
      );
      const carried = await Growth.carried(report);
      print(
        `growth: deployment rows and fields ${CARRIED} -> ${10 * CARRIED} (carry wide): ${carried.pairs} pairs judged; largest ${carried.worst === undefined ? "none" : `${carried.worst.axis} ${carried.worst.op} ${carried.worst.counter} ${carried.worst.growth.toFixed(2)}x a unit`}`,
      );
    }
    print(`growth: deployment ${reds === 0 ? "no red" : `${reds} red`}`);
    return reds === 0;
  }
}
