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
 * the axis, the counter, both values and the seed, unless {@link Baseline} lists it. The device
 * side is the twin's
 * (`bench/store/src/twin/growth.rs`), over the same histories. JavaScript allocations are not
 * counted here; the device side counts the Rust allocator's.
 */
import { Walk } from "../../src/schema/id";
import { applyCuts } from "../../src/component/sequenced/cut";
import type { ObjectFieldType, ValidatorJSON, Value } from "convex/values";
import { Seal } from "../../src/lib/seal";

import { DocumentSize } from "../../src/lib/size";
import { LIMITS } from "../../src/lib/limits";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { validateJson } from "../../src/client/validate";
import { Applies } from "./applies";
import { Bundled } from "./bundled";
import { Carry, type Stand } from "./carry";
import { Named } from "./named";
import { Passed } from "./passed";
import { Bearer } from "./bearer";
import type { Json } from "../runner/json";
import { Reds } from "./reds";
import { Told } from "./told";
import { Waited } from "./waited";
import {
  BURIES,
  ITEMIZES,
  JUMBLED,
  NAMES,
  FILLED,
  OVERWRITES,
  TYPED,
  type Jotted,
  LENGTHY,
  Replay,
  type Trailed,
  UNCODED,
  UNOWNED,
} from "./replay";
import { MASK } from "./app";
import { SAME } from "./walked";
import { Builders } from "./builders";
import { Transport } from "../../src/server/transport";
import { FIELDED } from "./fielded";
import { type History, Random, type Step } from "./history";
import type { Kind } from "./model";
import type { Kind as Shape } from "../../src/sequence/schema";
import { type Metered, System } from "./system";
import { type Ctx, Versions } from "./store";
import { type Collection, Receipts } from "../../src/component/sequenced/receipts";
import type { Doc } from "../../src/component/_generated/dataModel";
import { Replicas } from "../../src/component/sequenced/replicas";
import { Amends } from "../../src/component/sequenced/amends";
import type { Receipt } from "../../src/component/sequenced/answers";
import { Retirement } from "../../src/component/retirement";
import { retire as retireStep } from "../../src/component/steps";
import { Revisions } from "../../src/component/revision";
import type { MutationCtx } from "../../src/component/server";
import { Room } from "../../src/component/room";
import { Skips } from "../../src/component/sequenced/skips";
import { Admissions, type Signer } from "../../src/component/sequenced/admissions";
import { Header } from "../../src/sequence/room/header";
import { Writer as Owner } from "../../src/sequence/writer";
import { Cells } from "../../src/lib/cells";
import { Meter as Budget } from "../../src/component/meter";
import { ConvexReads } from "../../src/component/chunked/reads";
import { ReplicaName } from "../../src/component/replicaname";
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
import { componentsGeneric, type GenericDocument } from "convex/server";
import type { GenericId } from "convex/values";
import type { EmbeddedComponent } from "../../src/server/define";
import { Mutation } from "../../src/server/mutation";
import { Readings } from "../../src/server/readings";
import { Views } from "../../src/server/views";
import { Lent } from "../../src/server/lent";
import { record } from "../../src/lib/record";
import { Returned } from "../../src/lib/returned";
import { Intact } from "../../src/server/intact";
import { Walked } from "../../src/server/walked";
import { Clones } from "../../src/server/clones";
import { Watched } from "../../src/server/watched";
import { UnitRow } from "../../src/component/unitrow";
import { Reference } from "../../src/sequence/room/reference";
import { Hex } from "../../src/lib/hex";
import { Minted } from "../../src/lib/minted";
import { Reader } from "../../src/lib/reader";
import { Writer } from "../../src/lib/writer";
import { TableNumber } from "../../src/lib/table";
import { valueObject } from "../../src/sequence/values";
import { captured } from "../../src/runtime/context/values";
import type { Spelled } from "../../../../docs/spec/runtime/shim.yaml";
import {
  EMBEDDED,
  Embedded,
  type Placement,
  type Unit,
  type Written,
} from "../../src/schema/embedded";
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
/** {@link Growth.buried}: the fewest devices, each having read the last, whose rows one settle cannot
 * read. */
const NAMED = 790;
const ORDER = 200;
/** {@link Growth.chunked}: the rows of the smaller page, past every format bound at `10x`. */
const CHUNKED = 100;
/** {@link Growth.units}'s roomed rows one mutation writes, at `s`. */
const ROOMED = 100;
/** {@link Growth.carried}'s rows, and fields of a row, one record names, at `s`. */
const CARRIED = 100;
/** {@link Growth.allocated}'s rows a merge walks, at `n`. */
const ALLOCATED = 300;
/** The rows a page {@link Growth.derived} reads, and ten times as many. */
const DERIVED = 100;
/** The notes a page of `sweep walked` returns. */
const WALKED_ROWS = 3;
/** docs/spec/mutations/admission.yaml, Amended: the refused fields of one receipt. */
const AMENDS = 100;
/** docs/spec/mutations/admission.yaml, Amended: the bytes a live writer's slot holds. */
const SLOTTED = 800;
/** docs/spec/sync/retention.yaml, Retired: the rows a collection or release deletes, at `n`, each
 * of bytes no step deletes a hundred of, so each pass spans steps. */
const RESUMED = 100;
const STEPPED = 100_000;
/** docs/spec/mutations/admission.yaml, Slot: the bytes of a slot receipt, and what a verdict adds. */
const GROWN = 400_000;
/** docs/spec/runtime/limits/fields.yaml, Batch: a receipt the verdict {@link GROWN} grows past a page. */
const PAGED = 700_000;
/** docs/spec/mutations/admission.yaml, Slot: the unacknowledged pushes of one writer, at `s`. */
const UNACKED = 100;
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
  ["logged", 4],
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
const SHORT = 90;
/** {@link Growth.forwarded}: the bytes each forwarded id leaves of a document, and whether its call
 * runs: 163 leaves its receipt one character of the widest, and 162 none. */
const IDS: readonly (readonly [short: number, fits: boolean])[] = [
  [163, true],
  [162, false],
  [0, false],
];
/** The settled pure records of a row's held texts {@link Growth.jotted} grows tenfold from. */
const JOTTED = 100;
/** The transports the records of {@link Growth.answered} run through. */
/** {@link Bearer}'s row in `reds/`: a stamp reading its token's claims as Latin-1. */
const BEARER = "nested bearer";
/** {@link Told}'s row in `reds/`: a page told its mutation was taken before its answers left. */
const TOLD = "nested told";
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

/** A red the integrator listed in `reds/`: the row its owner's lane deletes when it fixes it,
 * and what it stands within: the growth it stood at, or, for a red from none, the count a op at
 * the larger size (`most`), since a growth from none is no number, or, for a device red judged by
 * its bound (`bench/store`'s twin), the most it stands past it (`within`). */
type Listed = {
  readonly side: string;
  readonly kind: string;
  readonly axis: string;
  readonly op: string;
  readonly counter: string;
  readonly owner: string;
} & ({ readonly growth: number } | { readonly most: number } | { readonly within: number });

/** The known reds, a baseline of debt as the shape rules' are: a red it lists at no worse growth
 * than listed is reported, not failed; an unlisted red, a listed one grown worse, and a listed row
 * no longer red fail the sweep. Only the integrator adds a row; a fix deletes its row. */
class Baseline {
  readonly #listed: readonly Listed[];
  readonly #seen = new Set<Listed>();

  constructor(side: string) {
    this.#listed = Reds.load().flatMap((row) =>
      row.side === side ? (Baseline.#decode(row) ?? []) : [],
    );
  }

  /** A growth row, or `undefined` for a row of another shape. */
  static #decode(row: Json): Listed | undefined {
    const { side, kind, axis, op, counter, owner, growth, most, within } = row;
    if (
      typeof side !== "string" ||
      typeof kind !== "string" ||
      typeof axis !== "string" ||
      typeof op !== "string" ||
      typeof counter !== "string" ||
      typeof owner !== "string"
    )
      return undefined;
    const at = { side, kind, axis, op, counter, owner };
    if (typeof most === "number") return { ...at, most };
    if (typeof within === "number") return { ...at, within };
    return typeof growth === "number" ? { ...at, growth } : undefined;
  }

  /** The row `red` stands within, or `undefined` where it fails: unlisted, or worse than listed. */
  within(red: Red): Listed | undefined {
    const row = this.#listed.find(
      (each) =>
        each.kind === red.kind &&
        each.axis === red.axis &&
        each.op === red.op &&
        each.counter === red.counter,
    );
    if (row === undefined) return undefined;
    this.#seen.add(row);
    const within =
      "most" in row
        ? red.growth === Number.POSITIVE_INFINITY && red.big <= row.most
        : "growth" in row && Math.round(red.growth * 10) / 10 <= row.growth;
    return within ? row : undefined;
  }

  /** The rows of `kinds` on `axes` the sweep found no red for, but where `failed` names the
   * history (`kind axis`) as failing its checks. */
  stale(
    kinds: readonly string[],
    axes: readonly string[],
    failed: ReadonlySet<string>,
  ): readonly Listed[] {
    return this.#listed.filter(
      (row) =>
        kinds.includes(row.kind) &&
        axes.includes(row.axis) &&
        !failed.has(`${row.kind} ${row.axis}`) &&
        !this.#seen.has(row),
    );
  }

  static line(this: void, row: Listed): string {
    const bound =
      "most" in row
        ? `at most ${row.most} a op from none`
        : "within" in row
          ? `at most ${row.within} past its bound`
          : `${row.growth}x`;
    return `${row.side} ${row.kind} ${row.axis} ${row.op} ${row.counter} (owner ${row.owner}, listed at ${bound})`;
  }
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
   * started rows to the most a record names (docs/spec/fields/kinds.yaml, Commands). A refused call
   * counts nothing, so it fails. */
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
          if (wide.refused !== undefined)
            throw new Error(
              `oracle: a push of ${n} ${axis} (${stand}) counts nothing, refused: ${wide.refused}`,
            );
          const spent = [wide.check, wide.admit, wide.log, wide.hold];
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
          named = new Set(run.capture.lodging([]).flatMap(({ cells }) => cells)).size;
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
        named = run.capture.lodging([]).filter(({ sealed }) => sealed?.length === 1).length;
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
    const votes = v.optional(v.record(v.id("rows"), v.number()));
    for (const [where, ballots] of [
      ["beside its collaborative field", replicatedTable({ title: e.text(), votes })],
      ["inside its collaborative field", replicatedTable({ title: e.object({ votes }) })],
    ] as const) {
      const installation = new Installation({
        component,
        schema: new Computed(
          defineEmbeddedSchema({
            ballots,
            rows: replicatedTable({ of: v.optional(v.id("rows")) }),
          }),
        ),
      });
      const id = TableNumber.encode(10_001, new Uint8Array(16).fill(1));
      const read = await new Versions(undefined, new Map([["rows", 10_001]]))
        .write(async (ctx) => {
          const run: Run = Reflect.construct(Run, [ctx, installation, undefined]);
          return (await run.capture.lineages.row("rows", id, { of: id })).id;
        })
        .catch(errorMessage);
      const refused = read !== id;
      if (refused) failed += 1;
      print(
        `growth: ${refused ? "RED deployment" : "deployment"} a row's lineage read while another table does not compile, its v.record keyed by v.id ${where}: ${refused ? read : "read"}, want read`,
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
          `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${rows} rows read by notes:${query}, ${returned} returned: ${digests} capability digests and ${refs} refs derived, ${((digests + refs) / rows).toFixed(2)} a row read${query === "summed" ? " (want none)" : ""}${red ? "; replay: sweep derived" : ""}`,
        );
      }
    }
    const sent = await new Replay(SEED).sent();
    failed += sent.length;
    for (const line of sent) print(`growth: RED deployment ${line}; replay: sweep derived`);
    if (sent.length === 0)
      print(
        "growth: deployment a row its handler returns with a key added in place answers its stored row's fields, capabilities and refs, and one with a field changed in place is withheld",
      );
    return { failed };
  }

  /** docs/spec/fields/disclosure.yaml, Returned ({@link Replay.walked}): a hosted read answers the
   * result Convex's own walk makes of what its handler returned, each getter run once, or refuses
   * it in Convex's words, and answers one text for one page however its handler built it. */
  static async walked(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const answered = await new Replay(SEED).walked(WALKED_ROWS);
    const itself = answered.find(({ shape }) => shape === "itself");
    let failed = 0;
    for (const { shape, text, got, want } of answered) {
      const said = [];
      if (got !== want) said.push(`answered ${got.slice(0, 400)}, not ${want.slice(0, 400)}`);
      if (Object.hasOwn(SAME, shape) && text !== itself?.text)
        said.push(`answered ${text.slice(0, 400)}, not the text of the rows themselves`);
      if (said.length === 0) continue;
      failed += 1;
      print(
        `growth: RED deployment a hosted page returned ${shape}: ${said.join("; ")}; replay: sweep walked`,
      );
    }
    print(
      `growth: deployment a hosted page returned in ${answered.length} shapes: ${failed} answered otherwise than Convex's walk`,
    );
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
        `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${rows} rows of one room: ${decoded} units decoded and ${encoded} encoded, ${((decoded + encoded) / rows).toFixed(2)} a row (want none); ${held} rows answered with units, ${other} not as stored${red ? "; replay: sweep unitised" : ""}`,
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
      `growth: ${red ? "RED deployment" : "deployment"} a hosted page of ${small.capped} -> ${large.capped} sealed rows: ${small.extra} -> ${large.extra} texts sealed past each row's table, id and tags (want one a page, its reader's identity)${red ? "; replay: sweep identified" : ""}`,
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
        `growth: RED deployment the capability of ${identity ?? "a signed-out reader"} on ${table} ${rowId} ${name} is ${got}, not ${want}; replay: sweep identified`,
      );
    }
    const row = seal.row("id", { table: "notes", rowId: "r" });
    const tags = `${row.tag("a", 1n, "x")} ${row.tag("b", 2n, "y")}`;
    const want = "c9977974af130e215be556ba35412a5c edc4980019a58decf60fce27e3fb19f1";
    if (tags !== want) {
      failed += 1;
      print(
        `growth: RED deployment one row's two tags are ${tags}, not ${want}; replay: sweep identified`,
      );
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
        `growth: ${red ? "RED deployment" : "deployment"} a hosted read's refs of a row whose pairs hold ${name}: ${same ? "the bytes its refs pack to" : "other bytes than its refs pack to"}, ids decoded ${decoded} of the ${named} it names (at most one each), bytes written ${written} for ${expected.length} answered (at most twice); replay: sweep packed`,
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
      `growth: ${red ? "RED deployment" : "deployment"} the number of the last of 100 -> 1000 tables, ids asked of normalizeId: ${small} -> ${big}; of a table it lacks: ${lacked}${red ? "; replay: sweep numbered" : ""}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/mutations/replay.yaml, Deployment: a table no schema names, which its first insert
   * creates, holds what the application wrote though the component names a table alike, and its ids
   * name it alone; the component's holds nothing of it. */
  static async unnamed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const store = new Versions(undefined, new Map([["notes", 10_001]]));
    const held = await store
      .write(async (ctx) => {
        await ctx.app.insert("strays", {});
        const id = await ctx.app.insert("invites", { body: "x" });
        await ctx.app.patch(id, { body: "y" });
        const [row, other] = [await ctx.app.get(id), ctx.app.normalizeId("strays", id)];
        return `${String(row?.["body"])}, ${String(other)}, ${(await ctx.db.query("invites").collect()).length}`;
      })
      .catch(String);
    const red = held !== "y, null, 0";
    print(
      `growth: ${red ? "RED deployment" : "deployment"} an application's table no schema names, named as the component's invites: its row's body, its id as another table's and the component's rows ${held}, want y, null, 0`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/principles.yaml, Cost: an index a read built, then two rows inserted with
   * `db.vars.commitTs` in the field it orders by and one without, committed: both directions of the index read
   * the row where its resolved stamp stands, as a scan of the whole table does. */
  static async refiled(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const store = new Versions(
      undefined,
      new Map([["notes", 10_001]]),
      new Map([["notes", new Map([["by_x", ["x"]]])]]),
    );
    const xs = (rows: readonly Record<string, unknown>[]): string =>
      rows.map(({ x }) => String(x)).join(",");
    await store.write(async (ctx) => {
      for (const x of [1n, 4_000_000n, 5_000_000n]) await ctx.app.insert("notes", { x });
    });
    await store.read(store.now, async (ctx) => {
      await ctx.app.query("notes").withIndex("by_x").collect();
    });
    await store.write(async (ctx) => {
      await ctx.app.insert("notes", { x: ctx.app.vars.commitTs });
      await ctx.app.insert("notes", { x: ctx.app.vars.commitTs });
      await ctx.app.insert("notes", { x: 3_000_000n });
    });
    const above = (q: unknown): unknown =>
      Reflect.apply(Reflect.get(Object(q), "gt"), q, ["x", 4_000_000n]);
    const [ascending, descending] = await store.read(store.now, async (ctx) => [
      await ctx.app.query("notes").withIndex("by_x").collect(),
      await ctx.app.query("notes").withIndex("by_x", above).order("desc").collect(),
    ]);
    const stamp = Versions.ts(store.now);
    const sorted = [1n, stamp, stamp, 3_000_000n, 4_000_000n, 5_000_000n].sort((a, b) =>
      a < b ? -1 : a > b ? 1 : 0,
    );
    const want = sorted.filter((x) => x > 4_000_000n).reverse();
    const red = xs(ascending) !== sorted.join(",") || xs(descending) !== want.join(",");
    print(
      `growth: ${red ? "RED deployment" : "deployment"} an index read before a commit stamped its field: ascending ${xs(ascending)}, above 4000000 descending ${xs(descending)}, want ${sorted.join(",")} and ${want.join(",")}`,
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

  /** docs/spec/sync/peers.yaml, Superseded: a push's blind write of one cell, after `rows` cells
   * its writer passed have stood and gone, reads that cell's passed rows and no other cell's, and
   * stands the one passed row it touches while another writer's stay; a row the record inserted
   * reads none. */
  /** One room author's frames, of its writer's records 1 to `count`, each at the turn `turns`
   * gives past its counter. */
  static async #frames(
    this: void,
    count: number,
    turns: readonly number[] = [0],
  ): Promise<{
    frames: { room: string; header: ArrayBuffer; signature: ArrayBuffer }[];
    writer: string;
    signer: Signer;
  }> {
    const pair = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
    if (!("privateKey" in pair)) throw new TypeError("Ed25519 made no pair");
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const commit = new Uint8Array(32).fill(7);
    const writer = Owner.keyed(key, commit).bytes;
    const room = "notes";
    const log = new Uint8Array(32).fill(3);
    const era = { successions: 0, removals: 0 };
    const author = { account: 1, device: 1 };
    const frames = [];
    for (const [counter, past] of Array.from({ length: count }, (_, at) => at + 1).flatMap((each) =>
      turns.map((turn): [number, number] => [each, turn]),
    )) {
      const header = new Header(
        author,
        counter + past,
        0,
        log,
        era,
        new Uint8Array(32),
        writer,
        commit,
        BigInt(counter),
        new Uint8Array(32),
        true,
        [],
        [],
        new Uint8Array(32),
      ).encode();
      const digest = Room.digest(room, header);
      const signature = await crypto.subtle.sign("Ed25519", pair.privateKey, digest.slice());
      frames.push({ room, header: header.slice().buffer, signature });
    }
    return {
      frames,
      writer: Hex.encode(writer),
      signer: { room, anchor: 0, log: Hex.encode(log), ...author, key: key.slice().buffer, era },
    };
  }

  /** docs/spec/sync/peers.yaml, Filed: admitting a record's room frames, each sent twice in its
   * push, writes no document and reads none, however many records its writer had admitted; and
   * Verified: a record carrying two frames of one room that differ is refused. */
  static async framed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    const sum = (tables: Readonly<Record<string, number>>): number =>
      Object.values(tables).reduce((total, each) => total + each, 0);
    for (const records of [10, 100]) {
      const { frames, writer, signer } = await Growth.#frames(records);
      const store = new Versions();
      let admitted = 0;
      let written = 0;
      let ranged = 0;
      for (const [at, frame] of frames.entries()) {
        admitted += await store.write(async (ctx) => {
          const rooms: Room = Reflect.construct(Room, [ctx]);
          return (await rooms.admit({ writer, counter: at + 1 }, [frame, frame], signer)).length;
        });
        written += sum(store.tabled.written);
        ranged += sum(store.tabled.ranged);
      }
      const red = admitted !== 2 * records || written > 0 || ranged > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} ${records} records' room frames, each sent twice in its push: frames admitted ${admitted} of ${2 * records}, documents written ${written} of 0, ranges read ${ranged} of 0`,
      );
    }
    const {
      frames: [one, other],
      writer,
      signer,
    } = await Growth.#frames(1, [0, 1]);
    if (one === undefined || other === undefined) throw new TypeError("two turns made no frames");
    const code = await new Versions()
      .write(async (ctx) => {
        const rooms: Room = Reflect.construct(Room, [ctx]);
        await rooms.admit({ writer, counter: 1 }, [one, other, one], signer);
        return "none";
      })
      .catch((error: unknown) => String(Object(Object(error).data).code));
    const refused = code === "EMBEDDED_INVALID_ARGUMENT";
    if (!refused) failed += 1;
    print(
      `growth: ${refused ? "deployment" : "RED deployment"} a record carrying two different frames of one room, the first sent again after the second: refused ${code}`,
    );
    return { failed };
  }

  /** docs/spec/mutations/admission.yaml, Marked: {@link Replay.marked}. */
  static async marked(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { failed, reads } = await new Replay(SEED).marked();
    const red = reads.mints + reads.amends > 0;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a writer's second insert, its first acknowledged: mints ranges read ${reads.mints}, amends ranges ${reads.amends}, none past its marks`,
    );
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print(
        "growth: deployment every id and amend filed behind a mark was found: a first push's, a moved record's, one moved twice, one beside a lower counter, an amend's across a reset",
      );
    return { failed: failed.length + (red ? 1 : 0) };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Started, Line: {@link Replay.roomed}. */
  static async roomed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { failed, filed } = await new Replay(SEED).roomed();
    const red = filed.most === filed.fewest;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a push whose first record leaves the rest less and less room filed from ${filed.most} records to ${filed.fewest}`,
    );
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print("growth: deployment every push with less room than its records answered what it filed");
    return { failed: failed.length + (red ? 1 : 0) };
  }

  /** docs/spec/sync/push.yaml, Batch, Refused: {@link Replay.passed}. */
  static async passed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { failed, costs, stood, spreads, shaped } = await new Replay(SEED).passed();
    let red = shaped.length;
    print(
      `growth: ${red > 0 ? "RED deployment" : "deployment"} a push's crossing holds ${shaped.length === 0 ? "nothing" : shaped.join(", ")} to a validator Convex parses on each call`,
    );
    for (const { what, records, crossings, runs, read, written, paged } of costs) {
      const first = costs.find((each) => each.what === what);
      const lone = first?.read ?? read;
      const wrote = first?.written ?? written;
      const inserted = what === "insert" ? records - 1 : 0;
      const over =
        crossings > 1 || runs > 1 || read > lone || paged > 1 || written > wrote + inserted + paged;
      if (over) red += 1;
      print(
        `growth: ${over ? "RED deployment" : "deployment"} one push of ${records} ${what}${records === 1 ? "" : "s"}: ${runs} nested calls, ${crossings} crossings, ${read} documents read and ${written} written, ${lone} and ${wrote + inserted + paged} where its records share one`,
      );
    }
    for (const { filed, crossings, heads } of spreads) {
      if (heads > filed) red += 1;
      print(
        `growth: ${heads > filed ? "RED deployment" : "deployment"} ${filed} rows' held edits, filed in ${crossings} crossings, ranged ${heads} heads, one a row where each crossing reads those of the records it takes`,
      );
    }
    const [narrow, wide] = spreads;
    if (narrow === undefined || wide === undefined) throw new TypeError("two sizes were not run");
    // What a crossing carries whatever it takes is less than one record's bytes.
    const most = Math.ceil((narrow.bytes / narrow.filed) * (wide.filed + wide.crossings));
    if (wide.bytes > most) red += 1;
    print(
      `growth: ${wide.bytes > most ? "RED deployment" : "deployment"} ${wide.filed} rows' held edits, filed in ${wide.crossings} crossings, handed them ${wide.bytes} bytes, at most ${most} where each is handed the rows of the records it takes`,
    );
    const [few, many] = stood;
    if (few === undefined || many === undefined) throw new TypeError("two sizes were not run");
    const grew = many.read * few.records > 2 * few.read * many.records;
    if (grew) red += 1;
    print(
      `growth: ${grew ? "RED deployment" : "deployment"} one push of ${few.records} -> ${many.records} rows' held edits, each nesting a query and inserting: ${few.read} -> ${many.read} documents read (${((many.read * few.records) / (few.read * many.records)).toFixed(2)}x a record)`,
    );
    for (const line of failed) print(`growth: RED deployment ${line}`);
    if (failed.length === 0)
      print("growth: deployment every drawn sequence left what one record a call leaves");
    return { failed: failed.length + red };
  }

  /** docs/spec/sync/peers.yaml, Superseded: a room record's admission ends the claims on it, its
   * superseded and passed cells alike, and the release of the record claimed ends them, each by one
   * range of claims, never one a kind. */
  static async claimed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const {
      frames: [frame],
      writer,
      signer,
    } = await Growth.#frames(1);
    if (frame === undefined) throw new TypeError("one record made no frame");
    const claimer = "d4".repeat(17);
    const store = new Versions();
    const tables = ["claims"];
    const ranged = (): number =>
      tables.reduce((sum, table) => sum + (store.tabled.ranged[table] ?? 0), 0);
    const left = (): Promise<number> =>
      store.write(async (ctx) => {
        let rows = 0;
        for (const table of tables) rows += (await ctx.db.query(table).collect()).length;
        return rows;
      });
    const claim = (): Promise<void> =>
      store.write(async (ctx) => {
        const rooms: Room = Reflect.construct(Room, [ctx]);
        await rooms.admit({ writer: claimer, counter: 1 }, [], signer);
        const wrote = new Cells();
        wrote.add("notes", "r", "title");
        const cells = ["title", "body"].map((cell) => ({ table: "notes", rowId: "r", cell }));
        await rooms.claim(
          { writer: claimer, counter: 1 },
          [{ writer, counter: 1, frame, cells }],
          wrote,
          new Cells(),
          new Set(),
        );
      });
    await claim();
    const filed = await left();
    await store.write(async (ctx) => {
      const rooms: Room = Reflect.construct(Room, [ctx]);
      const verified = await rooms.admit({ writer, counter: 1 }, [frame], signer);
      await rooms.supersede(verified, [], false, { writer, claimed: undefined });
    });
    const superseding = ranged();
    const superseded = await left();
    await claim();
    await store.write(async (ctx) => {
      const rooms: Room = Reflect.construct(Room, [ctx]);
      await rooms.release(writer, 1);
    });
    const releasing = ranged();
    const gone = await left();
    const red = filed !== 2 || superseded !== 0 || gone !== 0 || superseding > 1 || releasing > 1;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a claim's superseded and passed cells of one room record: filed ${filed} of 2, left once it is admitted ${superseded} and once its claims are released ${gone}, claim ranges admitting it read ${superseding} and releasing ${releasing}, one each`,
    );
    /** docs/spec/mutations/admission.yaml, Marked: whichever of a claim and its writer's admission
     * row was filed first, the claimed record's admission ends it; and one never claimed reads none. */
    const ordered = async (steps: readonly ("claim" | "row")[]) => {
      const filing = new Versions();
      for (const step of steps)
        await filing.write(async (ctx) => {
          if (step === "row") {
            const admissions: Admissions = Reflect.construct(Admissions, [ctx, undefined]);
            admissions.insert({
              writer,
              clock: 0,
              readyThrough: 0,
              collection: "idle",
              ...Skips.NONE,
            });
            await admissions.close();
            return;
          }
          const rooms: Room = Reflect.construct(Room, [ctx]);
          await rooms.admit({ writer: claimer, counter: 1 }, [], signer);
          const wrote = new Cells();
          wrote.add("notes", "r", "title");
          const cells = ["title", "body"].map((cell) => ({ table: "notes", rowId: "r", cell }));
          await rooms.claim(
            { writer: claimer, counter: 1 },
            [{ writer, counter: 1, frame, cells }],
            wrote,
            new Cells(),
            new Set(),
          );
        });
      const count = async (): Promise<number> =>
        await filing.write(async (ctx) => (await ctx.db.query("claims").collect()).length);
      const claimed = await count();
      await filing.write(async (ctx) => {
        const admissions: Admissions = Reflect.construct(Admissions, [ctx, undefined]);
        const rooms: Room = Reflect.construct(Room, [ctx]);
        const verified = await rooms.admit({ writer, counter: 1 }, [frame], signer);
        await rooms.supersede(verified, [], false, {
          writer,
          claimed: (await admissions.marks(writer))?.claimed,
        });
      });
      const read = filing.tabled.ranged["claims"] ?? 0;
      return { claimed, read, left: await count() };
    };
    const [before, after, none] = [
      await ordered(["claim", "row"]),
      await ordered(["row", "claim"]),
      await ordered(["row"]),
    ];
    const missed =
      before.claimed !== 2 || after.claimed !== 2 || before.left + after.left > 0 || none.read > 0;
    print(
      `growth: ${missed ? "RED deployment" : "deployment"} a record claimed ${before.claimed} times before its writer's admission row was made and ${after.claimed} after: claims left once it is admitted ${before.left} and ${after.left}, claim ranges one never claimed read ${none.read}`,
    );
    return { failed: (red ? 1 : 0) + (missed ? 1 : 0) };
  }

  /**
   * Home's cards beside many refusals on one page: a page of `refused` reads the notices it shows
   * and their newest refusals, a page of `placed` the refusals it returns, and a dismiss removes the
   * one notice and marks the one refusal it showed, at 1 as at 10,000 refusals and beside 100
   * savepoints, keeping every refusal (docs/spec/mutations/revisions.yaml, Refused).
   */
  static async refusals(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const measured = async (refusals: number) => {
      const store = new Versions();
      store.unlimited = true;
      const kept = (revId: string, at: number) => ({
        revId,
        mutationId: `m${at}`,
        status: "retained" as const,
        createdAt: at,
      });
      const newest = `rejected${refusals}`;
      await store.write(async (ctx) => {
        for (let at = 0; at < 100; at += 1)
          await ctx.db.insert("revisions", {
            ...kept(`savepoint${at}`, at),
            origin: "savepoint",
            subject: "row",
            table: "blocks",
            rowId: `b${at % 10}`,
            deleted: false,
          });
        for (let at = 1; at <= refusals; at += 1)
          await ctx.db.insert("revisions", {
            ...kept(`rejected${at}`, 100 + at),
            origin: "rejected",
            subject: "row",
            table: "blocks",
            rowId: `b${at % 10}`,
            scope: "p1",
            place: "p1",
            deleted: false,
            code: "EMBEDDED_REJECTED",
          });
        await ctx.db.insert("revisions", {
          revId: "notice:p1",
          origin: "unseen",
          subject: "notice",
          place: "p1",
          refused: newest,
          createdAt: 100 + refusals,
        });
      });
      const counts = async () =>
        await store.write(async (ctx) => {
          const all = await ctx.db.query("revisions").collect();
          return {
            notices: all.filter((row) => row.subject === "notice").length,
            refusals: all.filter((row) => row.origin === "rejected").length,
            marked: all.flatMap((row) =>
              row.origin === "rejected" && row.dismissed === true ? [row.revId] : [],
            ),
          };
        });
      store.unlimited = false;
      const [read, ranges] = [store.counted.read, store.counted.ranges];
      const page = await store.write(async (ctx) => {
        const revisions: Revisions = Reflect.construct(Revisions, [ctx]);
        return await revisions.refused({ numItems: 10, cursor: null });
      });
      const cost = { read: store.counted.read - read, ranges: store.counted.ranges - ranges };
      const shown = page.page.map((card) => `${card.place}:${card.refusal.revId}`).join();
      const placed = async (numItems: number, cursor: string | null) => {
        const [read, ranges] = [store.counted.read, store.counted.ranges];
        const listed = await store.write(async (ctx) => {
          const revisions: Revisions = Reflect.construct(Revisions, [ctx]);
          return await revisions.placed("p1", { numItems, cursor });
        });
        return {
          read: store.counted.read - read,
          ranges: store.counted.ranges - ranges,
          revs: listed.page.map((refusal) => refusal.revId),
          next: listed.continueCursor,
        };
      };
      const first = await placed(1, null);
      const ten = await placed(10, first.next);
      store.unlimited = true;
      const before = await counts();
      const dismiss = async (revId: string) => {
        store.unlimited = false;
        await store.write(async (ctx) => {
          const revisions: Revisions<MutationCtx> = Reflect.construct(Revisions, [ctx]);
          await revisions.dismiss(revId);
        });
        store.unlimited = true;
        return await counts();
      };
      const stale = await dismiss("rejected1");
      const dismissed = await dismiss(newest);
      // A page's lone refusal, newer than every one at p1, removed: its notice goes after one read
      // of its place (docs/spec/mutations/revisions.yaml, Refused).
      await store.write(async (ctx) => {
        await ctx.db.insert("revisions", {
          ...kept("lone", 101 + refusals),
          origin: "rejected",
          subject: "row",
          table: "pages",
          rowId: "p2",
          place: "p2",
          deleted: false,
          code: "EMBEDDED_REJECTED",
        });
        await ctx.db.insert("revisions", {
          revId: "notice:p2",
          origin: "unseen",
          subject: "notice",
          place: "p2",
          refused: "lone",
          createdAt: 101 + refusals,
        });
      });
      const lone = await counts();
      store.unlimited = false;
      const [unread, unranged] = [store.counted.read, store.counted.ranges];
      await store.write(async (ctx) => {
        const revisions: Revisions<MutationCtx> = Reflect.construct(Revisions, [ctx]);
        await revisions.remove("lone", { subject: "row", table: "pages", rowId: "p2" });
      });
      const removal = {
        read: store.counted.read - unread,
        ranges: store.counted.ranges - unranged,
      };
      store.unlimited = true;
      const unnoticed = lone.notices - (await counts()).notices;
      return {
        ...cost,
        first,
        ten,
        shown,
        expected: `p1:${newest}`,
        stale: before.notices - stale.notices,
        removed: before.notices - dismissed.notices,
        kept: dismissed.refusals === refusals && dismissed.marked.join() === newest,
        removal,
        unnoticed,
      };
    };
    const one = await measured(1);
    const many = await measured(10_000);
    const behind = Array.from({ length: 10 }, (_, at) => `rejected${9_999 - at}`).join();
    const red =
      many.read !== one.read ||
      many.ranges !== one.ranges ||
      many.first.read !== one.first.read ||
      many.first.revs.join() !== "rejected10000" ||
      many.ten.read !== 10 * one.first.read ||
      many.ten.revs.join() !== behind ||
      one.shown !== one.expected ||
      many.shown !== many.expected ||
      many.stale !== 0 ||
      one.removed !== 1 ||
      many.removed !== 1 ||
      !one.kept ||
      !many.kept ||
      many.removal.read !== one.removal.read ||
      many.removal.ranges !== one.removal.ranges ||
      one.unnoticed !== 1 ||
      many.unnoticed !== 1;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} Home's card for 1 -> 10,000 refusals on one page: documents read ${one.read} -> ${many.read} in ${one.ranges} -> ${many.ranges} ranges, shown ${one.shown} | ${many.shown}; a page of one of its refusals reads ${one.first.read} -> ${many.first.read}, of the ten behind it ${many.ten.read} in ${many.ten.ranges} ranges; dismiss removes ${one.removed} -> ${many.removed} notice, an older refusal's ${many.stale}, every refusal kept and the shown one alone marked ${one.kept && many.kept}; removing another page's lone refusal reads ${one.removal.read} -> ${many.removal.read} documents in ${one.removal.ranges} -> ${many.removal.ranges} ranges and removes ${one.unnoticed} -> ${many.unnoticed} notice`,
    );
    return { failed: red ? 1 : 0 };
  }

  static async taken(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const [writer, other] = ["a1".repeat(16), "b2".repeat(16)];
    const passed = (owner: string, rowId: string) => ({
      state: "passed" as const,
      digest: `${owner}${rowId}`.padEnd(64, "0"),
      table: "notes",
      rowId,
      cell: "title",
      writer: owner,
      claimed: "c3".repeat(16),
      at: 0,
    });
    const claimed = async (
      rows: number,
    ): Promise<{ walked: number; standing: number; others: number }> => {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        for (let at = 0; at < rows; at += 1) {
          await ctx.db.insert("claims", passed(writer, `gone${at}`));
          await ctx.db.insert("claims", passed(other, `kept${at}`));
        }
        await ctx.db.insert("claims", passed(writer, "touched"));
      });
      store.unlimited = false;
      store.tombs = new Map();
      await store.write(async (ctx) => {
        for (const { _id, rowId } of await ctx.db.query("claims").collect())
          if (typeof rowId === "string" && rowId.startsWith("gone"))
            await ctx.db.delete("claims", _id);
      });
      const before = store.counted;
      const [read, dead] = [before.read, before.dead];
      const standing = await store.write(async (ctx) => {
        const room: Room = Reflect.construct(Room, [ctx]);
        const wrote = new Cells();
        wrote.add("notes", "touched", "title");
        return await room.claim({ writer, counter: 1 }, [], wrote, new Cells(), new Set());
      });
      const walked = store.counted.read - read + store.counted.dead - dead;
      const others = await store.write(
        async (ctx) =>
          (await ctx.db.query("claims").collect()).filter((row) => row.writer === other).length,
      );
      return { walked, standing, others: others - rows };
    };
    const small = await claimed(100);
    const big = await claimed(1000);
    const fresh = new Versions();
    const ranges = fresh.counted.ranges;
    await fresh.write(async (ctx) => {
      const room: Room = Reflect.construct(Room, [ctx]);
      const wrote = new Cells();
      for (const cell of ["title", "body", "n"]) wrote.add("notes", "inserted", cell);
      await room.claim({ writer, counter: 1 }, [], wrote, new Cells(), new Set(["inserted"]));
    });
    const inserted = fresh.counted.ranges - ranges;
    const red =
      big.walked > 2 * small.walked + SLACK ||
      small.standing + big.standing !== 2 ||
      small.others + big.others !== 0 ||
      inserted > 0;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a blind write of one cell after its writer's 100 -> 1000 passed cells stood: entries walked ${small.walked} -> ${big.walked}, stood ${small.standing} + ${big.standing} of 2, another writer's passed rows lost ${-(small.others + big.others)}, ranges for three cells of a row the record inserted ${inserted}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/sync/peers.yaml, Superseded: a blind write that stands its writer's passed cells of
   * one claimed record's cell, passed again and again beside another writer's, reads each of its
   * own once and none of another's, never every sibling a cell it stands. */
  static async stood(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const [writer, other] = ["a1".repeat(16), "b2".repeat(16)];
    const passed = (owner: string, at: number) => ({
      state: "passed" as const,
      digest: "e5".repeat(32),
      table: "notes",
      rowId: "r",
      cell: "title",
      writer: owner,
      claimed: "c3".repeat(16),
      at,
    });
    const stood = async (passes: number): Promise<{ walked: number; superseded: number }> => {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        for (let at = 0; at < passes; at += 1) {
          await ctx.db.insert("claims", passed(writer, at));
          await ctx.db.insert("claims", passed(other, at));
        }
      });
      const read = store.counted.read;
      await store.write(async (ctx) => {
        const room: Room = Reflect.construct(Room, [ctx]);
        const wrote = new Cells();
        wrote.add("notes", "r", "title");
        await room.claim({ writer, counter: 1 }, [], wrote, new Cells(), new Set());
      });
      const walked = store.counted.read - read;
      const superseded = await store.write(
        async (ctx) =>
          (await ctx.db.query("claims").collect()).filter(({ state }) => state === "superseded")
            .length,
      );
      return { walked, superseded };
    };
    const [small, big] = [await stood(100), await stood(1000)];
    const red =
      small.walked > 2 * 100 + SLACK ||
      big.walked > 2 * 1000 + SLACK ||
      small.superseded !== 1 ||
      big.superseded !== 1;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a blind write standing 100 -> 1000 of its passes of one claimed cell beside as many of another writer's: rows read ${small.walked} -> ${big.walked}, at most 2 a pass of its own, superseded ${small.superseded} and ${big.superseded}, 1 each`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/fields/log.yaml, Slice, Wedged: a backlog past what one fold takes folds in links
   * that grow with its logarithm, and the one record no fold passes is the one refused
   * ({@link Replay.narrowed}), as is one that merges a list past what Convex puts in an array
   * ({@link Replay.overlong}). */
  static async narrowed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    for (const [n, most, poison] of [
      [100, 1000, undefined],
      [100, 30, undefined],
      [100, 30, 37],
      [100, 1000, 99],
      [1, 1000, 0],
    ] as const) {
      const { failure, settles, refused } = await new Replay(SEED).narrowed(n, most, poison);
      const expected = poison === undefined ? [] : [poison];
      const wrong = failure !== undefined || JSON.stringify(refused) !== JSON.stringify(expected);
      if (wrong) failed += 1;
      print(
        `growth: ${wrong ? "RED " : ""}deployment ${n} logged records, ${most} a fold, ${poison === undefined ? "none refused" : `#${poison} refused by every fold`}: ${settles} settles, refused ${JSON.stringify(refused)}${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    let coded = true;
    for (const nested of [false, true])
      for (const added of [40, 60]) {
        const told = await new Replay(SEED).overlong(added, nested);
        coded &&= told.coded;
        const fits = LENGTHY + 2 * added <= LIMITS.arrayItems;
        const wants = fits ? "" : "2";
        const shows = LENGTHY + (fits ? 2 : 1) * added - 1;
        const wrong =
          told.failure !== undefined ||
          told.refused !== wants ||
          told.items !== shows ||
          told.link !== "linked";
        if (wrong) failed += 1;
        print(
          `growth: ${wrong ? "RED " : ""}deployment two devices each add ${added} items to ${nested ? "an item's list" : "a list"} of ${LENGTHY}, at most ${LIMITS.arrayItems}, and a third then drops one: refused device ${told.refused || "none"} (want ${wants || "none"}), the row shows ${told.items} (want ${shows}), ${told.link}${told.failure === undefined ? "" : `, ${told.failure.message}`}`,
        );
      }
    const listed = Replay.listed(UNCODED) !== undefined;
    if (coded === listed) failed += 1;
    if (!coded) print(`growth: ${listed ? "listed" : "RED"} deployment ${UNCODED}`);
    else if (listed)
      print(`growth: RED deployment ${UNCODED} no longer: delete its row in bench/oracle/reds/`);
    return { failed };
  }

  /** docs/spec/principles.yaml, Cost: the reads of a set's 1,000 members, each an array, that
   * cutting `cut` more in takes. */
  static #cutting(this: void, cut: number): number {
    let reads = 0;
    const members = Array.from(
      { length: 1_000 },
      (_, at) =>
        new Proxy([at], {
          get: (target, key) => {
            reads += 1;
            const read: unknown = Reflect.get(target, key);
            return read;
          },
        }),
    );
    applyCuts(
      members,
      Array.from({ length: cut }, (_, at) => ({
        kind: "member" as const,
        path: [],
        member: [1_000 + at],
        present: true,
      })),
    );
    return reads;
  }

  /** docs/spec/principles.yaml, Cost, OnePath: a push that adds members to a logged set reads no
   * more for those pushed before it that no settle folded ({@link Replay.unsettled}): 100 of them
   * against 1,000, and a member added on a snapshot before its removal, committed after it folded, stays
   * removed ({@link Replay.overtaken}). `UNSETTLED` names another size of record. */
  static async unsettled(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const added = Number(process.env.UNSETTLED ?? "100");
    const records = added === 100 ? 11 : 17;
    const { failure, answers, ranges, shows } = await new Replay(SEED).unsettled(records, added);
    const wrong = failure !== undefined || shows !== records * added;
    const grew = (ranges.at(-1) ?? 0) > (ranges[1] ?? 0);
    print(
      `growth: ${wrong || grew ? "RED " : ""}deployment ${records} records each add ${added} members to a set, none settled between: ${ranges.join()} index ranges a push, answered ${[...new Set(answers)].join(", ")}, the row shows ${shows}${failure === undefined ? "" : `, ${failure.message}`}`,
    );
    const late = await new Replay(SEED).overtaken();
    const lost = late.failure !== undefined || !late.late || late.names.join() !== "kept";
    print(
      `growth: ${lost ? "RED " : ""}deployment a member added on a snapshot before its removal, committed after it folded: ${late.late ? "stamped below the fold" : "stamped past the fold"}, the row shows ${late.names.join()}${late.failure === undefined ? "" : `, ${late.failure.message}`}`,
    );
    let jumbled = 0;
    for (const names of [
      ["b", "d", "e"],
      ["d", "b"],
      ["b", "b", "d"],
      ["d", "d", "b"],
      ["e", "b", "d", "b", "a"],
    ])
      for (const way of JUMBLED) {
        const said = await new Replay(SEED).jumbled(names, way);
        const first = [...new Set([...names, "a", "c", "z"])].filter((name) => name !== "b").sort();
        const second = [...first, "y"].sort();
        if (
          said.failure === undefined &&
          said.first.join() === first.join() &&
          said.second.join() === second.join() &&
          said.adopted === 0
        )
          continue;
        jumbled += 1;
        print(
          `growth: RED deployment a plain write left a set ${names.join()}, ${way}: the row shows ${said.first.join()} then ${said.second.join()}, not ${first.join()} then ${second.join()}, and adopts ${said.adopted}${said.failure === undefined ? "" : `, ${said.failure.message}`}`,
        );
      }
    print(
      `growth: ${jumbled > 0 ? "RED " : ""}deployment sets a plain write left, in order, out of it or repeating a member: ${jumbled} wrong`,
    );
    const small = Growth.#cutting(10);
    const big = Growth.#cutting(100);
    const walked = big > small;
    print(
      `growth: ${walked ? "RED " : ""}deployment 10 and 100 members cut into a set of 1,000: ${small} -> ${big} reads of the members it held`,
    );
    return { failed: Number(wrong || grew) + Number(lost) + jumbled + Number(walked) };
  }

  /** docs/spec/fields/log.yaml, Dead; docs/spec/principles.yaml, Cost: the settle that buries a
   * deleted text reads no more for every device that ever typed in it ({@link Replay.buried}), and
   * the row takes the next write. `BURIED` names other counts of devices: at 4,100 the settle
   * passes Convex's reads and wedges the row. Where each device typed having read the last, their
   * rows name one another, and {@link NAMED} of them pass the bytes one call reads. */
  static async buried(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const listed = Replay.listed(BURIES) !== undefined;
    let failed = 0;
    let first: number | undefined;
    let grew = false;
    for (const devices of (process.env.BURIED ?? "30,150").split(",").map(Number)) {
      const { failure, ranges, link, text } = await new Replay(SEED).buried(devices);
      first ??= ranges;
      grew ||= ranges > first;
      const wrong = failure !== undefined || link !== "linked" || text.length !== devices + 1;
      if (wrong) failed += 1;
      print(
        `growth: ${wrong ? "RED " : ""}deployment ${devices} devices typed in a text one deleted: ${ranges} index ranges a settle, the row ${link}, its text ${text.length} long${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    if (grew !== listed) {
      failed += 1;
      print(
        grew
          ? `growth: RED deployment ${BURIES}`
          : `growth: RED deployment ${BURIES} no longer: delete its row in bench/oracle/reds/`,
      );
    } else if (grew) print(`growth: listed deployment ${BURIES}`);
    const known = await new Replay(SEED).buried(Number(process.env.NAMED ?? NAMED), true);
    const wedged = known.failure !== undefined || known.link !== "linked" || known.text !== "c";
    const wedges = Replay.listed(NAMES) !== undefined;
    if (wedged !== wedges) failed += 1;
    print(
      `growth: ${wedged ? (wedges ? "listed" : "RED") : wedges ? "RED no longer: delete its row in bench/oracle/reds/, " : ""} deployment ${NAMES}, ${NAMED} devices: the row ${known.link}${known.failure === undefined ? "" : `, ${known.failure.message}`}`,
    );
    return { failed };
  }

  /** docs/spec/fields/log.yaml, Root, Dead: a writer's first record, typed into a text a pass buries,
   * keeps what it typed and what others typed since, whenever it is pushed ({@link Replay.under}). */
  static async under(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    let overwrote = false;
    for (const pushed of TYPED) {
      const { failure, link, text } = await new Replay(SEED).under(pushed);
      const after = pushed === "after";
      const kept = text.includes("b") && text.includes("c") === after;
      const right = failure === undefined && link === "linked";
      const overwrites = right && after && !text.includes("c");
      if (!right || (!overwrites && (!kept || text.length !== (after ? 2 : 1)))) failed += 1;
      overwrote ||= overwrites;
      print(
        `growth: deployment a first record typed into a text a pass buries, pushed ${pushed}: the row ${link}, its text ${text.length} long, ${text.includes("b") ? "with" : "without"} what it typed${after ? ` and ${text.includes("c") ? "with" : "without"} what was typed since` : ""}${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    for (const pushed of ["early", "after"] as const) {
      const { failure, text } = await new Replay(SEED).overtyped(pushed);
      const right = pushed === "early" ? text === "b" : text === "cb" || text === "bc";
      if (failure !== undefined || !right) failed += 1;
      print(
        `growth: ${failure === undefined && right ? "" : "RED "}deployment a first record typed into a deleted chunked text, pushed ${pushed}: its text ${text.length} long, ${JSON.stringify(text.slice(0, 8))}${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    const listed = Replay.listed(OVERWRITES) !== undefined;
    if (overwrote !== listed) failed += 1;
    if (overwrote) print(`growth: ${listed ? "listed" : "RED"} deployment ${OVERWRITES}`);
    else if (listed)
      print(`growth: RED deployment ${OVERWRITES} no longer: delete its row in bench/oracle/reds/`);
    return { failed };
  }

  /** docs/spec/fields/log.yaml, Settled: a settle refuses the first record of a writer its field's root
   * has no room for and the row takes every other write, and takes it where the root has the room
   * ({@link Replay.filled}). */
  static async filled(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    let wedged = false;
    for (const room of [1_000, 10]) {
      const { failure, link, text, refused } = await new Replay(SEED).filled(room);
      const holds = room === 1_000;
      const wrong =
        failure !== undefined ||
        link !== "linked" ||
        refused !== (holds ? "" : "0") ||
        !(holds ? ["a", "b", "c"] : ["a", "c"]).every((typed) => text.includes(typed)) ||
        text.length !== (holds ? 3 : 2);
      const wedges = wrong && !holds && link.startsWith("wedged");
      if (wrong && !wedges) failed += 1;
      wedged ||= wedges;
      print(
        `growth: deployment a writer's first record in a field whose root has ${room} bytes left: the row ${link}, its text "${text}", refused ${refused || "none"}${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    const listed = Replay.listed(FILLED) !== undefined;
    if (wedged !== listed) failed += 1;
    if (wedged) print(`growth: ${listed ? "listed" : "RED"} deployment ${FILLED}`);
    else if (listed)
      print(`growth: RED deployment ${FILLED} no longer: delete its row in bench/oracle/reds/`);
    return { failed };
  }

  /** docs/spec/sync/peers.yaml, Indexed; docs/spec/principles.yaml, Cost: a device that deletes a
   * text, or types over what others typed in it, reads no more names for each of them
   * ({@link Replay.typed}). `TYPED` names other counts of devices. */
  static async typed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    let failed = 0;
    for (const [did, write] of [
      ["deletes it", () => ""],
      ["types over each", (text: string, typed: string) => text.replaceAll(typed, "c")],
    ] as const) {
      let first: number | undefined;
      for (const devices of (process.env.TYPED ?? "10,50").split(",").map(Number)) {
        const { failure, names, ranges, text, want } = await new Replay(SEED).typed(devices, write);
        first ??= names;
        const red = failure !== undefined || names > first || text !== want;
        if (red) failed += 1;
        print(
          `growth: ${red ? "RED " : ""}deployment ${devices} devices typed in a text, another ${did}: ${names} names of ${ranges} index ranges read, its text ${text === want ? "as written" : `${text.length} long, not ${want.length}`}${failure === undefined ? "" : `, ${failure.message}`}`,
        );
      }
    }
    return { failed };
  }

  /** docs/spec/principles.yaml, Cost: a device that types in one item's text reads no more for the
   * items beside it ({@link Replay.itemized}). `ITEMIZED` names other counts of items. */
  static async itemized(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const listed = Replay.listed(ITEMIZES) !== undefined;
    let failed = 0;
    let first: number | undefined;
    let grew = false;
    for (const items of (process.env.ITEMIZED ?? "10,40").split(",").map(Number)) {
      const { failure, ranges } = await new Replay(SEED).itemized(items);
      first ??= ranges;
      grew ||= ranges > first;
      if (failure !== undefined) failed += 1;
      print(
        `growth: ${failure === undefined ? "" : "RED "}deployment one of ${items} items' texts typed in: ${ranges} index ranges a push${failure === undefined ? "" : `, ${failure.message}`}`,
      );
    }
    if (grew !== listed) failed += 1;
    if (grew || listed)
      print(
        `growth: ${grew ? (listed ? "listed" : "RED") : "RED no longer: delete its row in bench/oracle/reds/,"} deployment ${ITEMIZES}`,
      );
    return { failed };
  }
  /** docs/spec/fields/log.yaml, Adopted: a list or tree a plain mutation left with ids its field
   * does not hold still takes every write ({@link Replay.unowned}). */
  static async unowned(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { failures, wrong } = await new Replay(SEED).unowned();
    let failed = failures.length;
    for (const { message } of failures) print(`growth: RED deployment unowned: ${message}`);
    for (const way of [
      "hosted",
      "reordered",
      "written",
      "returned",
      "after",
      "before",
      "wedged",
      "late",
    ] as const) {
      const listed = Replay.listed(UNOWNED[way]) !== undefined;
      const lines = wrong.get(way) ?? [];
      for (const line of lines)
        print(`growth: ${listed ? "listed" : "RED"} deployment ${UNOWNED[way]}: ${line}`);
      if (listed && lines.length === 0)
        print(`growth: RED deployment delete the row "${UNOWNED[way]}" in bench/oracle/reds/`);
      if (listed !== lines.length > 0) failed += 1;
    }
    return { failed };
  }

  /** docs/spec/fields/log.yaml, Listed: a logged list's settle after 100 and 1,000 settles, each of
   * which may mark a seed and drop an older one ({@link Replay.respaced}), walks the dead index
   * entries of none of the marks those settles dropped. */
  static async respaced(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const [small, big] = [
      await new Replay(SEED).respaced(100),
      await new Replay(SEED).respaced(1000),
    ];
    const failure = small.failure ?? big.failure;
    const red = failure !== undefined || big.walked > 2 * small.walked + SLACK;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} a logged list's settle after 100 -> 1000 settles: dead seed-mark entries it walked ${small.walked} -> ${big.walked}, marks left ${small.marks} -> ${big.marks}${failure === undefined ? "" : `; ${failure.check}: ${failure.message}`}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/mutations/admission.yaml, Amended: as a writer's acked moves past 100 and 1,000
   * amended counters one at a time, each retire deletes the amend it reaches and walks none of the
   * amends the retires before it deleted; a fold's amend at or below the admission row's bound
   * files nothing, one above `acked` stays. */
  static async amended(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const writer = ReplicaName.held("c3".repeat(16)).writer.hex;
    const walked = async (amends: number): Promise<{ most: number; left: number }> => {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          writer,
          clock: 0,
          acked: -1,
          collection: "idle",
          ...Skips.WIDEST,
        });
        for (let counter = 0; counter < amends; counter += 1)
          await ctx.db.insert("amends", {
            writer,
            counter,
            kind: "flipped",
            code: "EMBEDDED_REJECTED",
          });
      });
      store.unlimited = false;
      store.tombs = new Map();
      let most = 0;
      for (let acked = 0; acked < amends; acked += 1) {
        const before = store.counted.dead;
        await store.write(async (ctx) => {
          const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
            ctx.db,
            writer,
          ]);
          if (row === null) throw new TypeError("the writer's admission row is gone");
          const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
            Receipts.open,
            undefined,
            [ctx.db, writer],
          );
          const { bounds } = await receipts.retire(-1, acked, row, row.amendable);
          await ctx.db.patch("admissions", row._id, { acked, ...bounds });
        });
        most = Math.max(most, store.counted.dead - before);
      }
      const left = await store.write(async (ctx) => {
        const filing: Amends = Reflect.construct(Amends, [ctx.db]);
        await filing.file({ writer, counter: 0, kind: "flipped", code: "EMBEDDED_REJECTED" });
        await filing.file({ writer, counter: amends, kind: "flipped", code: "EMBEDDED_REJECTED" });
        return (await ctx.db.query("amends").collect()).length - 1;
      });
      return { most, left };
    };
    const [small, big] = [await walked(100), await walked(1000)];
    let red = big.most > 2 * small.most + SLACK || small.left !== 0 || big.left !== 0;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} retires as acked passes 100 -> 1000 amended counters: the most dead amends one retire walked ${small.most} -> ${big.most}, amends left past the live one ${small.left} -> ${big.left}`,
    );
    // A collection step paused at an amend, then settles that retire past it, then the step
    // resuming: it seeks from the later of its own place and the row's bound.
    const store = new Versions();
    store.tombs = new Map();
    const paused = await store.write(async (ctx) => {
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        clock: 0,
        acked: 2,
        collection: "started",
        retiredAmends: { kind: "above", counter: 2 },
      });
      let at = 0;
      for (let counter = 0; counter <= 11; counter += 1) {
        const id = await ctx.db.insert("amends", {
          writer,
          counter,
          kind: "flipped",
          code: "EMBEDDED_REJECTED",
        });
        if (counter <= 2) {
          const doc = await ctx.db.get(id);
          at = typeof doc?._creationTime === "number" ? doc._creationTime : at;
          await ctx.db.delete(id);
        }
      }
      return at;
    });
    const admission = async (db: Ctx["db"]): Promise<Doc<"admissions">> => {
      const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
        db,
        writer,
      ]);
      if (row === null) throw new TypeError("the writer's admission row is gone");
      return row;
    };
    for (let acked = 3; acked <= 9; acked += 1)
      await store.write(async (ctx) => {
        const row = await admission(ctx.db);
        const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        const { bounds } = await receipts.retire(-1, acked, row, row.amendable);
        await ctx.db.patch("admissions", row._id, { acked, ...bounds });
      });
    let dead = 0;
    const survivors = await store.write(async (ctx) => {
      const before = store.counted.dead;
      const row = await admission(ctx.db);
      const resumed: Collection = {
        kind: "amends",
        after: -1,
        covered: -1,
        past: { counter: 2, at: paused },
      };
      await Reflect.apply(Receipts.collect, undefined, [
        ctx,
        writer,
        resumed,
        10,
        row.retiredForwards,
        row.retiredAmends,
      ]);
      dead = store.counted.dead - before;
      return (await ctx.db.query("amends").collect()).map((doc) => doc.counter);
    });
    const resumedRed = dead > 0 || survivors.join(",") !== "11";
    red ||= resumedRed;
    print(
      `growth: ${resumedRed ? "RED deployment" : "deployment"} a collection step paused at amend 2 resumes once settles retired through 9: dead amends it walked ${dead}, amends left ${survivors.join(",")} (11 alone)`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/mutations/admission.yaml, Retired; docs/spec/storage/outbox.md, Twice: a collection
   * step paused in a writer's forwards or receipt pages resumes after the later of its own place
   * and the bound settles moved past it since, and a settle after a step resumes past what the step
   * deleted, so neither walks the index entries the other's deletes left. */
  static async resumed(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const step: unknown = Reflect.get(retireStep, "_handler");
    if (typeof step !== "function") throw new TypeError("steps:retire registers no handler");
    const writer = ReplicaName.held("e6".repeat(16)).writer.hex;
    const receipt = (counter: number): Receipt => ({
      counter,
      at: 1n,
      seed: new ArrayBuffer(32),
      outcome: "merge",
      effects: { inserts: "", schedules: [], uploads: [], revisions: [] },
    });
    const admission = async (db: Ctx["db"]): Promise<Doc<"admissions">> => {
      const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
        db,
        writer,
      ]);
      if (row === null) throw new TypeError("the writer's admission row is gone");
      return row;
    };
    const settle = (store: Versions, acked: number): Promise<void> =>
      store.write(async (ctx) => {
        const row = await admission(ctx.db);
        const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        const retired = row.retiredThrough ?? -1;
        const { through, bounds } = await receipts.retire(retired, acked, row, row.amendable);
        await ctx.db.patch("admissions", row._id, {
          acked,
          ...(through > retired ? { retiredThrough: through } : {}),
          ...bounds,
        });
      });
    const stepped = async (
      store: Versions,
      at: Collection,
    ): Promise<{ dead: number; ranges: number }> => {
      const [dead, ranges] = [store.counted.dead, store.counted.ranges];
      await store.write(async (ctx) => {
        const scheduler = { runAfter: (): Promise<null> => Promise.resolve(null) };
        await Reflect.apply(step, undefined, [
          { ...ctx, scheduler },
          { writer, at },
        ]);
      });
      return { dead: store.counted.dead - dead, ranges: store.counted.ranges - ranges };
    };
    const left = (store: Versions): Promise<string> =>
      store.write(async (ctx) =>
        (await ctx.db.query("receipts").collect())
          .map((doc) => ("ready" in doc ? `f${String(doc.ready)}` : `p${String(doc.through)}`))
          .join(","),
      );
    const lines: string[] = [];
    let red = false;
    // Forwards at readies 0..11, a step paused past ready 2, settles retiring 3..9 since.
    {
      const store = new Versions();
      store.tombs = new Map();
      const paused = await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          ...Skips.WIDEST,
          writer,
          clock: 0,
          acked: 2,
          readyThrough: 12,
          collection: "started",
          retiredForwards: { kind: "above", ready: 2 },
        });
        let at = 0;
        for (let ready = 0; ready <= 11; ready += 1) {
          const id = await ctx.db.insert("receipts", {
            writer,
            ready,
            forwarded: `f${ready}`,
            part: 0,
            text: "x",
          });
          const doc = await ctx.db.get(id);
          if (ready <= 2 && doc !== null) {
            at = doc._creationTime;
            await ctx.db.delete(id);
          }
        }
        return at;
      });
      for (let acked = 3; acked <= 9; acked += 1) await settle(store, acked);
      const walked = await stepped(store, {
        kind: "forwards",
        after: -1,
        past: { ready: 2, at: paused },
      });
      const rows = await left(store);
      red ||= walked.dead > 0 || rows !== "f10,f11";
      lines.push(
        `forwards paused at ready 2 after settles retired through 9: ${walked.dead} dead entries over ${walked.ranges} ranges, left ${rows} (f10,f11)`,
      );
    }
    // Receipt pages through 0..11, a step paused past page 1, settles retiring 2..8 since.
    {
      const store = new Versions();
      store.tombs = new Map();
      const paused = await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          ...Skips.WIDEST,
          writer,
          clock: 0,
          acked: 2,
          collection: "started",
          retiredThrough: 1,
        });
        let at = 0;
        for (let through = 0; through <= 11; through += 1) {
          const id = await ctx.db.insert("receipts", {
            writer,
            from: through,
            through,
            entries: [receipt(through)],
          });
          const doc = await ctx.db.get(id);
          if (through <= 1 && doc !== null) {
            at = doc._creationTime;
            await ctx.db.delete(id);
          }
        }
        return at;
      });
      for (let acked = 3; acked <= 9; acked += 1) await settle(store, acked);
      const walked = await stepped(store, {
        kind: "receipts",
        after: -1,
        covered: { ready: -1, counter: -1 },
        past: { through: 1, from: 1, at: paused },
      });
      const rows = await left(store);
      red ||= walked.dead > 0 || rows !== "p10,p11";
      lines.push(
        `pages paused at through 1 after settles retired through 8: ${walked.dead} dead entries over ${walked.ranges} ranges, left ${rows} (p10,p11)`,
      );
    }
    // A step deleting pages through 9, then a settle at 10.
    {
      const store = new Versions();
      await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          writer,
          clock: 0,
          acked: 9,
          collection: "started",
          ...Skips.WIDEST,
        });
        for (let through = 0; through <= 11; through += 1)
          await ctx.db.insert("receipts", {
            writer,
            from: through,
            through,
            entries: [receipt(through)],
          });
      });
      store.tombs = new Map();
      await stepped(store, {
        kind: "receipts",
        after: -1,
        covered: { ready: -1, counter: -1 },
      });
      const dead = store.counted.dead;
      await settle(store, 10);
      const walked = store.counted.dead - dead;
      const rows = await left(store);
      red ||= walked > 0 || rows !== "p11";
      lines.push(
        `a settle at 10 after a step deleted pages through 9: ${walked} dead entries, left ${rows} (p11)`,
      );
    }
    print(`growth: ${red ? "RED deployment" : "deployment"} resumed: ${lines.join("; ")}`);
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/mutations/admission.yaml, Retired, Amended: a settle whose `acked` passes none of
   * its writer's forwards and receipt pages walks no range of them, nor of its amends while `acked`
   * stands; one whose `acked` moves walks the amends it newly covers and no more; and once `acked`
   * passes each, it goes, a page or forward filed after the writer held none too. */
  static async idled(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const writer = ReplicaName.held("c4".repeat(16)).writer.hex;
    const store = new Versions();
    const receipt: Receipt = {
      counter: 5,
      at: 1n,
      seed: new ArrayBuffer(32),
      outcome: "merge",
      effects: { inserts: "", schedules: [], uploads: [], revisions: [] },
    };
    await store.write(async (ctx) => {
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        clock: 0,
        acked: 0,
        readyThrough: 6,
        collection: "idle",
      });
      await ctx.db.insert("receipts", { writer, ready: 5, forwarded: "call", part: 0, text: "x" });
      await ctx.db.insert("receipts", { writer, from: 5, through: 5, entries: [receipt] });
      await ctx.db.insert("amends", {
        writer,
        counter: 5,
        kind: "flipped",
        code: "EMBEDDED_REJECTED",
      });
    });
    const settle = (acked: number): Promise<number> =>
      store.write(async (ctx) => {
        const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          ctx.db,
          writer,
        ]);
        if (row === null) throw new TypeError("the writer's admission row is gone");
        const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        const before = store.counted.ranges;
        const { through, bounds } = await receipts.retire(
          row.retiredThrough ?? -1,
          acked,
          row,
          row.amendable,
        );
        const ranges = store.counted.ranges - before;
        await ctx.db.patch("admissions", row._id, { acked, retiredThrough: through, ...bounds });
        return ranges;
      });
    await settle(0);
    let stood = 0;
    for (let at = 0; at < 5; at += 1) stood = Math.max(stood, await settle(0));
    let moved = 0;
    for (let acked = 1; acked < 5; acked += 1) moved = Math.max(moved, await settle(acked));
    for (let at = 0; at < 3; at += 1) await settle(5);
    for (let at = 0; at < 2; at += 1) await settle(6);
    const late = async (
      { ready, passed }: { ready: number; passed: number },
      filing: (ctx: Ctx, row: Doc<"admissions">) => Promise<void>,
    ) => {
      await store.write(async (ctx) => {
        const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          ctx.db,
          writer,
        ]);
        if (row === null) throw new TypeError("the writer's admission row is gone");
        await ctx.db.patch("admissions", row._id, { readyThrough: ready });
        await filing(ctx, { ...row, readyThrough: ready });
      });
      for (let at = 0; at < 2; at += 1) await settle(passed);
      return await store.write(
        async (ctx) =>
          (await ctx.db.query("receipts").collect()).length +
          (await ctx.db.query("amends").collect()).length,
      );
    };
    const paged = await late({ ready: 9, passed: 9 }, async (ctx) => {
      const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [ctx.db, writer],
      );
      for (const counter of [7, 8, 9]) receipts.file({ ...receipt, counter });
      await receipts.kept(row);
    });
    // docs/spec/storage/outbox.md, Twice: a forward is filed at the counter after `readyThrough`.
    const forwarded = await late({ ready: 10, passed: 11 }, async (ctx, row) => {
      await Reflect.apply(Receipts.keep, undefined, [
        ctx.db,
        row,
        { writer, forwarded: "late" },
        { value: 1 },
      ]);
    });
    const left = paged + forwarded;
    // A slot fitted to the row within a few bytes, as its oldest receipt pages and as a forward
    // lowers `retireAt` from none, leaves the row within Convex's document limit.
    const near = async (lowering: "paged" | "forwarded"): Promise<number> => {
      const tight = new Versions();
      const fitted = (inserts: number, counter: number): Receipt => ({
        ...receipt,
        counter,
        effects: { inserts: "i".repeat(inserts), schedules: [], uploads: [], revisions: [] },
      });
      return await tight.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          ...Skips.WIDEST,
          writer,
          clock: 0,
          acked: 4,
          readyThrough: 7,
          collection: "idle",
          retireAt: { kind: "none" },
          ...(lowering === "paged" ? { slot: [fitted(0, 5)] } : {}),
        });
        const read: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          ctx.db,
          writer,
        ]);
        if (read === null) throw new TypeError("the admission row is gone");
        const base = DocumentSize.measure(
          { ...read, slot: [fitted(0, 6), fitted(0, 7)] },
          LIMITS.longestId,
        );
        const big = fitted(LIMITS.documentBytes - 5 - base, 6);
        try {
          const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
            Receipts.open,
            undefined,
            [ctx.db, writer],
          );
          receipts.file(big);
          receipts.file(fitted(0, 7));
          await receipts.kept(row);
          if (lowering === "forwarded")
            await Reflect.apply(Receipts.keep, undefined, [
              ctx.db,
              await Reflect.apply(Replicas.row, undefined, [ctx.db, writer]),
              { writer, forwarded: "near" },
              { value: 1 },
            ]);
        } catch {
          return -1;
        }
        const after: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          ctx.db,
          writer,
        ]);
        return after === null ? -1 : DocumentSize.measure(after, LIMITS.longestId);
      });
    };
    const nearPaged = await near("paged");
    const nearForwarded = await near("forwarded");
    // A slot fitted to the widest bounds, then a collection step's held retiredForwards grown into
    // that reserve, then a forward lowering retireAt from none.
    const nearHeld = await new Versions().write(async (ctx) => {
      const fitted = (inserts: number, counter: number): Receipt => ({
        ...receipt,
        counter,
        effects: { inserts: "i".repeat(inserts), schedules: [], uploads: [], revisions: [] },
      });
      const row = async (): Promise<Doc<"admissions">> => {
        const read: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          ctx.db,
          writer,
        ]);
        if (read === null) throw new TypeError("the admission row is gone");
        return read;
      };
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        clock: 0,
        acked: 4,
        readyThrough: 7,
        collection: "idle",
        retireAt: { kind: "none" },
      });
      const widest = {
        retireAt: { kind: "at" as const, counter: Number.MAX_SAFE_INTEGER },
        retiredAmends: {
          kind: "past" as const,
          counter: Number.MAX_SAFE_INTEGER,
          at: Number.MAX_SAFE_INTEGER,
        },
        retiredForwards: {
          kind: "past" as const,
          past: { ready: Number.MAX_SAFE_INTEGER, at: Number.MAX_SAFE_INTEGER },
        },
      };
      const base = DocumentSize.measure(
        { ...(await row()), ...widest, slot: [fitted(0, 6), fitted(0, 7)] },
        LIMITS.longestId,
      );
      try {
        const opened: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        opened.receipts.file(fitted(LIMITS.documentBytes - 5 - base, 6));
        opened.receipts.file(fitted(0, 7));
        await opened.receipts.kept(opened.row);
        const grown: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        await grown.receipts.kept(grown.row, { retiredForwards: widest.retiredForwards });
        await Reflect.apply(Receipts.keep, undefined, [
          ctx.db,
          await row(),
          { writer, forwarded: "near" },
          { value: 1 },
        ]);
      } catch {
        return -1;
      }
      return DocumentSize.measure(await row(), LIMITS.longestId);
    });
    // A forwarded call whose mutation id fills its own receipt row, retired with a second forward
    // owed at its `ready`, so the admission row bookmarks it.
    const nearNamed = await new Versions().write(async (ctx) => {
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        clock: 0,
        acked: -1,
        readyThrough: 0,
        collection: "idle",
      });
      const key = (forwarded: string) => ({ writer, ready: 0, forwarded, part: 0, text: "x" });
      const id = "m".repeat(
        LIMITS.documentBytes - 1 - DocumentSize.measure(key(""), LIMITS.longestId),
      );
      await ctx.db.insert("receipts", key(id));
      await ctx.db.insert("receipts", key("short"));
      try {
        const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        if (row === null) return -1;
        const { through, bounds } = await receipts.retire(-1, 0, row, row.amendable);
        await receipts.kept(row, { acked: 0, retiredThrough: through, ...bounds });
      } catch {
        return -1;
      }
      const after: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
        ctx.db,
        writer,
      ]);
      return after === null ? -1 : DocumentSize.measure(after, LIMITS.longestId);
    });
    const overgrown = [nearPaged, nearForwarded, nearHeld, nearNamed].some(
      (bytes) => bytes < 0 || bytes > LIMITS.documentBytes,
    );
    print(
      `growth: ${overgrown ? "RED deployment" : "deployment"} a slot fitted 5 B short of the row's limit as retireAt is lowered from none: admission row ${nearPaged} B as its oldest receipt pages, ${nearForwarded} B as a forward is kept, ${nearHeld} B as a held retiredForwards grows into the reserve and a forward is kept, ${nearNamed} B bookmarking a forward whose mutation id fills its receipt row, of ${LIMITS.documentBytes}`,
    );
    const red = stood > 0 || moved > 1 || left > 0 || overgrown;
    print(
      `growth: ${red ? "RED deployment" : "deployment"} settles whose acked passes none of a writer's forward, amend and receipt page: the most ranges one retire walked ${stood} as acked stood, ${moved} as it moved, rows left once acked passes them ${left}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/mutations/admission.yaml, Slot, Amended: a writer's slot is empty once a seal or a
   * retirement's step ends it, so no resend finds its receipt there; a fold's amend of a sealed or
   * retired writer files nothing; a fold's amends of a live writer read none of its slot; and a
   * resend's answer from a receipt with `n` and `10n` refused
   * fields copies them a field, not a field an amend */
  static async receipted(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ failed: number }> {
    const replica = "c2".repeat(16);
    const writer = ReplicaName.held(replica).writer.hex;
    const root = "r".repeat(64);
    const receipt: Receipt = {
      counter: 0,
      at: 1n,
      seed: new ArrayBuffer(32),
      outcome: "merge",
      effects: { inserts: "", schedules: [], uploads: [], revisions: [] },
    };
    const admitted = (db: Ctx["db"]): Promise<unknown> =>
      db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        root,
        readyThrough: 0,
        clock: 0,
        collection: "idle",
        slot: [receipt],
      });
    const opened = async (db: Ctx["db"]) => {
      const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [db, writer],
      );
      return { slot: row?.slot?.length ?? 0, found: await receipts.find(0, -1) };
    };
    const amends = async (ctx: Ctx): Promise<number> => {
      const fold: Amends = Reflect.construct(Amends, [ctx.db]);
      await fold.file({ writer, counter: 0, kind: "flipped", code: "EMBEDDED_REJECTED" });
      await fold.file({ writer, counter: 1, kind: "flipped", code: "EMBEDDED_INADMISSIBLE" });
      return (await ctx.db.query("amends").collect()).length;
    };
    const scheduler = { runAfter: async () => undefined };
    let failed = 0;
    for (const end of ["seal", "retire"] as const) {
      const store = new Versions();
      const left = await store.write(async (ctx) => {
        await admitted(ctx.db);
        if (end === "seal")
          await Reflect.apply(Replicas.seal, undefined, [
            { db: ctx.db, scheduler },
            { root, retired: [replica] },
          ]);
        else {
          await ctx.db.insert("retired", { writer });
          await Reflect.apply(Replicas.retire, undefined, [ctx.db, writer]);
          await Reflect.construct(Retirement, [ctx]).step(writer, replica, { kind: "claimed" });
        }
        return { ...(await opened(ctx.db)), amends: await amends(ctx) };
      });
      const red = left.slot > 0 || left.found !== null || left.amends > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a writer's ${end}: slot ${left.slot}, resend of counter 0 ${left.found === null ? "none" : left.found.outcome}, late amends filed ${left.amends}`,
      );
    }
    const grown = await new Versions().write(async (ctx) => {
      const big = (counter: number): Receipt => ({
        ...receipt,
        counter,
        effects: { inserts: "i".repeat(GROWN), schedules: [], uploads: [], revisions: [] },
      });
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        root,
        readyThrough: 1,
        clock: 0,
        collection: "idle",
        slot: [big(0), big(1)],
      });
      const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [ctx.db, writer],
      );
      try {
        await receipts.hold([{ counter: 1, held: { each: "x".repeat(GROWN) } }]);
        await receipts.kept(row);
      } catch (error) {
        return { bytes: -1, found: 0, error: String(error) };
      }
      const reopened: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [ctx.db, writer],
      );
      const found = [await reopened.receipts.find(0, -1), await reopened.receipts.find(1, -1)];
      return {
        bytes: reopened.row === null ? -1 : DocumentSize.measure(reopened.row, LIMITS.longestId),
        found: found.filter((each) => each !== null).length,
        error: "",
      };
    });
    const overgrown = grown.bytes < 0 || grown.bytes > LIMITS.documentBytes || grown.found !== 2;
    if (overgrown) failed += 1;
    print(
      `growth: ${overgrown ? "RED deployment" : "deployment"} a slot receipt a verdict grows past the row: admission row ${grown.bytes} B of ${LIMITS.documentBytes}, receipts found ${grown.found} of 2${grown.error === "" ? "" : `, ${grown.error.slice(0, 120)}`}`,
    );
    const unacked = async (n: number): Promise<number> => {
      const store = new Versions();
      await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          writer,
          root,
          clock: 0,
          collection: "idle",
          ...Skips.WIDEST,
        });
      });
      let written = 0;
      for (let counter = 0; counter < n; counter += 1)
        written += await store.write(async (ctx) => {
          const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
            Receipts.open,
            undefined,
            [ctx.db, writer],
          );
          receipts.file({ ...receipt, counter });
          await receipts.kept(row);
          const { row: after }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
            Receipts.open,
            undefined,
            [ctx.db, writer],
          );
          return after?.slot?.length ?? 0;
        });
      return written;
    };
    const slotting = new Judged(
      [[await unacked(UNACKED), UNACKED]],
      [[await unacked(10 * UNACKED), 10 * UNACKED]],
    );
    if (slotting.red) {
      failed += 1;
      found({
        side: "deployment",
        kind: "list",
        axis: "records",
        op: "slot kept",
        counter: "entries",
        small: slotting.small,
        big: slotting.big,
        growth: slotting.growth,
        units: slotting.units,
        seed: 0,
      });
    }
    print(
      `growth: ${slotting.red ? "RED deployment" : "deployment"} a writer's slot over ${UNACKED} -> ${10 * UNACKED} unacknowledged pushes: entries written ${slotting.small} -> ${slotting.big}, ${slotting.growth.toFixed(2)}x a push`,
    );
    /** docs/spec/runtime/limits/documents.yaml, Document: a row's bytes at the longest id. */
    const sized = (row: Record<string, unknown> | null): number => {
      if (row === null) return -1;
      const { _id, _creationTime, ...value } = row;
      return DocumentSize.measure(value, LIMITS.longestId);
    };
    const paged = await new Versions().write(async (ctx) => {
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        root,
        readyThrough: 0,
        clock: 0,
        collection: "idle",
        slot: [
          {
            ...receipt,
            effects: { inserts: "i".repeat(PAGED), schedules: [], uploads: [], revisions: [] },
          },
        ],
      });
      const { receipts, row }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [ctx.db, writer],
      );
      await receipts.hold([{ counter: 0, held: { each: "x".repeat(GROWN) } }]);
      await receipts.kept(row);
      const pages = await ctx.db.query("receipts").collect();
      const reopened: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
        Receipts.open,
        undefined,
        [ctx.db, writer],
      );
      const answered = await reopened.receipts.find(0, -1);
      return {
        most: Math.max(0, ...pages.map(sized)),
        pages: pages.length,
        found: answered === null ? 0 : 1,
      };
    });
    const overpaged = paged.most > LIMITS.documentBytes || paged.pages < 2 || paged.found !== 1;
    if (overpaged) failed += 1;
    print(
      `growth: ${overpaged ? "RED deployment" : "deployment"} a ${PAGED} B receipt a verdict grows by ${GROWN} B into pages: largest page ${paged.most} B of ${LIMITS.documentBytes} in ${paged.pages}, receipt found ${paged.found} of 1`,
    );
    const fitted = await new Versions().write(async (ctx) => {
      const exact = (pad: number) => ({
        ...Skips.WIDEST,
        writer,
        root,
        readyThrough: 0,
        clock: 0,
        collection: "idle" as const,
        slot: [
          {
            ...receipt,
            effects: { inserts: "i".repeat(pad), schedules: [], uploads: [], revisions: [] },
          },
        ],
      });
      const id = await ctx.db.insert("admissions", exact(0));
      await ctx.db.patch(id, {
        slot: exact(LIMITS.documentBytes - sized(await ctx.db.get(id))).slot,
      });
      const fit = sized(await ctx.db.get(id));
      await ctx.db.insert("retired", { writer });
      await Reflect.apply(Replicas.retire, undefined, [ctx.db, writer]);
      return { fit, retired: sized(await ctx.db.get(id)) };
    });
    const overfit = fitted.fit !== LIMITS.documentBytes || fitted.retired > LIMITS.documentBytes;
    if (overfit) failed += 1;
    print(
      `growth: ${overfit ? "RED deployment" : "deployment"} a writer retired with an exact-fit slot of ${fitted.fit} B: admission row ${fitted.retired} B of ${LIMITS.documentBytes}`,
    );
    const reopened = async (db: Ctx["db"]): Promise<Awaited<ReturnType<typeof Receipts.open>>> =>
      await Reflect.apply(Receipts.open, undefined, [db, writer]);
    const retiring = new Versions();
    await retiring.write(async (ctx) => {
      await ctx.db.insert("admissions", {
        writer,
        root,
        clock: 0,
        collection: "idle",
        ...Skips.WIDEST,
      });
    });
    for (let counter = 0; counter < 10; counter += 1)
      await retiring.write(async (ctx) => {
        const { receipts, row } = await reopened(ctx.db);
        receipts.file({ ...receipt, counter });
        await receipts.kept(row);
        if (row !== null) await ctx.db.patch(row._id, { readyThrough: counter });
      });
    const resent = await retiring.write(async (ctx) => {
      await ctx.db.insert("retired", { writer });
      await Reflect.apply(Replicas.retire, undefined, [ctx.db, writer]);
      const { receipts, row } = await reopened(ctx.db);
      const paged = (await ctx.db.query("receipts").collect()).length;
      let answered = 0;
      for (let counter = 0; counter <= (row?.readyThrough ?? -1); counter += 1)
        if ((await receipts.find(counter, row?.acked)) !== null) answered += 1;
      return { paged, answered, acked: row?.acked ?? -1, through: row?.readyThrough ?? -1 };
    });
    const unretired = resent.paged === 0 || resent.answered > 0 || resent.acked < resent.through;
    if (unretired) failed += 1;
    print(
      `growth: ${unretired ? "RED deployment" : "deployment"} a writer retired over ${resent.paged} receipt pages, before its first release step: resends answered from a receipt ${resent.answered}, acked ${resent.acked} of ready ${resent.through}`,
    );
    const collecting = new Versions();
    await collecting.write(async (ctx) => {
      await ctx.db.insert("admissions", {
        ...Skips.WIDEST,
        writer,
        root,
        readyThrough: 0,
        clock: 0,
        collection: "idle",
        slot: [
          {
            ...receipt,
            effects: { inserts: "i".repeat(PAGED), schedules: [], uploads: [], revisions: [] },
          },
        ],
      });
      const { receipts, row } = await reopened(ctx.db);
      await receipts.hold([{ counter: 0, held: { each: "x".repeat(GROWN) } }]);
      await receipts.kept(row);
      if (row !== null) await ctx.db.patch(row._id, { acked: 0 });
    });
    const parts = (await collecting.write(async (ctx) => await ctx.db.query("receipts").collect()))
      .length;
    const stopped = await collecting.write(async (ctx) => {
      const reserve = Budget.plus(Budget.STEP, Budget.LINE).documentsWritten ?? 0;
      while (LIMITS.documentsWritten - ctx.used.documentsWritten > reserve)
        await ctx.db.insert("amends", { writer: "other", counter: 0, kind: "refused", field: "f" });
      const step: unknown = await Reflect.apply(Receipts.collect, undefined, [
        ctx,
        writer,
        { kind: "forwards", after: -1 },
        0,
      ]);
      return step;
    });
    const next = stopped;
    if (next !== undefined)
      await collecting.write(
        async (ctx): Promise<unknown> =>
          await Reflect.apply(Receipts.collect, undefined, [ctx, writer, next, 0]),
      );
    const left = (await collecting.write(async (ctx) => await ctx.db.query("receipts").collect()))
      .length;
    const skipped = parts < 2 || stopped === undefined || left > 0;
    if (skipped) failed += 1;
    print(
      `growth: ${skipped ? "RED deployment" : "deployment"} a sealed writer's receipt of ${parts} parts, collection stopped after its first: parts left after the next step ${left}`,
    );
    const filed = async (n: number, bytes: number): Promise<number> => {
      const store = new Versions();
      return await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          ...Skips.WIDEST,
          writer,
          root,
          readyThrough: n,
          clock: 0,
          collection: "idle",
          slot: [{ ...receipt, effects: { ...receipt.effects, inserts: "i".repeat(bytes) } }],
        });
        const fold: Amends = Reflect.construct(Amends, [ctx.db]);
        const before = ctx.used.bytesRead;
        for (let counter = 0; counter < n; counter += 1)
          await fold.file({ writer, counter, kind: "flipped", code: "EMBEDDED_REJECTED" });
        const read = ctx.used.bytesRead - before;
        if ((await ctx.db.query("amends").collect()).length !== n)
          throw new TypeError(`a fold filed fewer than its ${n} amends`);
        return read;
      });
    };
    const filing = new Judged(
      [[await filed(AMENDS, SLOTTED), AMENDS]],
      [[await filed(10 * AMENDS, 10 * SLOTTED), 10 * AMENDS]],
    );
    if (filing.red) {
      failed += 1;
      found({
        side: "deployment",
        kind: "list",
        axis: "fields",
        op: "amend filed",
        counter: "bytesRead",
        small: filing.small,
        big: filing.big,
        growth: filing.growth,
        units: filing.units,
        seed: 0,
      });
    }
    print(
      `growth: ${filing.red ? "RED deployment" : "deployment"} a fold's amends ${AMENDS} -> ${10 * AMENDS} beside a live slot of ${SLOTTED} -> ${10 * SLOTTED} B: read ${filing.small} -> ${filing.big} B, ${filing.growth.toFixed(2)}x an amend`,
    );
    // docs/spec/mutations/admission.yaml, Retired; docs/spec/sync/retention.yaml, Retired: a
    // collection or release step resumes where the last stopped, so what one step walks, the
    // documents it reads and the dead index entries it steps past, is its own budget's.
    const resumed = async (
      rows: number,
      step: (ctx: Ctx, at: unknown) => Promise<unknown>,
    ): Promise<{ most: number; steps: number; left: number }> => {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        for (let at = 0; at < rows; at += 1)
          await ctx.db.insert("receipts", {
            writer,
            ready: 0,
            forwarded: `call ${at}`,
            part: 0,
            text: "x".repeat(STEPPED),
          });
      });
      store.unlimited = false;
      store.tombs = new Map();
      let at: unknown = undefined;
      let most = 0;
      for (let steps = 1; steps <= 1000; steps += 1) {
        const { read, dead } = store.counted;
        at = await store.write(async (ctx) => await step(ctx, at));
        most = Math.max(most, store.counted.read - read + store.counted.dead - dead);
        if (at === undefined)
          return {
            most,
            steps,
            left: (await store.write(async (ctx) => await ctx.db.query("receipts").collect()))
              .length,
          };
      }
      throw new TypeError(`a pass over ${rows} rows did not end in 1000 steps`);
    };
    for (const [name, step] of [
      [
        "a sealed writer's collection",
        async (ctx: Ctx, at: unknown): Promise<unknown> =>
          await Reflect.apply(Receipts.collect, undefined, [
            ctx,
            writer,
            at ?? { kind: "forwards", after: -1 },
            0,
            undefined,
          ]),
      ],
      [
        "a retired writer's release",
        async (ctx: Ctx, at: unknown): Promise<unknown> =>
          await Reflect.construct(Retirement, [ctx]).step(
            writer,
            "replica",
            at ?? { kind: "claimed" },
          ),
      ],
    ] as const) {
      const small = await resumed(RESUMED, step);
      const big = await resumed(10 * RESUMED, step);
      const red = big.most > 2 * small.most || small.left + big.left > 0 || small.steps < 2;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} ${name} over ${RESUMED} -> ${10 * RESUMED} forwarded receipts of ${STEPPED} B: the most one step walked ${small.most} -> ${big.most} over ${small.steps} -> ${big.steps} steps, rows left ${small.left + big.left}`,
      );
    }
    // docs/spec/storage/outbox.md, Twice: a settle between a pass's steps, through its forwards and
    // then the receipt pages after them, reads past what the steps and the settles before it
    // deleted, so what one settle walks is its own.
    const interleaved = async (
      rows: number,
    ): Promise<{ most: number; dead: number; settles: number; steps: number }> => {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        await ctx.db.insert("admissions", {
          ...Skips.WIDEST,
          writer,
          root,
          readyThrough: 1,
          acked: 0,
          clock: 0,
          collection: "started",
        });
        for (let at = 0; at < rows; at += 1)
          await ctx.db.insert("receipts", {
            writer,
            ready: 0,
            forwarded: `call ${at}`,
            part: 0,
            text: "x".repeat(STEPPED),
          });
        for (let at = 0; at < 200; at += 1)
          await ctx.db.insert("receipts", {
            writer,
            from: at,
            through: 0,
            entries: [
              { ...receipt, effects: { ...receipt.effects, inserts: "i".repeat(STEPPED) } },
            ],
          });
      });
      store.unlimited = false;
      store.tombs = new Map();
      const admission = async (db: Ctx["db"]): Promise<Doc<"admissions">> => {
        const row: Doc<"admissions"> | null = await Reflect.apply(Replicas.row, undefined, [
          db,
          writer,
        ]);
        if (row === null) throw new TypeError("the writer's admission row is gone");
        return row;
      };
      let at: Collection | undefined = { kind: "forwards", after: -1 };
      let most = 0;
      let dead = 0;
      let settles = 0;
      for (let steps = 1; steps <= 1000; steps += 1) {
        const ran: Collection = at;
        at = await store.write(async (ctx) => {
          const row = await admission(ctx.db);
          const next: Collection | undefined = await Reflect.apply(Receipts.collect, undefined, [
            ctx,
            writer,
            ran,
            row.acked ?? -1,
            row.retiredForwards,
            row.retiredAmends,
          ]);
          const retiredForwards = Receipts.progressed(ran, next, row);
          const retiredAmends = Receipts.amended(ran, next, row);
          await ctx.db.patch("admissions", row._id, {
            ...(retiredForwards === undefined ? {} : { retiredForwards }),
            ...(retiredAmends === undefined ? {} : { retiredAmends }),
          });
          return next;
        });
        for (let settle = 0; settle < 3; settle += 1) {
          const { read, dead: walked } = store.counted;
          await store.write(async (ctx) => {
            const row = await admission(ctx.db);
            const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
              Receipts.open,
              undefined,
              [ctx.db, writer],
            );
            const { through, bounds } = await receipts.retire(
              row.retiredThrough ?? -1,
              0,
              row,
              row.amendable,
            );
            await ctx.db.patch("admissions", row._id, {
              ...bounds,
              retiredThrough: through,
              readyThrough: (row.readyThrough ?? -1) + 1,
            });
          });
          most = Math.max(most, store.counted.read - read + store.counted.dead - walked);
          dead += store.counted.dead - walked;
          settles += 1;
        }
        if (at === undefined) return { most, dead, settles, steps };
      }
      throw new TypeError(`a pass over ${rows} rows did not end in 1000 steps`);
    };
    {
      const small = await interleaved(RESUMED);
      const big = await interleaved(10 * RESUMED);
      const red = big.most > 2 * small.most + SLACK || small.steps < 2 || small.dead + big.dead > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} settles between a collection's steps over ${RESUMED} -> ${10 * RESUMED} forwarded receipts of ${STEPPED} B: the most one settle walked ${small.most} -> ${big.most}, dead index entries its ${small.settles} -> ${big.settles} settles walked ${small.dead} -> ${big.dead}, over ${small.steps} -> ${big.steps} steps`,
      );
    }
    // docs/spec/mutations/admission.yaml, Retired: a pass collects through the `acked` its first
    // step read, and one that finds `acked` advanced as it ends collects what it newly covers.
    {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        await ctx.db.insert("receipts", {
          writer,
          ready: 5,
          forwarded: "late",
          part: 0,
          text: "x",
        });
        await ctx.db.insert("amends", {
          writer,
          counter: 5,
          kind: "flipped",
          code: "EMBEDDED_REJECTED",
        });
        for (let at = 0; at < 200; at += 1)
          await ctx.db.insert("receipts", {
            writer,
            from: at,
            through: 0,
            entries: [
              { ...receipt, effects: { ...receipt.effects, inserts: "i".repeat(STEPPED) } },
            ],
          });
      });
      store.unlimited = false;
      let at: unknown = { kind: "forwards", after: -1 };
      let steps = 0;
      while (at !== undefined && steps < 1000) {
        const acked = steps === 0 ? 0 : 30;
        steps += 1;
        at = await store.write(
          async (ctx) =>
            await Reflect.apply(Receipts.collect, undefined, [ctx, writer, at, acked, undefined]),
        );
      }
      const left = await store.write(
        async (ctx) =>
          (await ctx.db.query("receipts").collect()).length +
          (await ctx.db.query("amends").collect()).length,
      );
      if (left > 0 || steps < 2) failed += 1;
      print(
        `growth: ${left > 0 || steps < 2 ? "RED deployment" : "deployment"} a sealed writer's collection whose acked advances from 0 to 30 after its first of ${steps} steps, its forward and amend at 5 covered only then: rows left ${left}`,
      );
    }
    // The same, `acked` advancing while the pass stands in its amends: the forwards it newly covers
    // are collected, and the catch-up starts past what each range already collected, so it walks
    // none of the index entries the earlier steps' deletes left.
    {
      const store = new Versions();
      store.unlimited = true;
      await store.write(async (ctx) => {
        await ctx.db.insert("receipts", {
          writer,
          ready: 20_005,
          forwarded: "late",
          part: 0,
          text: "x",
        });
        for (let counter = 0; counter < 10_000; counter += 1)
          await ctx.db.insert("amends", {
            writer,
            counter,
            kind: "flipped",
            code: "EMBEDDED_REJECTED",
          });
      });
      store.unlimited = false;
      store.tombs = new Map();
      let at: unknown = { kind: "forwards", after: -1 };
      let paused: unknown;
      let steps = 0;
      let dead = 0;
      while (at !== undefined && steps < 1000) {
        const acked = steps === 0 ? 20_000 : 20_030;
        const before = store.counted.dead;
        steps += 1;
        at = await store.write(
          async (ctx) =>
            await Reflect.apply(Receipts.collect, undefined, [ctx, writer, at, acked, undefined]),
        );
        if (steps === 1) paused = at;
        else dead += store.counted.dead - before;
      }
      const left = await store.write(
        async (ctx) =>
          (await ctx.db.query("receipts").collect()).length +
          (await ctx.db.query("amends").collect()).length,
      );
      const kind = typeof paused === "object" && paused !== null ? Reflect.get(paused, "kind") : "";
      const red = left > 0 || kind !== "amends" || dead >= steps;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED deployment" : "deployment"} a sealed writer's collection whose acked advances from 20000 to 30 past it while its first step stood in 10000 amends (${String(kind)}), its forward at 20005 covered only then: rows left ${left}, dead index entries walked after the first step ${dead} over ${steps} steps`,
      );
    }
    const array: unknown = Reflect.get(Array.prototype, "values");
    if (typeof array !== "function") throw new TypeError("Array.prototype.values is gone");
    const iterate = Array.prototype[Symbol.iterator];
    let copied = 0;
    const counting = function* (this: unknown[]): ArrayIterator<unknown> {
      for (const each of Reflect.apply(array, this, [])) {
        copied += 1;
        yield each;
      }
    };
    const counted = async (n: number): Promise<number> => {
      const store = new Versions();
      return await store.write(async (ctx) => {
        await admitted(ctx.db);
        for (let at = 0; at < n; at += 1)
          await ctx.db.insert("amends", { writer, counter: 0, kind: "refused", field: `f${at}` });
        const { receipts }: Awaited<ReturnType<typeof Receipts.open>> = await Reflect.apply(
          Receipts.open,
          undefined,
          [ctx.db, writer],
        );
        const rows = await ctx.db.query("amends").collect();
        if (rows.length !== n) throw new TypeError(`${rows.length} amends of ${n}`);
        copied = 0;
        Reflect.set(Array.prototype, Symbol.iterator, counting);
        let answered: Receipt | null;
        try {
          answered = await receipts.find(0, -1);
        } finally {
          Reflect.set(Array.prototype, Symbol.iterator, iterate);
        }
        if (answered?.fields?.length !== n)
          throw new TypeError(
            `a resend answered ${answered?.fields?.length} of ${n} refused fields`,
          );
        return copied;
      });
    };
    const judged = new Judged(
      [[await counted(AMENDS), AMENDS]],
      [[await counted(10 * AMENDS), 10 * AMENDS]],
    );
    if (judged.red) {
      failed += 1;
      found({
        side: "deployment",
        kind: "list",
        axis: "fields",
        op: "resend amended",
        counter: "copied",
        small: judged.small,
        big: judged.big,
        growth: judged.growth,
        units: judged.units,
        seed: 0,
      });
    }
    print(
      `growth: ${judged.red ? "RED deployment" : "deployment"} a resend's refused fields ${AMENDS} -> ${10 * AMENDS}: copied ${judged.small} -> ${judged.big}, ${judged.growth.toFixed(2)}x a field`,
    );
    return { failed };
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
            `growth: RED deployment list answered: at ${n} blocks ${ran?.failure === undefined ? "no record ran" : `${ran.failure.check}: ${ran.failure.message}`}; replay: sweep answered`,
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
          `growth: RED deployment list judged: at ${n} records ${ran.failure === undefined ? "no record ran" : `${ran.failure.check}: ${ran.failure.message}`}; replay: sweep list judged`,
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
          `growth: RED deployment labels: at ${n} labels ${ran.failure.check}: ${ran.failure.message}; replay: sweep labels`,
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
        print(
          `growth: RED deployment jotted, ${of}: ${failed.check}: ${failed.message}; replay: sweep jotted`,
        );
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
        `growth: RED deployment jotted: a push naming one of 8 held texts began ${among?.ranges} ranges, of 1 ${alone?.ranges}; replay: sweep jotted`,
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

  /** docs/spec/errors/codes.yaml, Forged: `forge` records, whose handler throws a
   * `ConvexError` naming Embedded's limit refusal or a control signal, answered `EMBEDDED_REJECTED`
   * with that data whole, and each forwarded, its refusal filed with it, directly and from a nested call, and
   * a page of `listed` answered the application's
   * error naming `EMBEDDED_COMMIT_INDETERMINATE`, no code of it. */
  static async forged(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure = (await new Replay(SEED).forged()) ?? (await new Replay(SEED).listed());
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment forged: ${failure.check}: ${failure.message}; replay: sweep forged`,
    );
    return { pairs: 0, failed: 1 };
  }

  /** docs/spec/sync/keys.yaml, Borne, Hosted; docs/spec/sync/reset.md, Kept ({@link Replay.rooted}). */
  static async rooted(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure = await new Replay(SEED).rooted();
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment rooted: ${failure.check}: ${failure.message}; replay: sweep rooted`,
    );
    return { pairs: 0, failed: 1 };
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
    print(
      `growth: RED deployment hosted: ${failure.check}: ${failure.message}; replay: sweep hosted`,
    );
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
          `growth: RED deployment retired at ${n} maps: ${failure === undefined ? "the edit was refused" : `${failure.check}: ${failure.message}`}; replay: sweep retired`,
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
    for (const kind of ["none", "live", "kept"] as const) {
      const across = await new Replay(SEED).across(kind);
      const past =
        kind === "none" ? "" : kind === "live" ? " past a live chunk" : " past a kept map";
      print(
        across === undefined
          ? `growth: deployment retired across a drain${past}: a follow from before it took the field's chunks, and an append keyed on a retired incarnation landed once`
          : `growth: RED deployment retired across a drain${past}: ${across.check}: ${across.message}`,
      );
      if (across !== undefined)
        found({
          side: "deployment",
          kind: "text",
          axis: `maps across${past}`,
          op: "retire",
          counter: across.check,
          small: 0,
          big: 1,
          growth: Number.POSITIVE_INFINITY,
          units: [1, 1],
          seed: SEED,
        });
    }
    const shrunk = await new Replay(SEED).retired(SHRUNK, PAST);
    if (shrunk.failure !== undefined) {
      print(
        `growth: RED deployment retired, ${SHRUNK} maps past the field: ${shrunk.failure.check}: ${shrunk.failure.message}; replay: sweep retired`,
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
        `growth: ${red ? "RED deployment" : "deployment"} retired, a text written after a patch its run owes (${run}), ${room} B left: ${failure === undefined ? `${read} maps read and ${retired} retired, ${left} B left past them, the step and a commit of ${written} B` : `${failure.check}: ${failure.message}`}; replay: sweep retired`,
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
        `growth: ${red ? "RED deployment" : "deployment"} retired, the last of ${texts} texts each push writes: ${failure === undefined ? `its maps' bytes past the field's after each push ${excess.join(", ")}` : `${failure.check}: ${failure.message}`}; replay: sweep retired`,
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
        `growth: ${red ? "RED deployment" : "deployment"} two calls forwarded under ids of ${bytes} B: ${failure === undefined ? `${answers.join(", ")}; ${wrote} documents written, receipts left ${left}, the admission row took ${most} B of ${LIMITS.documentBytes}` : `${failure.check}: ${failure.message}`}; replay: sweep kept`,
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
        `growth: ${red ? "RED deployment" : "deployment"} ${name} over an admission row its settle fitted to ${ran.fitted} B: ${ran.failure === undefined ? `the row took ${ran.most} B of ${LIMITS.documentBytes}${ran.said}, the refusal's resend answered ${ran.resent}` : `${ran.failure.check}: ${ran.failure.message}`}; replay: sweep kept`,
      );
    }
    return failed;
  }

  /** docs/spec/mutations/replay.yaml, Owned ({@link Replay.absorbed}): a merge reading each row's
   * `_id` and a number copies none of its fields. */
  static async absorbed(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const isolated = [...Growth.#isolated(), ...Growth.#differential(), ...Growth.#reentered()];
    for (const line of isolated)
      print(`growth: RED deployment absorbed: ${line}; replay: sweep absorbed`);
    const { failure, counted } = await new Replay(SEED).absorbed([3000, 4000]);
    let failed = isolated.length + (failure === undefined ? 0 : 1);
    if (failure !== undefined)
      print(
        `growth: RED deployment absorbed: ${failure.check}: ${failure.message}; replay: sweep absorbed`,
      );
    const [small, big] = counted;
    if (small !== undefined && big !== undefined) {
      const each = (big.clones - small.clones) / (big.rows - small.rows);
      const red = each > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED " : ""}deployment absorbed ${small.rows} -> ${big.rows} rows: copies ${small.clones} -> ${big.clones}, ${each.toFixed(2)} a row of fields its handler never reads${red ? "; replay: sweep absorbed" : ""}`,
      );
    }
    return { pairs: 0, failed };
  }

  /** docs/spec/principles.yaml, Cost ({@link Replay.allocated}): a merge at `n` and `10n` rows
   * allocates a row at most twice what plain Convex's same walk does, and no more a row at `10n`
   * than twice what it does at `n`. */
  static async allocated(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const [small, big] = await new Replay(SEED).allocated([ALLOCATED, 10 * ALLOCATED]);
    if (small === undefined || big === undefined) return { failed: 1 };
    const rows = big.rows - small.rows;
    const [merged, plain] = [(big.merged - small.merged) / rows, (big.plain - small.plain) / rows];
    const grown = big.merged / big.rows / (small.merged / small.rows);
    const red = merged > 2 * plain || grown > 2;
    print(
      `growth: ${red ? "RED " : ""}deployment allocated ${small.rows} -> ${big.rows} rows: merge ${Math.round(merged)} B a row, plain ${Math.round(plain)} B a row (${(merged / plain).toFixed(2)}x), ${grown.toFixed(2)}x a row from ${small.rows} to ${big.rows}${red ? "; replay: sweep allocated" : ""}`,
    );
    return { failed: red ? 1 : 0 };
  }

  /** docs/spec/fields/disclosure.yaml, Returned: the copy an answer carries of `row`, a lent row it
   * may hold intact as `stored`, or a plain object. */
  static #carried(
    this: void,
    row: GenericDocument,
    returned: Returned,
    lent?: { readonly lent: Lent; readonly tops: readonly string[]; readonly stored: object },
  ): string {
    const { value } = new Walked(row, returned, (each) =>
      lent === undefined || each !== lent.lent.row
        ? undefined
        : {
            name: "notes:1",
            tops: new Set(lent.tops),
            lent: lent.lent,
            intact: new Intact("notes", "notes:1", { ...lent.stored }),
          },
    );
    const fields =
      value instanceof Intact
        ? Object.entries(value.fields).sort(([a], [b]) => (a < b ? -1 : 1))
        : undefined;
    return String(JSON.stringify(fields === undefined ? value : Object.fromEntries(fields)));
  }

  /** docs/spec/fields/disclosure.yaml, Returned: handler code that runs as its row is copied, and
   * changes another field's value in place, shows in the copy as it does in the plain object's. */
  static #reentered(this: void): string[] {
    type Inner = Record<string, unknown>;
    const inner = (row: GenericDocument): Inner => record(row["b"]) ?? {};
    const cases: readonly [string, (row: GenericDocument) => void][] = [
      [
        "a getter of the row's own",
        (row) =>
          Object.defineProperty(row, "z", {
            get: () => (inner(row)["held"] = 1),
            enumerable: true,
            configurable: true,
          }),
      ],
      [
        "a getter in a value it wrote",
        (row) => {
          row["a"] = {
            get x() {
              return (inner(row)["held"] = 1);
            },
          };
        },
      ],
      [
        "a getter in a value it read",
        (row) =>
          Object.defineProperty(record(row["a"]) ?? {}, "x", {
            get: () => (inner(row)["held"] = 1),
            enumerable: true,
            configurable: true,
          }),
      ],
    ];
    const failures: string[] = [];
    for (const [name, act] of cases)
      for (const top of ["a", "b", "none"]) {
        const row = (): GenericDocument => ({ _id: "notes:1", a: { held: 0 }, b: { held: 0 } });
        const plain = row();
        const stored = row();
        const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
          tops: new Set([top]),
          note: () => undefined,
        });
        act(plain);
        act(lent.row);
        const copied = Growth.#carried(lent.row, new Returned(), { lent, tops: [top], stored });
        const copy = Growth.#carried(plain, new Returned());
        if (copied !== copy)
          failures.push(`a lent row, ${top} lent, with ${name} copied ${copied}, not ${copy}`);
        if (JSON.stringify(stored) !== JSON.stringify(row()))
          failures.push(`a lent row, ${top} lent, with ${name} changed its stored row`);
      }
    return failures;
  }

  /** docs/spec/mutations/replay.yaml, Owned; docs/spec/sync/pages.yaml, Unreturned: every sequence
   * of up to three operations on a lent query row answers as on the plain object, a field is noted
   * once its held value reaches code (a get, or a descriptor read once it is data), and it stays
   * handed until a value is written over it or it is deleted. The answer's copy of the row is the
   * plain object's, and discloses the field exactly where the row still hands it
   * (docs/spec/fields/disclosure.yaml, Returned). */
  static #differential(this: void): string[] {
    const shown = (value: unknown): string => String(JSON.stringify(value));
    const described = (row: object): string => {
      const own = Reflect.getOwnPropertyDescriptor(row, "body");
      if (own === undefined) return "absent";
      const writable = "value" in own ? own.writable === true : own.set !== undefined;
      return `${String(own.enumerable)}/${String(own.configurable)}/${String(writable)}`;
    };
    const cloned = (row: object): string => {
      const clones = new Clones();
      clones.open();
      try {
        return shown(structuredClone(row));
      } finally {
        clones.close();
      }
    };
    type Op =
      | "get"
      | "set"
      | "same"
      | "define"
      | "defineSame"
      | "getter"
      | "setter"
      | "accessor"
      | "hide"
      | "writable"
      | "readonly";
    type Rest = "delete" | "seal" | "freeze" | "prevent" | "inspect" | "keys" | "entries";
    type Named = Op | Rest | "json" | "clone" | "state";
    const ops: [Named, (row: GenericDocument) => string][] = [
      ["get", (row) => shown(row["body"])],
      ["set", (row) => String(Reflect.set(row, "body", "new"))],
      ["same", (row) => String(Reflect.set(row, "body", "old"))],
      ["define", (row) => String(Reflect.defineProperty(row, "body", { value: "new" }))],
      ["defineSame", (row) => String(Reflect.defineProperty(row, "body", { value: "old" }))],
      ["getter", (row) => String(Reflect.defineProperty(row, "body", { get: () => "mine" }))],
      [
        "setter",
        (row) => String(Reflect.defineProperty(row, "body", { set: (_value: unknown) => {} })),
      ],
      [
        "accessor",
        (row) =>
          String(
            Reflect.defineProperty(row, "body", {
              get: () => "both",
              set: (_value: unknown) => {},
            }),
          ),
      ],
      ["hide", (row) => String(Reflect.defineProperty(row, "body", { enumerable: false }))],
      ["writable", (row) => String(Reflect.defineProperty(row, "body", { writable: true }))],
      ["readonly", (row) => String(Reflect.defineProperty(row, "body", { writable: false }))],
      ["delete", (row) => String(Reflect.deleteProperty(row, "body"))],
      ["seal", (row) => String(Object.isSealed(Object.seal(row)))],
      ["freeze", (row) => String(Object.isFrozen(Object.freeze(row)))],
      ["prevent", (row) => String(Reflect.preventExtensions(row))],
      ["inspect", (row) => described(row)],
      ["keys", (row) => Object.keys(row).join(",")],
      ["entries", (row) => shown(Object.entries(row))],
      ["json", (row) => JSON.stringify(row)],
      ["clone", (row) => cloned(row)],
      [
        "state",
        (row) =>
          `${String(Object.isExtensible(row))}/${String(Object.isSealed(row))}/${String(Object.isFrozen(row))}`,
      ],
    ];
    const writes = new Set<Named>([
      "set",
      "same",
      "define",
      "defineSame",
      "getter",
      "setter",
      "accessor",
      "delete",
    ]);
    const reads = new Set<Named>(["get", "entries", "json", "clone"]);
    const inspects = new Set<Named>(["inspect", "keys", "entries", "json"]);
    const fixes = new Set<Named>(["writable", "readonly", "seal", "freeze"]);
    const failures: string[] = [];
    let failed = 0;
    const run = (sequence: [Named, (row: GenericDocument) => string][]): void => {
      const plain: GenericDocument = { _id: "notes:1", body: "old" };
      const noted: string[] = [];
      const stored = { _id: "notes:1", body: "old" };
      const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body"]),
        note: (field) => noted.push(field),
      });
      let handed = true;
      let data = false;
      let reached = false;
      const said: string[] = [];
      for (const [name, act] of sequence) {
        const present = Object.hasOwn(plain, "body");
        const enumerable = Object.getOwnPropertyDescriptor(plain, "body")?.enumerable === true;
        const settled = data || !Object.isExtensible(plain);
        const fixed = Object.getOwnPropertyDescriptor(plain, "_id")?.configurable === false;
        const exposed =
          present &&
          ((reads.has(name) && (name === "get" || enumerable)) ||
            (inspects.has(name) && settled) ||
            name === "freeze" ||
            name === "seal" ||
            (name === "state" && !Object.isExtensible(plain) && fixed));
        if (handed && exposed) reached = true;
        let mine: string;
        let theirs: string;
        try {
          theirs = act(plain);
        } catch (error) {
          theirs = `threw ${error instanceof Error ? error.name : "?"}`;
        }
        try {
          mine = act(lent.row);
        } catch (error) {
          mine = `threw ${error instanceof Error ? error.name : "?"}`;
        }
        if (mine !== theirs) said.push(`${name} answered ${mine}, not ${theirs}`);
        if (writes.has(name) && theirs === "true") handed = false;
        const got = name === "get" || (reads.has(name) && enumerable);
        if (got || writes.has(name) || fixes.has(name) || exposed) data = true;
      }
      const expected = reached ? ["body"] : [];
      if (noted.join() !== expected.join())
        said.push(`noted [${noted.join()}], not [${expected.join()}]`);
      if (lent.handed("body") !== handed)
        said.push(`handed ${String(!handed)}, not ${String(handed)}`);
      const returned = new Returned();
      const copied = Growth.#carried(lent.row, returned, { lent, tops: ["body"], stored });
      const copy = Growth.#carried(plain, new Returned());
      if (copied !== copy) said.push(`copied ${copied}, not ${copy}`);
      const discloses =
        handed && Object.getOwnPropertyDescriptor(plain, "body")?.enumerable === true;
      if (returned.has("notes:1", "body") !== discloses)
        said.push(`its copy discloses ${String(!discloses)}, not ${String(discloses)}`);
      if (described(lent.row) !== described(plain))
        said.push(`ends ${described(lent.row)}, not ${described(plain)}`);
      const mine = shown(Reflect.get(lent.row, "body"));
      const theirs = shown(Reflect.get(plain, "body"));
      if (mine !== theirs) said.push(`ends holding ${mine}, not ${theirs}`);
      if (said.length === 0) return;
      failed += 1;
      if (failures.length < 12)
        failures.push(
          `a lent row after ${sequence.map(([name]) => name).join(", ")}: ${said.join("; ")}`,
        );
    };
    for (const first of ops) {
      run([first]);
      for (const second of ops) {
        run([first, second]);
        for (const third of ops) run([first, second, third]);
      }
    }
    if (failed > failures.length)
      failures.push(
        `${failed - failures.length} more lent-row sequences differ from a plain object`,
      );
    return failures;
  }

  /** docs/spec/principles.yaml, Cost ({@link Replay.checked}): a hosted patch of a roomed row's
   * plain field, which names no id and leaves its room, runs at most one refs or room check a row,
   * and one a plain write moved is placed in the room it moved to; tallies pointed at one room
   * look its lineage up once and, after the run deletes it, name it as written with no lookup
   * beside the delete's own, and walk no refs, the room's lineage being its own id; a deleted
   * parent is named before by its lineage, after by its id. */
  /** {@link Spelled}: a call or write takes a list with no JSON round trip, at 100 and 1,000 rows;
   * a list of another species is spelled as convex-js spells it, which the runtime gate's species
   * rows judge against Convex. */
  static listed(this: void, print: (line: string) => void): { failed: number } {
    const crossed = (value: unknown): number => {
      const held = { stringify: JSON.stringify, parse: JSON.parse };
      let count = 0;
      for (const name of ["stringify", "parse"] as const)
        Object.defineProperty(JSON, name, {
          value: (...args: unknown[]): unknown => {
            count += 1;
            return Reflect.apply(held[name], JSON, args);
          },
          configurable: true,
          writable: true,
        });
      try {
        captured(value);
      } finally {
        Object.assign(JSON, held);
      }
      return count;
    };
    let failed = 0;
    for (const rows of [100, 1000]) {
      const plain = crossed({
        rows: Array.from({ length: rows }, (_, at) => [at, [at, "x"], { list: [at] }]),
      });
      if (plain > 0) failed += 1;
      print(
        `growth: ${plain > 0 ? "RED " : ""}device listed ${rows} plain rows, each a list of lists: ${plain} JSON crossings, want 0${plain > 0 ? "; replay: sweep listed" : ""}`,
      );
    }
    return { failed };
  }

  /** docs/spec/principles.yaml, Cost: the fields a walk of the references of a row holding one of
   * the `declared` optional `v.id` fields of its table looks at on the row. */
  static #sparse(this: void, declared: number): number {
    const value: Record<string, ObjectFieldType> = {};
    for (let at = 0; at < declared; at += 1)
      value[`f${at}`] = { fieldType: { type: "id", tableName: "rooms" }, optional: true };
    let looked = 0;
    const row = new Proxy<Record<string, unknown>>(
      { f0: "held" },
      {
        getOwnPropertyDescriptor(held, name) {
          looked += 1;
          return Reflect.getOwnPropertyDescriptor(held, name);
        },
      },
    );
    const found = Walk.compile({ type: "object", value }).references(row);
    if (found.length !== 1)
      throw new EmbeddedInvariantError(`growth: a walk found ${found.length} references of one`);
    return looked;
  }

  static async checked(this: void, print: (line: string) => void): Promise<{ failed: number }> {
    const { counted, moved, resolved, restated, orphaned, shared } = await new Replay(SEED).checked(
      [100, 1000],
    );
    let failed = moved.length + orphaned.length + (shared === undefined ? 0 : 1);
    const [narrow, wide] = [Growth.#sparse(100), Growth.#sparse(1000)];
    if (wide > SLACK * narrow) failed += 1;
    print(
      `growth: ${wide > SLACK * narrow ? "RED " : ""}deployment walked a row holding one of 100 -> 1000 declared references: ${narrow} -> ${wide} fields looked at${wide > SLACK * narrow ? "; replay: sweep checked" : ""}`,
    );
    print(
      shared === undefined
        ? "growth: deployment checked a parent named in three fields: its lineage at each typed its table"
        : `growth: RED deployment checked ${shared}; replay: sweep checked`,
    );
    for (const line of orphaned)
      print(`growth: RED deployment checked: ${line}; replay: sweep checked`);
    if (orphaned.length === 0)
      print(
        "growth: deployment checked a deleted parent: named before by its lineage, after by its id",
      );
    for (const { rows, touched, calls, walks } of resolved) {
      const want = touched ? 2 : 1;
      const red = calls !== want || walks > 0;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED " : ""}deployment checked ${rows} tallies pointed at one room${touched ? " the run deletes after the first" : ""}: ${calls} lineage lookups, want ${want}; ${(walks / rows).toFixed(2)} refs walks a tally, want 0${red ? "; replay: sweep checked" : ""}`,
      );
    }
    const unread = restated.calls === 0 && restated.walks === 0;
    if (!unread) failed += 1;
    print(
      `growth: ${unread ? "" : "RED "}deployment checked ${restated.rows} tallies each patched with its own room: ${restated.calls} lineage lookups and ${restated.walks} refs walks, want 0${unread ? "" : "; replay: sweep checked"}`,
    );
    print(
      `growth: ${moved.length === 0 ? "" : "RED "}deployment checked a tally a plain write moved ${moved.length === 0 ? "between rooms of either name: placed in its new room" : `${moved.join("; ")}; replay: sweep checked`}`,
    );
    for (const { rows, checks } of counted) {
      const each = checks / rows;
      const red = each > 1;
      if (red) failed += 1;
      print(
        `growth: ${red ? "RED " : ""}deployment checked ${rows} rows: ${checks} refs and room checks, ${each.toFixed(2)} a row patched in a plain field${red ? "; replay: sweep checked" : ""}`,
      );
    }
    return { failed };
  }

  /** docs/spec/mutations/replay.yaml, Owned: what a handler does to a lent row, through every way
   * it can reach a field, changes no stored value, and a viewed field it never held reads as its
   * view. */
  static #isolated(this: void): string[] {
    const kind: Shape = { kind: "map", fields: [["a", { kind: "rich" }]] };
    const kinds = new Map([["notes", new Map([["props", kind]])]]);
    const view = JSON.stringify(
      new Views({ kinds }).read("notes", { _id: "notes:1" }, "props", kind),
    );
    const cases: [string, (row: Record<string, unknown>) => string | undefined | void][] = [
      [
        "a sealed row's edit",
        (row) => {
          Object.seal(row);
          Reflect.set(Object(row["details"]), "n", 2);
        },
      ],
      [
        "a frozen row's edit",
        (row) => {
          Object.freeze(row);
          Reflect.set(Object(row["details"]), "n", 2);
        },
      ],
      [
        "an edit after a descriptor-only change",
        (row) => {
          Object.defineProperty(row, "details", { enumerable: false });
          Reflect.set(Object(row["details"]), "n", 2);
        },
      ],
      [
        "a getter reading this",
        (row) => {
          Object.defineProperty(row, "g", {
            get(this: Record<string, unknown>) {
              return this["details"];
            },
          });
          Reflect.set(Object(row["g"]), "n", 2);
        },
      ],
      [
        "a setter writing through this",
        (row) => {
          Object.defineProperty(row, "s", {
            set(this: Record<string, unknown>, n: unknown) {
              Reflect.set(Object(this["details"]), "n", n);
            },
          });
          row["s"] = 2;
        },
      ],
      [
        "an inherited setter writing through this",
        (row) => {
          Object.setPrototypeOf(row, {
            set s(n: unknown) {
              Reflect.set(Object(Reflect.get(Object(this), "details")), "n", n);
            },
          });
          row["s"] = 2;
        },
      ],
      [
        "a symbol setter writing through this",
        (row) => {
          const key = Symbol("s");
          Object.defineProperty(row, key, {
            set(this: Record<string, unknown>, n: unknown) {
              Reflect.set(Object(this["details"]), "n", n);
            },
          });
          Reflect.set(row, key, 2);
        },
      ],
      [
        "a write to a row's heir",
        (row) => {
          const heir: Record<string, unknown> = Object.create(row);
          heir["n"] = 5;
          return Object.hasOwn(heir, "n") && row["n"] === 1
            ? undefined
            : `left the heir's n ${Object.hasOwn(heir, "n") ? "own" : "inherited"} and the row's ${String(row["n"])}`;
        },
      ],
      [
        "a descriptor's value edited",
        (row) => {
          Reflect.set(Object(Object.getOwnPropertyDescriptor(row, "details")?.value), "n", 2);
        },
      ],
      [
        "a spread's edit",
        (row) => {
          Reflect.set(Object({ ...row }["details"]), "n", 2);
        },
      ],
      [
        "an entry's edit",
        (row) => {
          for (const [field, value] of Object.entries(row))
            if (field === "details") Reflect.set(Object(value), "n", 2);
        },
      ],
    ];
    const failures: string[] = [];
    const lent = (stored: GenericDocument): GenericDocument =>
      new Lent(new Views({ kinds }), "notes", stored, new Map([["props", kind]]), stored).row;
    for (const watched of [undefined, new Watched()])
      for (const [named, act] of cases) {
        const name = watched === undefined ? named : `${named} (watched)`;
        const stored = { _id: "notes:1", n: 1, details: { n: 1 } };
        const row =
          watched === undefined ? lent(stored) : watched.row("notes", "notes:1", lent(stored));
        try {
          const said = act(row);
          if (typeof said === "string") failures.push(`${name} ${said}`);
        } catch (error) {
          failures.push(`${name} threw ${error instanceof Error ? error.message : String(error)}`);
          continue;
        }
        if (stored.details.n !== 1)
          failures.push(`${name} changed the stored row to ${stored.details.n}`);
        const props = JSON.stringify(row["props"]);
        if (props !== view) failures.push(`${name} left the viewed field ${props}, not ${view}`);
      }
    const reads: [string, (row: GenericDocument) => void, readonly string[]][] = [
      ["an assignment", (row) => Reflect.set(row, "body", "new"), []],
      ["its keys", (row) => Object.keys(row), []],
      ["a descriptor", (row) => Object.getOwnPropertyDescriptor(row, "body"), []],
      ["a seal", (row) => Object.seal(row), []],
      ["a read", (row) => Reflect.get(row, "body"), ["body"]],
      ["a spread", (row) => ({ ...row }), ["body", "details"]],
    ];
    for (const [name, act, expected] of reads) {
      const noted: string[] = [];
      const stored = { _id: "notes:1", n: 1, body: "old", details: { n: 1 } };
      const row = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body", "details"]),
        note: (field) => noted.push(field),
      }).row;
      act(row);
      const read = [...new Set(noted)].sort().join(", ");
      if (read !== expected.join(", "))
        failures.push(
          `a query row's ${name} noted ${read === "" ? "nothing" : read}, not ${expected.join(", ") || "nothing"}`,
        );
    }
    const handing: [string, (row: GenericDocument) => void, boolean][] = [
      ["an assigned", (row) => Reflect.set(row, "body", "new"), false],
      ["a sealed", (row) => Object.seal(row), true],
      [
        "a re-set",
        (row) => Object.defineProperty(row, "body", { set: (_value: unknown) => {} }),
        false,
      ],
      [
        "a redefined",
        (row) => {
          const held = Object.getOwnPropertyDescriptor(row, "body");
          if (held !== undefined) Object.defineProperty(row, "body", held);
        },
        true,
      ],
      ["a made-writable", (row) => Object.defineProperty(row, "body", { writable: true }), true],
    ];
    for (const [name, act, handed] of handing) {
      const stored = { _id: "notes:1", body: "old" };
      const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body"]),
        note: () => undefined,
      });
      act(lent.row);
      if (lent.handed("body") !== handed)
        failures.push(`${name} query row's field ${handed ? "is no longer" : "is still"} handed`);
    }
    for (const read of [false, true]) {
      const stored = { _id: "notes:1", body: "old" };
      const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body"]),
        note: () => undefined,
      });
      const name = `a sealed query row${read ? " read first" : ""}`;
      if (read) Reflect.get(lent.row, "body");
      Object.seal(lent.row);
      try {
        lent.row["body"] = "new";
      } catch (error) {
        failures.push(
          `${name} refused an assignment: ${error instanceof Error ? error.message : String(error)}`,
        );
        continue;
      }
      const descriptor = Object.getOwnPropertyDescriptor(lent.row, "body");
      if (descriptor?.value !== "new" || descriptor.writable !== true)
        failures.push(
          `${name} holds ${JSON.stringify(descriptor)} after an assignment, not a writable "new"`,
        );
      if (lent.handed("body")) failures.push(`${name}'s assigned field is still handed`);
    }
    {
      const stored = { _id: "notes:1", body: "old" };
      const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body"]),
        note: () => undefined,
      });
      Reflect.get(lent.row, "body");
      const descriptor = Object.getOwnPropertyDescriptor(lent.row, "body");
      if (descriptor?.value !== "old" || descriptor.writable !== true)
        failures.push(`a read query row field holds ${JSON.stringify(descriptor)}, not its data`);
      if (!lent.handed("body")) failures.push("a read query row field is no longer handed");
    }
    const noting = (): { lent: Lent; noted: string[] } => {
      const noted: string[] = [];
      const stored = { _id: "notes:1", body: "old" };
      const lent = new Lent(undefined, "notes", stored, new Map(), stored, {
        tops: new Set(["body"]),
        note: (field) => noted.push(field),
      });
      return { lent, noted };
    };
    const lending: [string, (lent: Lent, noted: string[]) => string | undefined][] = [
      [
        "a sealed query row's blind assignment",
        (lent, noted) => {
          Object.seal(lent.row);
          lent.row["body"] = "new";
          return noted.length > 0 ? `noted ${noted.join(", ")}` : undefined;
        },
      ],
      [
        "a deleted query row field",
        (lent) => {
          Reflect.deleteProperty(lent.row, "body");
          return lent.handed("body") ? "is still handed" : undefined;
        },
      ],
      [
        "a hidden query row field",
        (lent) => {
          const held = Object.getOwnPropertyDescriptor(lent.row, "body");
          if (held !== undefined)
            Object.defineProperty(lent.row, "body", { ...held, enumerable: false });
          Reflect.get(lent.row, "body");
          return Object.getOwnPropertyDescriptor(lent.row, "body")?.enumerable === false
            ? undefined
            : "turned enumerable when read";
        },
      ],
      [
        "a saved getter called after an assignment",
        (lent) => {
          const saved = Object.getOwnPropertyDescriptor(lent.row, "body");
          lent.row["body"] = "new";
          saved?.get?.call(lent.row);
          return lent.row["body"] === "new"
            ? undefined
            : `left ${JSON.stringify(lent.row["body"])}, not "new"`;
        },
      ],
      [
        "a sealed query row's structured clone",
        (lent, noted) => {
          Object.seal(lent.row);
          const clones = new Clones();
          clones.open();
          try {
            structuredClone(lent.row);
          } finally {
            clones.close();
          }
          return noted.length === 1 ? undefined : `noted ${JSON.stringify(noted)}, not body once`;
        },
      ],
      [
        "a query row's structured clone",
        (lent, noted) => {
          const clones = new Clones();
          clones.open();
          try {
            structuredClone(lent.row);
          } finally {
            clones.close();
          }
          return noted.length === 1 ? undefined : `noted ${JSON.stringify(noted)}, not body once`;
        },
      ],
      [
        "a frozen unread query row",
        (lent) => {
          Object.freeze(lent.row);
          if (!Object.isFrozen(lent.row)) return "is not frozen";
          return Reflect.set(lent.row, "body", "new") ? "took an assignment" : undefined;
        },
      ],
      [
        "a sealed query row assigned its own value",
        (lent, noted) => {
          Object.seal(lent.row);
          lent.row["body"] = "old";
          JSON.stringify(lent.row);
          if (lent.handed("body")) return "is still handed";
          return noted.length > 0 ? `noted ${noted.join(", ")}` : undefined;
        },
      ],
      [
        "an unextensible query row's blind assignment",
        (lent, noted) => {
          Object.preventExtensions(lent.row);
          lent.row["body"] = "new";
          return noted.length > 0 ? `noted ${noted.join(", ")}` : undefined;
        },
      ],
      [
        "an unextensible query row's replaced getter",
        (lent) => {
          let calls = 0;
          Object.defineProperty(lent.row, "body", {
            get: () => {
              calls += 1;
              return "mine";
            },
            enumerable: true,
            configurable: true,
          });
          Object.preventExtensions(lent.row);
          Object.getOwnPropertyDescriptor(lent.row, "body");
          return calls === 0 ? undefined : `ran ${calls} times when inspected`;
        },
      ],
      [
        "a hidden query row field assigned",
        (lent) => {
          const held = Object.getOwnPropertyDescriptor(lent.row, "body");
          if (held !== undefined)
            Object.defineProperty(lent.row, "body", { ...held, enumerable: false });
          lent.row["body"] = "new";
          const after = Object.getOwnPropertyDescriptor(lent.row, "body");
          return after?.value === "new" && after.enumerable === false
            ? undefined
            : `holds ${JSON.stringify(after)}, not a hidden "new"`;
        },
      ],
    ];
    for (const [name, act] of lending) {
      const { lent, noted } = noting();
      try {
        const said = act(lent, noted);
        if (said !== undefined) failures.push(`${name} ${said}`);
      } catch (error) {
        failures.push(`${name} threw ${error instanceof Error ? error.message : String(error)}`);
      }
    }
    const blind = new Watched();
    const written = blind.row(
      "notes",
      "notes:1",
      lent({ _id: "notes:1", n: 1, details: { n: 1 } }),
    );
    written["n"] = 3;
    if (blind.fields.size > 0)
      failures.push(
        `a blind write read ${[...blind.fields.entries()].map(([, , name]) => name).join(", ")}`,
      );
    const key = Symbol("s");
    Object.defineProperty(written, key, {
      set(this: Record<string, unknown>, n: unknown) {
        Reflect.set(Object(this["details"]), "n", n);
      },
    });
    Reflect.set(written, key, 2);
    if (!blind.fields.has("notes", "notes:1", "details"))
      failures.push("a symbol setter's read of details went unread");
    return failures;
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

  /** docs/spec/fields/log.yaml, Hosted: a hosted run's view of a list not started whose item holds
   * a rich text with no marks renders it as the row holds it. */
  /** docs/spec/sync/peers.yaml, Housed: a unit's stored bytes decode to the unit they were written
   * from, and name the cells holding a source as that unit does (runtime/schema.yaml, Versioned),
   * and each of the deployment's own renders names a source apart from every earlier one, and apart
   * from its render of the same cells in a row whose sources reach another era. */
  static stored(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): { pairs: number; failed: number } {
    const row = { unit: "" };
    const failures: string[] = [];
    try {
      let three: Placement | undefined;
      for (const [counter, cell] of ["a", "b", "c"].entries())
        three = new UnitRow(row).unit(
          three?.unit ?? null,
          three?.room,
          [{ writer: "01".repeat(16), counter }],
          [cell],
        );
      const sources = new Set<string>();
      let own = three;
      for (const cells of [["a", "b"], ["a"], ["b"], ["a"], ["c"]]) {
        own = new UnitRow(row).unit(own?.unit ?? null, own?.room, [{}], cells);
        const at = own.unit.cells.find(({ cell }) => cell === cells[0])?.source;
        const source =
          at === undefined
            ? "none"
            : [...new Uint8Array(own.unit.sources, 1 + at * 60, 60)].join(",");
        if (sources.has(source))
          failures.push(`the deployment's write of ${cells.join(",")} named an earlier source`);
        sources.add(source);
      }
      const newer = new Reference(
        { account: 1, device: 1 },
        5,
        new Uint8Array(32).fill(9),
        { successions: 1, removals: 0 },
        1n,
      );
      const shared = new UnitRow(row).unit(null, undefined, [{}], ["x"]);
      const ahead = new UnitRow(row).unit(
        shared.unit,
        shared.room,
        [
          {
            writer: "02".repeat(16),
            counter: 5,
            frame: { scope: { kind: "audience", audience: "spaces|a" }, reference: newer },
          },
        ],
        ["y"],
      );
      const digestOf = ({ unit }: Placement): string => {
        const at = unit.cells.find(({ cell }) => cell === "x")?.source;
        return at === undefined
          ? "none"
          : Hex.encode(
              Reference.decode(new Reader(new Uint8Array(unit.sources, 1 + at * 60, 60))).digest,
            );
      };
      const [behind, after] = [shared, ahead].map((held) =>
        digestOf(new UnitRow(row).unit(held.unit, held.room, [{}], ["x"])),
      );
      if (behind === after)
        failures.push(
          `the deployment's write of x named one digest in rows whose eras differ (${after})`,
        );
      if (three !== undefined) {
        const placed = new Embedded({}, undefined, undefined, undefined, Pairs.NONE).placing([
          three,
        ]);
        const [stored] = Embedded.decode({ [EMBEDDED]: placed.value }).units;
        const spelled = (unit: Unit | undefined): string =>
          unit === undefined
            ? "none"
            : `${unit.cells.map(({ cell, source }) => `${cell}:${source}`).join(",")} ${[
                ...new Uint8Array(unit.sources),
              ].join(",")}`;
        if (spelled(stored) !== spelled(three.unit))
          failures.push(`a unit of three sources read back as ${spelled(stored)}`);
        const sourced = [...Embedded.decode({ [EMBEDDED]: placed.value }).sourced].sort().join(",");
        if (sourced !== "a,b,c")
          failures.push(`a unit of three sources named its sourced cells ${sourced}`);
      }
      const plain: Unit = {
        unit: "",
        marks: new ArrayBuffer(0),
        sources: new Uint8Array([0]).buffer,
        cells: [],
      };
      const doubled = new Embedded(
        {},
        Embedded.encode([plain, plain]),
        undefined,
        undefined,
        Pairs.NONE,
      );
      for (const read of ["units", "named", "sourced"] as const) {
        let refused = false;
        try {
          Reflect.get(doubled, read);
        } catch {
          refused = true;
        }
        if (!refused) failures.push(`held bytes with two plain units read their ${read}`);
      }
    } catch (error) {
      failures.push(error instanceof Error ? error.message : String(error));
    }
    for (const failure of failures)
      print(`growth: RED deployment stored: ${failure}; replay: sweep stored`);
    return { pairs: 0, failed: failures.length };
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

  static viewed(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): { pairs: number; failed: number } {
    const kind: Shape = { kind: "list", item: { kind: "map", fields: [["r", { kind: "rich" }]] } };
    const rich = { marks: [], text: "unmarked" };
    const row = { _id: "notes:1", body: [{ r: rich }] };
    try {
      const read = new Views({ kinds: new Map([["notes", new Map([["body", kind]])]]) }).read(
        "notes",
        row,
        "body",
        kind,
      );
      const item = Array.isArray(read) ? valueObject(read[0]) : undefined;
      if (JSON.stringify(item?.r) === JSON.stringify(rich)) return { pairs: 0, failed: 0 };
      print(
        `growth: RED deployment viewed: an unmarked rich text read back ${JSON.stringify(read)}; replay: sweep viewed`,
      );
    } catch (error) {
      print(
        `growth: RED deployment viewed: ${error instanceof Error ? error.message : String(error)}; replay: sweep viewed`,
      );
    }
    return { pairs: 0, failed: 1 };
  }

  /** docs/spec/storage/outbox.md, Twice: a forwarded call whose writes and kept value fit the
   * transaction's `bytesWritten` answered and kept, and one whose kept value passes it refused
   * `limitExceeded` with nothing written; a pushed one whose plain inserts pass half the step's
   * return limit applied (docs/spec/fields/log.yaml, Prepared); a record's inserts reading one
   * `mints` range a run of consecutive counters (docs/spec/fields/lineage.yaml, Filed); an imported
   * stamp rotating the caps (docs/spec/sync/drift.yaml, Rotated). */
  static async kept(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure =
      (await new Replay(SEED).kept()) ??
      (await new Replay(SEED).stepped()) ??
      (await new Replay(SEED).minting()) ??
      (await new Replay(SEED).imported());
    const widened = (await Growth.widened(print)) + (await Growth.forwarded(print));
    if (failure === undefined) return { pairs: 0, failed: widened };
    print(`growth: RED deployment kept: ${failure.check}: ${failure.message}; replay: sweep kept`);
    return { pairs: 0, failed: widened + 1 };
  }

  /** docs/spec/queries/watches.yaml, Arguments: a query declaring no arguments, called and read
   * with ones it never named, and a mutation, called and pushed with them, answer them as plain
   * Convex's do. */
  static async echoed(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure = await new Replay(SEED).echoed();
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment echoed: ${failure.check}: ${failure.message}; replay: sweep echoed`,
    );
    return { pairs: 0, failed: 1 };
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
        `growth: RED device validated: an object lacking 1000 required fields, declared last name first, read ${many} validators a field, ${few} at 100; replay: sweep argued`,
      );
      return { pairs: 1, failed: 1 };
    }
    const failure =
      (await new Replay(SEED).argued()) ??
      (await new Replay(SEED).mended()) ??
      (await new Replay(SEED).outside()) ??
      (await new Replay(SEED).mapped()) ??
      (await new Replay(SEED).plain()) ??
      (await new Replay(SEED).rolled()) ??
      (await new Replay(SEED).doubled()) ??
      (await new Replay(SEED).drained()) ??
      (await new Replay(SEED).sessioned()) ??
      (await new Replay(SEED).signed());
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment argued: ${failure.check}: ${failure.message}; replay: sweep argued`,
    );
    return { pairs: 0, failed: 1 };
  }

  /** docs/spec/fields/disclosure.yaml, Capability: a follow under a page's capability answers
   * nothing its snapshot did not cover ({@link Replay.disclosed}), and a writer the application
   * refuses learns nothing of another's write ({@link Replay.barred}). */
  static async disclosed(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure = (await new Replay(SEED).disclosed()) ?? (await new Replay(SEED).barred());
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment disclosed: ${failure.check}: ${failure.message}; replay: sweep disclosed`,
    );
    return { pairs: 0, failed: 1 };
  }

  /** docs/spec/sync/peers.yaml, Superseded: a claimed write derived from a nested mutation's read
   * hands the component that read ({@link Replay.tallied}). */
  static async tallied(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failure = await new Replay(SEED).tallied();
    if (failure === undefined) return { pairs: 0, failed: 0 };
    print(
      `growth: RED deployment tallied: ${failure.check}: ${failure.message}; replay: sweep tallied`,
    );
    return { pairs: 0, failed: 1 };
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
        `growth: RED deployment siblings: a run recording 1000 one-number nested calls moved ${many} tape words a call, ${few} at 100; replay: sweep ended`,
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
        `growth: RED deployment loaded: a run of 100 nested calls over two modules handed ${hundred} bytes a call, ${ten} at 10; replay: sweep ended`,
      );
      return { pairs: 1, failed: 1 };
    }
    const [some, more] = [await new Replay(SEED).swarmed(10), await new Replay(SEED).swarmed(100)];
    print(
      `growth: deployment nested calls 10 -> 100 started together: ${some} -> ${more} reserve sums a call`,
    );
    if (more > SLACK * some) {
      print(
        `growth: RED deployment swarmed: 100 nested calls started together added ${more} reserve sums a call, ${some} at 10; replay: sweep ended`,
      );
      return { pairs: 1, failed: 1 };
    }
    const builders = Builders.counted();
    if (typeof builders === "string") {
      print(`growth: RED deployment builders: ${builders}; replay: sweep ended`);
      return { pairs: 0, failed: 1 };
    }
    print(
      `growth: deployment builders: convex-js's range ${builders.bounds} bounds, filter ${builders.tree} terms decoded as built`,
    );
    const failures = [
      ...(await new Replay(SEED).spent()),
      ...(await new Replay(SEED).rewritten()),
      ...(await new Replay(SEED).ended()),
      ...(await new Replay(SEED).skimmed()),
      ...(await new Replay(SEED).topped()),
      ...(await new Replay(SEED).journaled()),
      ...(await new Replay(SEED).exhausted()),
      ...(await new Replay(SEED).cut()),
      ...(await new Replay(SEED).overflown()),
      ...(await new Replay(SEED).aliased()),
      ...(await new Replay(SEED).retried()),
      ...(await new Replay(SEED).repeated()),
    ];
    for (const failure of failures)
      print(
        `growth: RED deployment ended: ${failure.check}: ${failure.message}; replay: sweep ended`,
      );
    return { pairs: 0, failed: failures.length };
  }

  /** What a nested call hands the function it calls: every input a run again reads
   * ({@link Replay.drawn}), as the call took it ({@link Replay.copied}), the limits it is handed
   * ({@link Replay.capped}), the call it may still start past one ({@link Replay.overspent}), one
   * sent too much ({@link Replay.oversent}), a record sent again once a row it names was inserted
   * ({@link Replay.respelled}), one whose differences hide a logged row
   * ({@link Replay.lowered}), another component's function it calls or schedules at
   * its limit ({@link Replay.parted}), a write giving the system's field a value
   * ({@link Replay.strayed}), the rows it has read ({@link Replay.reread}), the
   * meter a stale one runs on
   * ({@link Replay.staled}), the writes it must seat
   * ({@link Replay.seated}), a write its nested call alone makes ({@link Replay.relayed}), and defer ({@link Replay.deferred}), the room rows it writes alone
   * ({@link Replay.lodged}), the envelopes it leaves ({@link Replay.enveloped}), the identity read
   * it hands back ({@link Replay.knowing}), what it may return ({@link Replay.bounded}), and what a client
   * tells its application while its provider waits on another account ({@link Waited}), when a
   * page is told its mutation was taken ({@link Told}), and whom a staged call's stamp names ({@link Bearer}). */
  static async nested(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const failures = [
      ...(await new Replay(SEED).drawn()),
      ...(await new Replay(SEED).copied()),
      ...(await new Replay(SEED).capped()),
      ...(await new Replay(SEED).overspent()),
      ...(await new Replay(SEED).oversent()),
      ...(await new Replay(SEED).respelled()),
      ...(await new Replay(SEED).lowered()),
      ...(await new Replay(SEED).parted()),
      ...(await new Replay(SEED).strayed()),
      ...(await new Replay(SEED).reread()),
      ...(await new Replay(SEED).staled()),
      ...(await new Replay(SEED).seated()),
      ...(await new Replay(SEED).relayed()),
      ...(await new Replay(SEED).lodged()),
      ...(await new Replay(SEED).enveloped()),
      ...(await new Replay(SEED).knowing()),
      ...(await new Replay(SEED).bounded()),
      ...(await new Passed().run()).map((message) => ({ check: "passed", message })),
      ...(await new Named().run()).map((message) => ({ check: "named", message })),
      ...(await new Waited().run()).map((message) => ({ check: "waited", message })),
      ...(await new Told().run(Replay.listed(TOLD) !== undefined)).map((message) => ({
        check: "told",
        message,
      })),
      ...new Bearer()
        .run(Replay.listed(BEARER) !== undefined)
        .map((message) => ({ check: "bearer", message })),
    ];
    for (const reads of [0, 1, 2])
      for (const refused of [undefined, 0, 1, 2])
        failures.push(...(await new Replay(SEED).deferred(3, reads, refused)).failures);
    failures.push(...(await new Replay(SEED).crossed()));
    failures.push(...(await new Replay(SEED).strewed()));
    const walked = async (n: number): Promise<[number, number]> => {
      const run = await new Replay(SEED).deferred(n, n, 0);
      failures.push(...run.failures);
      return [run.walked, n];
    };
    const judged = new Judged([await walked(10)], [await walked(100)]);
    if (judged.red)
      failures.push({
        check: "refused",
        message: `a run catching 10 -> 100 reads past a refused first of as many deferred patches walked ${judged.small} -> ${judged.big} of them, ${judged.growth.toFixed(2)}x a read`,
      });
    for (const failure of failures)
      print(
        `growth: RED deployment nested: ${failure.check}: ${failure.message}; replay: sweep nested`,
      );
    return { pairs: 0, failed: failures.length };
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
          `growth: RED deployment page chunks: at ${rows} rows ${chunks.check}: ${chunks.message}; replay: sweep chunked`,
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

  /** docs/spec/queries/pagination.yaml, Asked: a held page keeps its end while rows past it are
   * deleted, so the reads its reruns take a deleted row stay within {@link SLACK} of themselves
   * from 10 to 100 deletes. */
  static async spanned(
    this: void,
    _found: (red: Red) => void,
    print: (line: string) => void,
  ): Promise<{ pairs: number; failed: number }> {
    const each: number[] = [];
    for (const moves of [10, 100]) {
      const reads = await new Replay(SEED).spanned(moves);
      if (typeof reads !== "number") {
        print(
          `growth: RED deployment spanned: ${reads.check}: ${reads.message}; replay: sweep spanned`,
        );
        return { pairs: 0, failed: 1 };
      }
      each.push(reads / moves);
    }
    const [few = 0, many = 0] = each;
    if (many <= SLACK * few) return { pairs: 1, failed: 0 };
    print(
      `growth: RED deployment spanned: a held page's reruns took ${few} reads a deleted row at 10 deletes and ${many} at 100; replay: sweep spanned`,
    );
    return { pairs: 1, failed: 1 };
  }

  /** The items axis of {@link FIELDED}, a list and a tree whose items declare a collaborative
   * kind, over the plain list's and tree's histories at `s` and `10s` items. */
  static async fielded(
    this: void,
    found: (red: Red) => void,
    print: (line: string) => void,
    failures: Set<string> = new Set(),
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
        failures.add(`${name} items`);
        const failure =
          typeof small === "string"
            ? `at ${s}: ${small}`
            : `at ${10 * s}: ${typeof big === "string" ? big : ""}`;
        print(
          `growth: RED deployment ${name} items: the history failed its checks ${failure}; replay: sweep ${name}`,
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
    return `growth: ${tag} ${red.side} ${red.kind} ${red.axis} ${red.op} ${red.counter}: ${fixed(red.small)} a op -> ${fixed(red.big)} (${Number.isFinite(red.growth) ? red.growth.toFixed(1) : "from 0"}x a unit; units ${fixed(red.units[0])} -> ${fixed(red.units[1])}); seed ${red.seed}, replay: sweep ${red.kind} ${red.axis}`;
  }

  /** The sweep over `kinds` and `axes`: every red printed, one line an axis; whether none was. */
  static async sweep(
    this: void,
    kinds: readonly Kind[] = KINDS,
    axes: readonly Axis[] = AXES.map(([axis]) => axis),
    print: (line: string) => void,
  ): Promise<boolean> {
    let reds = 0;
    let known = 0;
    const baseline = new Baseline("deployment");
    const failures = new Set<string>();
    const report = (red: Red): void => {
      const row = baseline.within(red);
      if (row !== undefined) {
        known += 1;
        print(`${Growth.line(red, "listed")}; ${Baseline.line(row)}`);
        return;
      }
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
          failures.add(`${kind} ${axis}`);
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
      const fielded = await Growth.fielded(report, print, failures);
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
      const forged = await Growth.forged(report, print);
      reds += forged.failed;
      const viewed = Growth.viewed(report, print);
      reds += viewed.failed;
      const stored = Growth.stored(report, print);
      reds += stored.failed;
      const sourced = Growth.sourced(report, print);
      reds += sourced.failed;
      const kept = await Growth.kept(report, print);
      reds += kept.failed;
      const rooted = await Growth.rooted(report, print);
      reds += rooted.failed;
      const hosted = await Growth.hosted(report, print);
      reds += hosted.failed;
      reds += (await Growth.retired(report, print)).failed;
      const bundled = await Growth.bundled(report, print);
      reds += bundled.failed;
      const ended = await Growth.ended(report, print);
      reds += ended.failed;
      const nested = await Growth.nested(report, print);
      reds += nested.failed;
      const echoed = await Growth.echoed(report, print);
      reds += echoed.failed;
      const argued = await Growth.argued(report, print);
      reds += argued.failed;
      const disclosed = await Growth.disclosed(report, print);
      reds += disclosed.failed;
      const stamped = await Growth.stamped(print);
      reds += stamped.failed;
      const tallied = await Growth.tallied(report, print);
      reds += tallied.failed;
      reds += (await Growth.refiled(print)).failed;
      reds += (await Growth.marked(print)).failed;
      reds += (await Growth.stamping(print)).failed;
      reds += (await Growth.unnamed(print)).failed;
      reds += (await Growth.placed(print)).failed;
      reds += (await Growth.handed(print)).failed;
      reds += Growth.packed(print).failed;
      reds += (await Growth.derived(print)).failed;
      reds += (await Growth.walked(print)).failed;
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
    const judged =
      kinds.length === KINDS.length && axes.includes("items")
        ? [...kinds, ...FIELDED.map(([name]) => name)]
        : kinds;
    for (const row of baseline.stale(judged, axes, failures)) {
      reds += 1;
      print(
        `growth: RED ${Baseline.line(row)} is no longer red: delete its row from bench/oracle/reds/`,
      );
    }
    print(`growth: deployment ${reds === 0 ? "no red" : `${reds} red`}, ${known} listed`);
    return reds === 0;
  }
}
