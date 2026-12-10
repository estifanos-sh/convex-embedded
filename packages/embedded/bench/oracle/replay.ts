/**
 * One drawn history of a device's calls against the deployment's whole push path, held to plain
 * Convex: each call is the application's `embedded:push` (`server/push.ts`), whose `Call` prepares
 * its records, runs them through the module's real run (`Runs`, `Replays`, `Capture`, `Ledger`)
 * over the {@link App}'s handlers and logs, holds and answers them through the component's own
 * functions, every one run by its registered handler over a {@link Versions} store by the
 * {@link Registry}; a settle is every job the calls scheduled run until none is left. The device
 * is the engine's TypeScript port authoring each held write over its view: the field as the
 * deployment holds it once settled, or seeded from its row where no chunk holds it (a row a
 * record of the call inserted, or one no record named yet), with its call's earlier records
 * applied pending; a push that answers only some of a call's records and names a field unstarted
 * makes the row's value that field's seed, onto which the device keys the records it left again
 * under the row's hosted id, as `crates/remote` does (docs/spec/fields/log.yaml, Unlanded).
 *
 * A seed draws calls of one to four records: inserts (one refused after it wrote), an insert that
 * writes a held field of its row again, edits of a plain or held field of a row an earlier call or
 * an earlier record of the same call inserted (born), each maybe reading the `count` query before
 * or after its write or writing more than its argument (replaced), edits through a nested
 * replicated call reading and writing the caller's row, a nested call stamping the text the
 * call's earlier records left in a plain column (docs/spec/mutations/nested.yaml, Seated), or,
 * first in its call, the text an earlier call's record edited that no settle folded yet
 * (docs/spec/fields/log.yaml, Prepared), an edit
 * of a plain column after a nested query on the stale snapshot, each such nested call's row the
 * next record's of the call as often as not, text typed into a row's text at a position as the
 * handler reads it (`type`), and deletes, born rows among them; calls follow each other settled or
 * not. In half the calls that type into a row's text another client types into it too, after the
 * device built the call's records and before their push holds them (docs/spec/fields/log.yaml,
 * Hosted), a field no write started among them.
 *
 * The judge (principles.NoLoss): every record not drawn to throw is answered `merge` or `head`,
 * and one drawn to throw `rejected` with a typed code; no fold flips a record plain Convex's run
 * applies, for that answer would change and its device keep a `rejected` revision of a write
 * that applied (principles.Deterministic); once settled, every row holds what plain
 * Convex's run of the same records in order leaves, field for field (a rich text's marks painted,
 * every list and tree item's `_id` aside), so a record answered applied whose value its row does
 * not hold is a lost write; no scheduled job fails, and nothing answers `EMBEDDED_INVARIANT`.
 */
import { ConvexError, type Value, convexToJson } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field, PENDING } from "../../src/component/chunked/field";
import { ConvexReads } from "../../src/component/chunked/reads";
import { writerTie } from "../../src/component/chunked/records";
import { digest } from "../../src/component/chunked/version";
import schema from "../../src/component/schema";
import { Lineage } from "../../src/component/sequenced/lineage";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { Hex } from "../../src/lib/digest";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import {
  EMBEDDED_SNAPSHOT_STALE,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  hostedError,
} from "../../src/lib/error";
import { Minted } from "../../src/lib/minted";
import { DocumentSize } from "../../src/lib/size";
import { LIMITS } from "../../src/lib/limits";
import { Id, Writer } from "../../src/sequence/id";
import { Author } from "../../src/sequence/chunk/key";
import type { Edited } from "../../src/sequence/chunk/fold";
import { Row as Chunk } from "../../src/sequence/chunk/op";
import { Fold } from "../../src/sequence/fold/field";
import { Frontier, Row as LogRow } from "../../src/sequence/fold/row";
import { PENDING as UNLANDED } from "../../src/sequence/fold/rows";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { HeldKind } from "../../src/server/held";
import { Packed } from "../../src/server/packed";
import { Paged } from "../../src/server/paged";
import { Transport } from "../../src/server/transport";
import * as sequencer from "../linear/convex/sequencer";
import { Nested } from "../walker/nested";
import {
  App,
  EMPTY,
  HELD,
  HELDS,
  type Held,
  NOTE,
  TEXTS,
  type Viewable,
  mirrored,
  GLOSSES,
  column,
  more,
  stamped,
  typed,
  BLOCKS,
  GRID,
  OUTLINE,
  REFS,
} from "./app";
import { Random } from "./history";
import { Registry } from "./registry";
import type { Applies } from "./applies";
import type { Hashed } from "./hashed";
import { type Ctx, type Doc, type Read, Versions, type Write } from "./store";
import { Costs } from "./costs";
import type { Failure } from "./system";

const EPOCH = 1_700_000_000_000;
const REPLICA = "d1".repeat(16);
/** The settle transport's functions. */
const SETTLES = `${Transport.MODULE}/_settle:`;
/** The settle transport's step minting the rows again once a reset cleared the state. */
const REMINT = `${Transport.MODULE}/_settle:remint`;
/** The writer the replica's held rows go under. */
const WRITER = Hex.encode(Writer.replica(REPLICA).bytes);
/** The other replica of the `behind` shape, whose appends land under the device's records. */
const OTHER = "e2".repeat(16);
/** The `pair` shape's text once a hosted write grew it, and what the other device's record adds
 * over it: together past a document's 1 MiB, each alone within it. */
const GROWN = 600_000;
const ADDED = 500_000;
/** The `beyond` shape's other device's rich text, which its row's settle has not folded, and its
 * record's append over it. */
const SPANNED = 300_000;
const LAGGED = 200_000;
/** The `labeled` shape's held text, which fits a document beside the row's other fields, and its
 * plain label, which does not fit beside it. */
const FILLED = LIMITS.documentBytes - 8_000;
const LABEL = 16_000;
/** The `wait` shape's two other devices' appends, each on {@link GROWN} characters, which fit a
 * document one at a time and not together. */
const POISON = 300_000;
/** A third device, beside {@link OTHER}, of the `wait` shape. */
const THIRD = "f3".repeat(16);
/** What a settle's calls of the `raw` shape carry beside its list's value into the row's fold
 * and out of it: controls, keys and the row's other fields. */
const CROSSED = 64 * 1024;
/** The most job runs one settle takes before it is no settle. */
const JOBS = 400;
/** Past {@link JOBS}, the most job runs a settle takes a row its pushes left logged: its row's
 * settle and its fields' folds, a handful each, never a count that grows with the rows. */
const JOBS_A_ROW = 8;
/** The most characters of rows {@link Replay.holds} sends in one push, well within a push's 16 MiB
 * written; the records a call ends before are sent again, as a device sends them. */
const BORN = 768_000;
/** The keystrokes the `away` shape's device types offline. */
const AWAY = 4;

type Row = Record<string, Value>;
/** A `JSON.stringify` replacer spelling an int64 as Convex's JSON does not, for a log line. */
const int64s = (_: string, each: unknown): unknown =>
  typeof each === "bigint" ? `${each}n` : each;
/** A row a record of the call inserted: its local id, whether its insert throws, and what the
 * record wrote of it. */
interface Born {
  readonly local: string;
  readonly fails: boolean;
  readonly values: Readonly<Record<string, Value>>;
}

/** One record as the device built it. */
interface Sent {
  readonly name:
    | "insert"
    | "born"
    | "edit"
    | "write"
    | "nested"
    | "peek"
    | "glance"
    | "remove"
    | "grow"
    | "large"
    | "type"
    | "note"
    | "split"
    | "join"
    | "link"
    | "relink"
    | "skim"
    | "put"
    | "blind"
    | "parent"
    | "rank"
    | "child"
    | "mirror"
    | "twin"
    | "jot"
    | "span"
    | "twain"
    | "press"
    | "beside"
    | "trim"
    | "pin"
    | "lay"
    | "block"
    | "tag"
    | "label"
    | "relabel"
    | "restore"
    | "keep";
  readonly args: Record<string, Value>;
  readonly counter: number;
  readonly key: string;
  /** Drawn to throw: answered `rejected`. */
  readonly fails: boolean;
  readonly local?: string;
  readonly held: HeldSent[];
  /** Its writes of fields the sequenced log holds (`w`, fields/log.yaml, Written). */
  readonly logged?: readonly LoggedSent[];
  /** The ids it mints past its inserts' (`m`): a written text's characters. */
  readonly minted?: number;
  /** Its clock (`k`) where it is not its counter: past every id its device minted before. */
  readonly clock?: number;
  /** What plain Convex's run of it does to the model's rows. */
  readonly apply: (rows: Map<string, Row>) => void;
  /** Its answer is its shape's to judge: recorded, never failed on. */
  readonly asked?: true;
}

interface LoggedSent {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly row: ArrayBuffer;
  readonly argument?: string;
}

interface HeldSent {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly field: string;
  readonly counter: number;
  readonly rows: { address: string[]; row: ArrayBuffer }[];
  readonly argument?: string;
  readonly pair: Record<string, unknown>;
}

/** A field as the device holds it while it builds a call: its view, and the index its ops go
 * under. */
interface Viewed {
  readonly table: string;
  readonly field: Field;
  readonly own: number;
  readonly stored: boolean;
  readonly seed: Value;
  readonly ref: string;
  readonly rowId: string;
  readonly writer: string;
}

class Stop {
  constructor(readonly failure: Failure) {}
}

/** A viewed field's value on a row holding no key for it. */
const EMPTIES = new Map<string, Value>(Object.entries(EMPTY));
const blank = (field: Viewable): Value => EMPTIES.get(field) ?? "";
const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
const queried = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
const message = (error: unknown): string =>
  error instanceof Error ? `${error.name}: ${error.message}` : JSON.stringify(error);

/** `value` as it must read back: each rich text painted, each tree outlined, every `_id` aside,
 * keys in order. */
const shown = (kind: string, value: Value | undefined): string => {
  const strip = (held: Value | undefined): Value | undefined => {
    if (Array.isArray(held)) return held.map((item) => strip(item) ?? null);
    const fields = Values.object(held);
    if (fields === undefined) return held;
    const out: Record<string, Value> = {};
    for (const key of Object.keys(fields).sort()) {
      const each = key === "_id" ? undefined : strip(fields[key]);
      if (each !== undefined) out[key] = each;
    }
    return out;
  };
  if (kind === "rich") return JSON.stringify(strip(painted(value)));
  if (kind === "tree") return JSON.stringify(strip(Nested.outline(value)));
  if (kind === "object") {
    const fields = Values.object(value) ?? {};
    return JSON.stringify(
      strip({ ...fields, ...(fields.title === "" ? { title: undefined } : {}) }),
    );
  }
  return JSON.stringify(strip(value));
};

/** A rich text's marks painted per char, the latest over an earlier, as maximal runs. */
const painted = (value: Value | undefined): Value => {
  const text = Values.text(Values.get(value, "text"));
  const chars = text.length;
  const keyed = new Map<string, (Value | undefined)[]>();
  for (const mark of Values.items(Values.get(value, "marks"))) {
    const key = Values.text(Values.get(mark, "key"));
    let held = keyed.get(key);
    if (held === undefined) keyed.set(key, (held = Array.from({ length: chars }, () => undefined)));
    const to = Math.min(Number(Values.get(mark, "to")), chars);
    for (let at = Number(Values.get(mark, "from")); at < to; at++)
      held[at] = Values.get(mark, "value") ?? null;
  }
  const marks: Value[] = [];
  for (const [key, held] of [...keyed].sort(([a], [b]) => Values.compare(a, b))) {
    let at = 0;
    while (at < chars) {
      const mark = held[at];
      let end = at + 1;
      while (end < chars && Values.equal(held[end], mark)) end += 1;
      if (mark !== undefined) marks.push({ from: at, key, to: end, value: mark });
      at = end;
    }
  }
  return { marks, text };
};

export interface Replayed {
  readonly failure?: Failure;
  readonly calls: number;
  readonly records: number;
  readonly outcomes: Readonly<Record<string, number>>;
  /** The records a fold flipped after their answers said applied: each a failure. */
  readonly flipped: number;
  /** {@link Costs}: each conflict, crossing and touched failure, one a class. */
  readonly costs: readonly Failure[];
}

/** What the `behind` shape's push of the device's records spent ({@link Replay.behind}). */
export interface Behind {
  readonly failure?: Failure;
  /** The push calls it took until every record was answered. */
  readonly calls: number;
  /** The module's runs, and the bytes of the arguments handed them. */
  readonly runs: number;
  readonly handed: number;
  /** The bytes of the list the other replica landed, as Convex measures them: the row each record's
   * handler reads. */
  readonly listed: number;
}

/** What one push of the `large` shape spent ({@link Replay.large}): what crossed between
 * functions, by name, what its transaction read, and what it hashed. */
export interface Large {
  readonly failure?: Failure;
  readonly pushes: readonly {
    readonly stand: "unstarted" | "started";
    readonly crossed: ReadonlyMap<string, { calls: number; args: number; result: number }>;
    readonly read: { readonly documents: number; readonly bytes: number };
    readonly hashed: {
      readonly bytes: number;
      readonly wholes: number;
      readonly sites: ReadonlyMap<string, number>;
    };
  }[];
}

/** What the `removed` shape left ({@link Replay.removed}): the row's key and the field's render
 * on the deployment once settled. */
export interface Removal {
  readonly failure?: Failure;
  readonly key: string;
  readonly render: string;
}

/** What the `split` shape left ({@link Replay.split}): each record's held verdicts and the first
 * block's order. */
export interface Split {
  readonly failure?: Failure;
  readonly verdicts: readonly string[];
  readonly order: Value;
  /** The bytes the device's push and its settle wrote, by table. */
  readonly written: ReadonlyMap<string, number>;
  /** What crossed each function call of the device's pushes, by name. */
  readonly crossed: ReadonlyMap<string, { calls: number; args: number; result: number }>;
}

/** What the `reset` shape left ({@link Replay.reset}): the documents the reset left of each table
 * a field keys, and the row's text. */
export interface Reset {
  readonly failure?: Failure;
  readonly left: ReadonlyMap<string, number>;
  readonly body: string;
  /** The row's rich text, which the sequenced log holds (docs/spec/sync/reset.md, Folded). */
  readonly rich: string;
}

/** What the `reminted` shape left ({@link Replay.reminted}): every item `_id` read before the
 * reset, those the row holds after it, and what the device's write naming a pre-reset item met. */
export interface Reminted {
  readonly failure?: Failure;
  readonly before: readonly string[];
  readonly after: readonly string[];
  readonly stale: string;
}

/** What one of the shapes of several resets left ({@link Replay.resets}, {@link Replay.revived},
 * {@link Replay.imported}, {@link Replay.clocked}, {@link Replay.refused}): what it saw, and the first failure. */
export interface Resets {
  readonly failure?: Failure;
  readonly said: string;
}

/** What the `wedge` shape left ({@link Replay.wedge}): each write the identity answer denied, its
 * counter and code. */
export interface Wedge {
  readonly failure?: Failure;
  readonly denied: readonly string[];
}

/** What the `unwritten` shape answered ({@link Replay.unwritten}): each record's outcome and code,
 * in order, and the runs its pushes formed. */
export interface Unwritten {
  readonly failure?: Failure;
  readonly answers: readonly string[];
  readonly runs: number;
  readonly body: string;
}

/** What the `child` shape left ({@link Replay.child}): each record's answer, the module runs its
 * push took, and the child row's `n` on the deployment once settled. */
export interface Child {
  readonly failure?: Failure;
  readonly answers: readonly string[];
  readonly runs: number;
  readonly n: Value;
}

/** What the `skipped` shape found ({@link Replay.skipped}): the tables the push's transaction read
 * that a hosted write of the field its record leaves as found, committed past the push's snapshot,
 * wrote, and the tables that write wrote. */
export interface Skipped {
  readonly failure?: Failure;
  readonly answer: string;
  readonly met: readonly string[];
  readonly wrote: readonly string[];
}

/** What the `lagged` shape found ({@link Replay.lagged}): the hosted rows of `props` logged and not
 * folded when the push ran, its record's answer, and the tables the push read that a logged-only
 * hosted write past its snapshot wrote. */
export interface Lagged {
  readonly failure?: Failure;
  readonly answer: string;
  readonly logged: number;
  readonly met: readonly string[];
}

/** What the `faulted` shape left ({@link Replay.faulted}): how often the settle's write threw, the
 * records of the other device a fold flipped, and the code the row's control wedged on, if any. */
export interface Faulted {
  readonly failure?: Failure;
  readonly thrown: number;
  readonly flipped: number;
  readonly wedged?: string;
}

/** What the `holds` shape spent ({@link Replay.holds}): each push's answers (or the error that
 * failed it whole), and over its pushes the calls by function and what their transactions wrote. */
export interface Holds {
  readonly failure?: Failure;
  readonly pushes: readonly { readonly answers: readonly string[]; readonly failed?: string }[];
  readonly crossed: ReadonlyMap<string, number>;
  readonly written: { readonly documents: number; readonly bytes: number };
  /** The most bytes one settle job wrote in its transaction, once every job the pushes left ran
   * and every row was held to plain Convex's run of the records answered applied. */
  readonly settled: number;
  /** The jobs that settle ran, and the rows the pushes left logged for it. */
  readonly jobs: number;
  readonly logged: number;
}

/** What the `planted` shape left ({@link Replay.planted}): the row's tree. */
export interface Planted {
  readonly failure?: Failure;
  readonly nodes: Value;
}

/** What the `torn` shape read ({@link Replay.torn}): the reads, and those whose rich text is not
 * its text by class, with the first of each. */
/** What the `wait` shape saw ({@link Replay.wait}): each case's answers to its `tag` record in
 * order, held first, what `embedded:pull` `owed` answered its row's key, and what its push and
 * resend spent. */
export interface Waited {
  readonly failure?: Failure;
  readonly cases: readonly {
    readonly name: string;
    readonly answers: readonly string[];
    readonly passes: readonly string[];
    readonly spent: string;
  }[];
}

export interface Torn {
  readonly failure?: Failure;
  readonly reads: number;
  readonly torn: ReadonlyMap<string, number>;
  readonly first: ReadonlyMap<string, string>;
}

/** What an `apart` probe counted ({@link Replay.apart}), over its measured pushes: each push's
 * transaction reads, and the reads of one push that another's writes land in, by `table.index`. */
export interface Apart {
  readonly failure?: Failure;
  readonly pushes: number;
  readonly reads: ReadonlyMap<string, number>;
  /** Each push's writes, by table. */
  readonly writes: ReadonlyMap<string, number>;
  readonly met: ReadonlyMap<string, number>;
  /** The reads of a push its round's settle lands in, writing the other fields' documents. */
  readonly settled: ReadonlyMap<string, number>;
}

/** What a `seeks` probe counted ({@link Replay.seeks}): a row's settle after a record writing one
 * of its rich texts, and after one writing all. */
export interface Seeks {
  readonly failure?: Failure;
  readonly one: Settled;
  readonly all: Settled;
}

/** The jobs one settle ran, and the index ranges, documents read and written they spent. */
export interface Settled {
  readonly jobs: number;
  readonly ranges: number;
  readonly documents: number;
  readonly written: number;
}

/** A device's typing into a row's rich texts: each field's last character's id, and the counters
 * of the rows its log holds, by writer. */
class Typed {
  readonly last = new Map<string, Id>();
  readonly seen = new Map<string, Map<string, number>>();
}

export class Replay {
  readonly #app = new App();
  readonly #store = new Versions(
    () => undefined,
    new Map([
      [App.TABLE, App.NUMBER],
      [App.BLOCKS, App.BLOCKS_NUMBER],
      [App.PARENTS, App.PARENTS_NUMBER],
    ]),
    this.#app.indexes,
  );
  readonly #registry = new Registry(this.#store);
  readonly #random: Random;
  /** The rows plain Convex's run of every applied record leaves, by key. */
  readonly #model = new Map<string, Row>();
  /** Each row's hosted id, as its insert's answer named it, by key. */
  readonly #ids = new Map<string, string>();
  /** The held fields of each row the device holds an applied record of that no fold folded yet,
   * which a settle folds: `Field::pending` in `crates/storage`. */
  readonly #unfolded = new Map<string, Set<string>>();
  readonly #offs = { next: 0 };
  readonly #outcomes: Record<string, number> = {};
  /** docs/spec/fields/log.yaml, Hold: the backlog each record's last `held` answer named, by
   * replica and counter, which its resend states. */
  readonly #waited = new Map<string, number>();
  /** What `embedded:pull` `owed` answered each `held` record's row key, in order. */
  readonly #passes: string[] = [];
  readonly #flipped = new Set<number>();
  /** docs/spec/fields/log.yaml, Hold: run once as the next `held` record's wait begins, and
   * once its row's key is answered, before it goes again ({@link wait}). */
  #onHeld: (() => Promise<void>) | undefined;
  #onPassed: (() => Promise<void>) | undefined;
  /** The other device's last counter ({@link lagged}). */
  #others = -1;
  /** The third device's last counter ({@link wait}). */
  #thirds = -1;
  /** The records plain Convex's run applied, by counter. */
  readonly #applied = new Set<number>();
  readonly #origins = new Map<number, string>();
  /** Each answered record's held verdicts, by counter: none where every one applied. */
  readonly #verdicts = new Map<number, string[]>();
  /** Each answered record's outcome, code and refusal, by counter. */
  readonly #answers = new Map<number, string>();
  /** The last counter the device spent: a replica's first record is its push 0. */
  #counter = -1;
  /** The device's clock in the `pins` shape, past every id its records minted. */
  #clock = 1_000;
  #acked = -1;
  #keys = 0;
  #calls = 0;
  #records = 0;
  /** Whether every job a call scheduled ran since the last call. */
  #settled = true;
  /** The row the call's last nested call read, which its next record edits as often as not. */
  #follow: string | undefined;
  #step = 0;
  /** The epoch the device's store replicates, which its pushes name: none until a reset's
   * (docs/spec/sync/reset.md, Pushed). */
  #epoch: string | undefined;
  readonly #log: string[] = [];
  readonly #costs = new Costs(this.#store);

  /** `most`: the calls a run takes at most, fewer than its seed draws where a shrink asks. */
  constructor(
    private readonly seed: number,
    private readonly most = Number.MAX_SAFE_INTEGER,
  ) {
    this.#random = new Random(seed ^ 0x5eed);
    this.#app.register(this.#registry);
  }

  /** {@link Costs}: the operations committed since the last look judged, `records` the push's
   * where the last is one. */
  #cost(records?: readonly Sent[]): void {
    for (const op of this.#registry.costs()) {
      const push = op.name === App.PUSH;
      for (const line of this.#costs.judge(op, this.#step, push, push ? (records?.length ?? 0) : 0))
        this.#say(`cost: ${line}`);
    }
    for (const line of this.#costs.conflicts(this.#step)) this.#say(`cost: ${line}`);
  }

  get lines(): readonly string[] {
    return this.#log;
  }

  #say(line: string): void {
    this.#log.push(`  [${this.#step}] ${line}`);
  }

  #fail(check: Failure["check"], text: string): never {
    throw new Stop({ step: this.#step, check, message: text });
  }

  /** The history run. */
  async run(): Promise<Replayed> {
    return await this.#quiet(async () => await this.#run());
  }

  /**
   * The `behind` check's shape (`bench/behind.ts`) over the whole push path: a row inserted and
   * settled, the device's `records` appends to its list (`grow`) over its view of it, another
   * replica's `rows` appends landed and settled under them, then the device's records pushed until
   * every one is answered and settled, the row held to plain Convex's run of the same records.
   */
  async behind(records: number, rows: number): Promise<Behind> {
    return await this.#quiet(async () => {
      const key = this.#key();
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          const inserted = this.#sent(
            "insert",
            { key },
            this.#counter,
            key,
            false,
            [],
            local,
            (held) => {
              held.set(key, { ...EMPTY, key });
            },
          );
          await this.#push([inserted]);
          await this.#settle();
        });
        const views = new Map<string, Viewed>();
        const viewed = await this.#view(key, "items", new Map(), views);
        const sent: Sent[] = [];
        for (let at = 0; at < records; at += 1) {
          this.#counter += 1;
          const k = `a${at}`;
          const value = [...Values.items(await viewed.field.render()), { k }];
          const held = [await this.#held(viewed, "items", value, this.#counter, true)];
          sent.push(
            this.#sent("grow", { key, k }, this.#counter, key, false, held, undefined, (model) => {
              const row = model.get(key);
              if (row !== undefined)
                model.set(key, { ...row, items: [...Values.items(row.items), { k }] });
            }),
          );
        }
        let listed = 0;
        await this.#guard(async () => {
          const other = await this.#view(key, "items", new Map(), new Map(), OTHER);
          const items = [...Values.items(await other.field.render())];
          for (let at = 0; at < rows; at += 1) items.push({ k: `b${at}` });
          listed = DocumentSize.value(items);
          const held = [await this.#held(other, "items", items, 0)];
          const landed = this.#sent(
            "edit",
            { key, field: "items", value: items },
            0,
            key,
            false,
            held,
            undefined,
            (model) => {
              const row = model.get(key);
              if (row !== undefined) model.set(key, { ...row, items });
            },
          );
          await this.#push([landed], OTHER);
          await this.#settle();
        });
        const before = this.#registry.handed.get(App.RUN) ?? { calls: 0, bytes: 0 };
        let calls = 0;
        await this.#guard(async () => {
          let left = sent;
          for (; left.length > 0; calls += 1) {
            if (calls >= records)
              this.#fail("threw", `the device's ${left.length} records never answered`);
            const { answered, unstarted } = await this.#push(left);
            left = await this.#rekey(left.slice(answered), unstarted);
          }
          await this.#settle();
        });
        const after = this.#registry.handed.get(App.RUN) ?? { calls: 0, bytes: 0 };
        return {
          calls,
          runs: after.calls - before.calls,
          handed: after.bytes - before.bytes,
          listed,
        };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, calls: 0, runs: 0, handed: 0, listed: 0 };
        throw error;
      }
    });
  }

  /**
   * The live `nested` check's `large` stage (`bench/nested.ts`) over the whole push path: `rows`
   * rows each inserted holding a text of `text` characters, then one record of `notes:large`
   * writing the first `writes` texts and the first again through a nested call, pushed and settled
   * twice, its fields unstarted and then started; each push counted while `hashed` is open.
   */
  async large(text: number, rows: number, writes: number, hashed: Hashed): Promise<Large> {
    return await this.#quiet(async () => {
      const pushes: Large["pushes"][number][] = [];
      try {
        const keys: string[] = [];
        await this.#guard(async () => {
          for (let n = 0; n < rows; n += 1) {
            const key = this.#key();
            keys.push(key);
            const local = this.#local();
            this.#counter += 1;
            const value = String.fromCharCode(0x61 + (n % 26)).repeat(text);
            await this.#push([
              this.#sent(
                "born",
                { key, field: "body", value },
                this.#counter,
                key,
                false,
                [],
                local,
                (model) => {
                  model.set(key, { ...EMPTY, key, body: value });
                },
              ),
            ]);
          }
          await this.#settle();
        });
        for (const stand of ["unstarted", "started"] as const)
          await this.#guard(async () => {
            const views = new Map<string, Viewed>();
            this.#counter += 1;
            const counter = this.#counter;
            const values = new Map<string, string>();
            const held: HeldSent[] = [];
            for (const [n, key] of keys.slice(0, writes).entries()) {
              const viewed = await this.#view(key, "body", new Map(), views);
              const read = Values.text(await viewed.field.render());
              const value = n === 0 ? `${read}!?` : `${read}!`;
              values.set(key, value);
              held.push(await this.#held(viewed, "body", value, counter, true));
            }
            const first = keys[0] ?? "";
            const record = this.#sent(
              "large",
              { keys, writes },
              counter,
              first,
              false,
              held,
              undefined,
              (model) => {
                for (const [key, value] of values) {
                  const row = model.get(key);
                  if (row !== undefined)
                    model.set(key, {
                      ...row,
                      body: value,
                      n: Number(row.n) + (key === first ? 2 : 0),
                    });
                }
              },
            );
            const crossed = new Map<string, { calls: number; args: number; result: number }>();
            this.#registry.crossings = crossed;
            const [bytes, wholes] = [hashed.bytes, hashed.wholes];
            hashed.sites.clear();
            const { answered } = await this.#push([record]);
            this.#registry.crossings = undefined;
            if (answered !== 1) this.#fail("threw", `the large record answered ${answered}`);
            const used = this.#registry.used;
            pushes.push({
              stand,
              crossed,
              read: { documents: used?.documentsRead ?? 0, bytes: used?.bytesRead ?? 0 },
              hashed: {
                bytes: hashed.bytes - bytes,
                wholes: hashed.wholes - wholes,
                sites: new Map(hashed.sites),
              },
            });
            await this.#settle();
          });
        return { pushes };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, pushes };
        throw error;
      }
    });
  }

  /**
   * `writes.length` records of `notes:large` over rows each inserted holding a text of `text`
   * characters, record `k` writing the held text of the `writes[k]` rows after those the records
   * before it wrote, or (`same`) the first `writes[k]` rows, built over the device's views and
   * pushed in one call, or (`alone`) each in a
   * push of its own, the views read again settled before each: each push's answers, the calls by
   * function and what the pushes' transactions wrote, which a call's hold of its records' rows
   * writes beside their runs, then settled, every row held to plain Convex's run of the records
   * answered applied (docs/spec/fields/log.yaml, Hold;
   * docs/spec/runtime/limits/transactions.yaml, Replay). `born` records, sent in the last push
   * after the held ones, each insert a row holding a rich text of `text` characters, which the
   * device writes as the field's log (`w`) and the call's birth folds after its hold
   * (docs/spec/fields/log.yaml, Born).
   */
  async holds(
    text: number,
    writes: readonly number[],
    alone: boolean,
    same = false,
    born = 0,
  ): Promise<Holds> {
    return await this.#quiet(async () => {
      const pushes: { answers: string[]; failed?: string }[] = [];
      const crossed = new Map<string, number>();
      const written = { documents: 0, bytes: 0 };
      try {
        const keys: string[] = [];
        const rows = same ? Math.max(0, ...writes) : writes.reduce((sum, each) => sum + each, 0);
        await this.#guard(async () => {
          let born: Sent[] = [];
          for (let n = 0; n < rows; n += 1) {
            const key = this.#key();
            keys.push(key);
            const local = this.#local();
            this.#counter += 1;
            const value = String.fromCharCode(0x61 + (n % 26)).repeat(text);
            born.push(
              this.#sent(
                "born",
                { key, field: "body", value },
                this.#counter,
                key,
                false,
                [],
                local,
                (model) => {
                  model.set(key, { ...EMPTY, key, body: value });
                },
              ),
            );
            if ((born.length + 1) * text <= BORN && n + 1 < rows) continue;
            while (born.length > 0) born = born.slice((await this.#push(born)).answered);
          }
          await this.#settle();
        });
        const sent: Sent[] = [];
        let views = new Map<string, Viewed>();
        let from = 0;
        for (const count of writes) {
          if (alone) views = new Map();
          if (alone && !this.#settled) await this.#settle();
          const owned = keys.slice(same ? 0 : from, from + count);
          if (!same) from += count;
          this.#counter += 1;
          const counter = this.#counter;
          const held: HeldSent[] = [];
          const values = new Map<string, string>();
          for (const [n, key] of owned.entries()) {
            const viewed = await this.#view(key, "body", new Map(), views);
            const read = Values.text(await viewed.field.render());
            const value = n === 0 ? `${read}!?` : `${read}!`;
            values.set(key, value);
            held.push(await this.#held(viewed, "body", value, counter, true));
          }
          const first = owned[0] ?? "";
          const record = this.#sent(
            "large",
            { keys: owned, writes: count },
            counter,
            first,
            false,
            held,
            undefined,
            (model) => {
              for (const [key, value] of values) {
                const row = model.get(key);
                if (row !== undefined)
                  model.set(key, {
                    ...row,
                    body: value,
                    n: Number(row.n) + (key === first ? 2 : 0),
                  });
              }
            },
          );
          if (!alone) {
            sent.push(record);
            continue;
          }
          pushes.push(await this.#counted([record], crossed, written));
          this.#settled = false;
        }
        for (let n = 0; n < born; n += 1) {
          const key = this.#key();
          this.#counter += 1;
          const counter = this.#counter;
          const local = this.#local();
          const value = { marks: [], text: String.fromCharCode(0x61 + (n % 26)).repeat(text) };
          const writer = Writer.replica(REPLICA);
          const row = new LogRow(writer, counter + 1, 0, new Frontier([]), [
            {
              path: [],
              form: {
                kind: "insert",
                left: undefined,
                right: undefined,
                side: "right",
                first: new Id(writer, counter + 1),
                text: value.text,
              },
            },
          ]);
          const record = {
            ...this.#sent(
              "born",
              { key, field: "rich", value },
              counter,
              key,
              false,
              [],
              local,
              (model) => {
                model.set(key, { ...EMPTY, key, rich: value });
              },
            ),
            logged: [
              {
                table: App.TABLE,
                rowId: local,
                field: "rich",
                row: buffer(row.encode()),
                argument: "value",
              },
            ],
            minted: 1 + value.text.length,
          };
          if (alone) pushes.push(await this.#counted([record], crossed, written));
          else sent.push(record);
        }
        if (!alone) pushes.push(await this.#counted(sent, crossed, written));
        this.#settled = false;
        this.#registry.jobBytes = 0;
        const logged = new Set(this.#store.docs("chunkRows").map((row) => row.rowId)).size;
        let jobs = 0;
        await this.#guard(async () => {
          jobs = await this.#settle(JOBS + JOBS_A_ROW * logged);
        });
        return { pushes, crossed, written, settled: this.#registry.jobBytes, jobs, logged };
      } catch (error) {
        if (error instanceof Stop)
          return {
            failure: error.failure,
            pushes,
            crossed,
            written,
            settled: 0,
            jobs: 0,
            logged: 0,
          };
        throw error;
      }
    });
  }

  /** One push of `records` as {@link holds} counts it, the error that failed it whole kept. */
  async #counted(
    records: readonly Sent[],
    crossed: Map<string, number>,
    written: { documents: number; bytes: number },
  ): Promise<{ answers: string[]; failed?: string }> {
    const crossings = new Map<string, { calls: number; args: number; result: number }>();
    this.#registry.crossings = crossings;
    try {
      await this.#push(records);
      written.documents += this.#registry.used?.documentsWritten ?? 0;
      written.bytes += this.#registry.used?.bytesWritten ?? 0;
    } catch (error) {
      if (error instanceof Stop) throw error;
      return { answers: [], failed: message(error) };
    } finally {
      this.#registry.crossings = undefined;
      for (const [name, { calls }] of crossings)
        crossed.set(name, (crossed.get(name) ?? 0) + calls);
    }
    return { answers: records.map(({ counter }) => this.#answers.get(counter) ?? "unanswered") };
  }

  /**
   * The live `removed` check's last stage (`bench/removed.ts`) over the whole push path: a row a
   * hosted run inserted holding an optional held text, which the device writes again over its view
   * and pushes, settled or not (`stand`) before a hosted run removes it. Settled, the removal, the
   * later to commit, stands: the row holds no key and the field renders the empty value. Unsettled,
   * the hosted run's `S` holds no other writer's unfolded row (docs/spec/fields/log.yaml, Hosted), so
   * the device's insert beside the removal is left: the row and the field both hold it
   * (docs/spec/fields/log.yaml, Removed). The device's push is its writer's first and stamps the
   * state, which no call stamped before: its view, read before that stamp, stands under the epoch
   * the stamp begins (docs/spec/fields/log.yaml, Behind).
   */
  async removed(stand: "settled" | "unsettled"): Promise<Removal> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const left = async (): Promise<{ key: string; render: string }> => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        const ref = Lineage.ref(App.TABLE, this.#ids.get(key) ?? "", NOTE);
        const render = await this.#store.read(this.#store.now, async (ctx) => {
          const field = await Field.open(queried(ctx), ref, this.#kind(NOTE));
          return field === undefined ? "unstarted" : JSON.stringify(await field.render());
        });
        return {
          key:
            doc === undefined || !Object.hasOwn(doc, NOTE) ? "absent" : JSON.stringify(doc[NOTE]),
          render,
        };
      };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, value: "written", insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await this.#settle();
          this.#counter += 1;
          const viewed = await this.#view(key, NOTE, new Map(), new Map());
          const value = "written and pushed";
          const held = [await this.#held(viewed, NOTE, value, this.#counter)];
          let sent = [
            this.#sent(
              "note",
              { key, value },
              this.#counter,
              key,
              false,
              held,
              undefined,
              () => {},
            ),
          ];
          for (let pushes = 0; sent.length > 0; pushes += 1) {
            if (pushes >= 8) this.#fail("threw", "the device's write never answered");
            const { answered, unstarted } = await this.#push(sent);
            sent = await this.#rekey(sent.slice(answered), unstarted);
          }
          if (stand === "settled") await this.#settle();
          await this.#registry.mutation("notes:note", { key });
          this.#say(`hosted removal of ${key}'s note, the device's write ${stand}`);
          await this.#settle();
          const { key: stood, render } = await left();
          const beside = stand === "unsettled" ? JSON.stringify(" and pushed") : undefined;
          if (
            beside === undefined
              ? stood !== "absent" || (render !== "unstarted" && render !== '""')
              : stood !== beside || render !== beside
          )
            this.#fail(
              "lost",
              `the hosted removal of ${key}'s note after the device's write (${stand}): the row holds ${stood}, the field renders ${render}`,
            );
        });
        return await left();
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...(await left()) };
        throw error;
      }
    });
  }

  /**
   * An editor's Enter (`demos/notes/convex/blocks.ts`, `split`) over the whole push path: a block
   * whose order a hosted run's two splits filled, settled, then one call of `splits` records, the
   * first inserting a block after the order's first and each later one after the block the record
   * before it inserted, each placing it in the held `order` as the device's view renders that, by
   * the id the device minted for it (docs/spec/fields/lineage.yaml, Held). Plain Convex's handler
   * places the id its insert returned, the same row, so every record applies, none answered
   * replaced (docs/spec/fields/lineage.yaml, Respelled), and the order holds the new blocks by
   * their hosted ids where the device placed them. `filled` more hosted splits fill the order
   * between its two first blocks; where `named`, each record names the block it goes after by id, the
   * one the record before it inserted, as `papers:insert` does, so each runs alone. What crossed
   * each function call of the device's pushes is counted, and the records `applies` counts their
   * chunk fields applying.
   */
  async split(splits: number, filled = 0, named = false, applies?: Applies): Promise<Split> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const order = (): Value =>
        Registry.value(
          this.#store.docs(App.BLOCKS).find((each) => each.key === key)?.order ?? null,
        );
      const hosted = (named: string): string => {
        const doc = this.#store.docs(App.BLOCKS).find((each) => each.key === named);
        if (doc === undefined) this.#fail("threw", `no block ${named}`);
        return String(doc._id);
      };
      const verdicts: string[] = [];
      const written = new Map<string, number>();
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:block", { key });
          const rowId = hosted(key);
          this.#ids.set(key, rowId);
          const first = this.#key();
          const middle = Array.from({ length: filled }, () => this.#key());
          const last = this.#key();
          for (const each of [first, ...middle, last])
            await this.#registry.mutation("notes:split", { key: each, into: key });
          for (const each of [first, ...middle, last]) this.#ids.set(each, hosted(each));
          await this.#settle();
          const viewed = await this.#block(rowId);
          const sent: Sent[] = [];
          const placed: string[] = [];
          let after = first;
          let anchor = hosted(first);
          for (let at = 0; at < splits; at += 1) {
            this.#counter += 1;
            const local = this.#local(App.BLOCKS);
            const next = this.#key();
            placed.push(next);
            const value = [...Values.items(await viewed.field.render())];
            value.splice(value.indexOf(anchor) + 1, 0, local);
            const held = [await this.#held(viewed, "order", value, this.#counter, true)];
            sent.push(
              this.#sent(
                "split",
                named
                  ? { key: next, into: key, after, placed: anchor }
                  : { key: next, into: key, after },
                this.#counter,
                next,
                false,
                held,
                local,
                () => {},
              ),
            );
            after = next;
            anchor = local;
          }
          const before = new Map(this.#store.written);
          let left = sent;
          this.#registry.crossings = crossed;
          applies?.open();
          try {
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", "the device's splits never answered");
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          } finally {
            applies?.close();
            this.#registry.crossings = undefined;
          }
          await this.#settle();
          for (const [table, bytes] of this.#store.written)
            if (bytes !== (before.get(table) ?? 0))
              written.set(table, bytes - (before.get(table) ?? 0));
          for (const record of sent) {
            const each = this.#verdicts.get(record.counter) ?? [];
            verdicts.push(...record.held.map((_, at) => each[at] ?? "applied"));
          }
          this.#say(
            `${splits} split(s) of ${key}: ${verdicts.join(" ")}; order ${JSON.stringify(order())}`,
          );
          if (verdicts.some((verdict) => verdict !== "applied"))
            this.#fail(
              "refused",
              `${splits} split(s) naming the rows they insert: ${verdicts.join(" ")}, plain Convex applies each`,
            );
          const want = [first, ...placed, ...middle, last].map(
            (each) => this.#ids.get(each) ?? each,
          );
          const render = await this.#store.read(this.#store.now, async (ctx) => {
            const field = await Field.open(
              queried(ctx),
              Lineage.ref(App.BLOCKS, rowId, "order"),
              this.#app.order,
            );
            return field === undefined ? undefined : await field.render();
          });
          for (const [what, held] of [
            ["row", order()],
            ["field", render ?? order()],
          ] as const)
            if (!Values.equal(held, want))
              this.#fail(
                "lost",
                `the block's order ${what} holds ${JSON.stringify(held)}, plain Convex ${JSON.stringify(want)}`,
              );
        });
        return { verdicts, order: order(), written, crossed };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, verdicts, order: order(), written, crossed };
        throw error;
      }
    });
  }

  /**
   * An editor's Enter, Backspace and Enter again over the whole push path, one call of three
   * records in one run: the first inserts a block after the order's first, which its handler
   * places by its hosted id (docs/spec/fields/lineage.yaml, Respelled); the second takes that
   * block out of the order, its ops deleting the item the device minted, which the first's
   * correction already replaced, so its `S + ops` renders other than it was prepared and it is
   * corrected to what its handler wrote; the third inserts another block after the first, past
   * that correction. Plain Convex's order holds the third block alone between the first and last.
   */
  async joined(): Promise<Split> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const order = (): Value =>
        Registry.value(
          this.#store.docs(App.BLOCKS).find((each) => each.key === key)?.order ?? null,
        );
      const hosted = (named: string): string => {
        const doc = this.#store.docs(App.BLOCKS).find((each) => each.key === named);
        if (doc === undefined) this.#fail("threw", `no block ${named}`);
        return String(doc._id);
      };
      const verdicts: string[] = [];
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:block", { key });
          const rowId = hosted(key);
          this.#ids.set(key, rowId);
          const first = this.#key();
          const last = this.#key();
          for (const each of [first, last])
            await this.#registry.mutation("notes:split", { key: each, into: key });
          for (const each of [first, last]) this.#ids.set(each, hosted(each));
          await this.#settle();
          const viewed = await this.#block(rowId);
          const anchor = hosted(first);
          const sent: Sent[] = [];
          const enter = async (): Promise<{ next: string; local: string }> => {
            this.#counter += 1;
            const local = this.#local(App.BLOCKS);
            const next = this.#key();
            const value = [...Values.items(await viewed.field.render())];
            value.splice(value.indexOf(anchor) + 1, 0, local);
            const held = [await this.#held(viewed, "order", value, this.#counter, true)];
            sent.push(
              this.#sent(
                "split",
                { key: next, into: key, after: first },
                this.#counter,
                next,
                false,
                held,
                local,
                () => {},
              ),
            );
            return { next, local };
          };
          const entered = await enter();
          this.#counter += 1;
          const value = Values.items(await viewed.field.render()).filter(
            (each) => each !== entered.local,
          );
          const held = [await this.#held(viewed, "order", value, this.#counter, true)];
          sent.push(
            this.#sent(
              "join",
              { key: entered.next, into: key },
              this.#counter,
              entered.next,
              false,
              held,
              undefined,
              () => {},
            ),
          );
          const placed = (await enter()).next;
          let left = sent;
          this.#registry.crossings = crossed;
          try {
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", "the device's blocks never answered");
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          } finally {
            this.#registry.crossings = undefined;
          }
          await this.#settle();
          for (const record of sent) {
            const each = this.#verdicts.get(record.counter) ?? [];
            verdicts.push(...record.held.map((_, at) => each[at] ?? "applied"));
          }
          this.#say(
            `enter, backspace, enter in ${key}: ${verdicts.join(" ")}; order ${JSON.stringify(order())}`,
          );
          const want = [first, placed, last].map((each) => this.#ids.get(each) ?? each);
          const render = await this.#store.read(this.#store.now, async (ctx) => {
            const field = await Field.open(
              queried(ctx),
              Lineage.ref(App.BLOCKS, rowId, "order"),
              this.#app.order,
            );
            return field === undefined ? undefined : await field.render();
          });
          for (const [what, held] of [
            ["row", order()],
            ["field", render ?? order()],
          ] as const)
            if (!Values.equal(held, want))
              this.#fail(
                "lost",
                `the block's order ${what} holds ${JSON.stringify(held)}, plain Convex ${JSON.stringify(want)}`,
              );
        });
        return { verdicts, order: order(), written: new Map(), crossed };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, verdicts, order: order(), written: new Map(), crossed };
        throw error;
      }
    });
  }

  /**
   * A block's held `cells`, a list of objects each naming a block by id, in one call of two records
   * in one run: the first inserts a block and points the first cell at it, which its handler
   * writes by its hosted id, the cell's `_id` kept, so its correction assigns that cell's `ref`
   * again (docs/spec/fields/lineage.yaml, Respelled; docs/spec/fields/kinds.yaml, Diff); the
   * second points that cell at the order's first block and appends a cell naming its last, its
   * handler writing the new cell without an `_id` (docs/spec/fields/log.yaml, Prepared), past that
   * correction. Plain Convex's cells name the first block, then the last. Where `anew`, the first
   * record's handler writes the cell anew, without its `_id`, so its correction replaces the item
   * and the run ends past it ({@link Runs}): the second is prepared on `S` as that left it.
   */
  async relinked(anew = false): Promise<Split> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const refs = (): Value =>
        Values.items(
          Registry.value(
            this.#store.docs(App.BLOCKS).find((each) => each.key === key)?.cells ?? null,
          ) ?? [],
        ).map((cell) => Values.get(cell, "ref") ?? null);
      const hosted = (named: string): string => {
        const doc = this.#store.docs(App.BLOCKS).find((each) => each.key === named);
        if (doc === undefined) this.#fail("threw", `no block ${named}`);
        return String(doc._id);
      };
      const verdicts: string[] = [];
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          const first = this.#key();
          const last = this.#key();
          for (const each of [key, first, last])
            await this.#registry.mutation("notes:block", { key: each });
          for (const each of [key, first, last]) this.#ids.set(each, hosted(each));
          await this.#registry.mutation("notes:relink", { into: key, to: last });
          await this.#settle();
          const rowId = hosted(key);
          const viewed = await this.#block(rowId, "cells");
          const sent: Sent[] = [];
          this.#counter += 1;
          const local = this.#local(App.BLOCKS);
          const linked = this.#key();
          const cell =
            (ref: string) =>
            (item: Value, at: number): Value => {
              const fields = Values.object(item) ?? {};
              return at === 0 ? { ...fields, ref } : item;
            };
          const pointed = Values.items(await viewed.field.render()).map(cell(local));
          sent.push(
            this.#sent(
              "link",
              anew ? { key: linked, into: key, anew } : { key: linked, into: key },
              this.#counter,
              linked,
              false,
              [await this.#held(viewed, "cells", pointed, this.#counter, true)],
              local,
              () => {},
            ),
          );
          this.#counter += 1;
          const relinked = [
            ...Values.items(await viewed.field.render()).map(cell(hosted(first))),
            { ref: hosted(last) },
          ];
          sent.push(
            this.#sent(
              "relink",
              { into: key, to: first, add: last },
              this.#counter,
              key,
              false,
              [await this.#held(viewed, "cells", relinked, this.#counter, true)],
              undefined,
              () => {},
            ),
          );
          let left = sent;
          this.#registry.crossings = crossed;
          try {
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", "the device's cells never answered");
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          } finally {
            this.#registry.crossings = undefined;
          }
          await this.#settle();
          for (const record of sent) {
            const each = this.#verdicts.get(record.counter) ?? [];
            verdicts.push(...record.held.map((_, at) => each[at] ?? "applied"));
          }
          this.#say(
            `link, relink in ${key}: ${verdicts.join(" ")}; cells ${JSON.stringify(refs())}`,
          );
          const want = [hosted(first), hosted(last)];
          const render = await this.#store.read(this.#store.now, async (ctx) => {
            const field = await Field.open(
              queried(ctx),
              Lineage.ref(App.BLOCKS, rowId, "cells"),
              this.#app.cells,
            );
            return field === undefined
              ? undefined
              : Values.items(await field.render()).map((each) => Values.get(each, "ref") ?? null);
          });
          for (const [what, held] of [
            ["row", refs()],
            ["field", render ?? refs()],
          ] as const)
            if (!Values.equal(held, want))
              this.#fail(
                "lost",
                `the block's cells ${what} name ${JSON.stringify(held)}, plain Convex ${JSON.stringify(want)}`,
              );
        });
        return { verdicts, order: refs(), written: new Map(), crossed };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, verdicts, order: refs(), written: new Map(), crossed };
        throw error;
      }
    });
  }

  /**
   * A shared run whose first record holds its row's text and reads until its transaction has no
   * index range left, a plain edit of another row after it where `shared`, else the record alone
   * (docs/spec/runtime/limits/transactions.yaml, Replay). Its handler's metrics leave what the
   * record still spends past it: its log, the run's log of it where `shared`, and, unless `write`
   * (its handler writing the text, which the call's hold then reads again at no cost, Convex
   * counting a document once a transaction), the hold's read of its row. It applies either way,
   * its log never crossing a limit as its module loads, which would fail the call untyped; the edit
   * after it applies too.
   */
  async unwritten(write: boolean, shared: boolean): Promise<Unwritten> {
    return await this.#quiet(async () => {
      const answers: string[] = [];
      const first = this.#key();
      const second = this.#key();
      const body = (): string =>
        Values.text(
          Registry.value(
            this.#store.docs(App.TABLE).find((each) => each.key === first)?.body ?? "",
          ),
        );
      let before: number | undefined;
      const runs = (): number =>
        before === undefined ? 0 : (this.#registry.handed.get(App.RUN)?.calls ?? 0) - before;
      try {
        await this.#guard(async () => {
          const inserts: Sent[] = [];
          for (const key of [first, second]) {
            const local = this.#local();
            this.#counter += 1;
            inserts.push(
              this.#sent("insert", { key }, this.#counter, key, false, [], local, (model) => {
                model.set(key, { ...EMPTY, key });
              }),
            );
          }
          await this.#push(inserts);
          await this.#settle();
          const viewed = await this.#view(first, "body", new Map(), new Map());
          const value = `${Values.text(await viewed.field.render())}!`;
          this.#counter += 1;
          const held = [await this.#held(viewed, "body", value, this.#counter)];
          const skim = this.#sent(
            "skim",
            { key: first, value, write },
            this.#counter,
            first,
            false,
            held,
            undefined,
            (model) => {
              const row = model.get(first);
              if (write && row !== undefined) model.set(first, { ...row, body: value });
            },
          );
          this.#counter += 1;
          const edit = this.#sent(
            "edit",
            { key: second, field: "n", value: 1 },
            this.#counter,
            second,
            false,
            [],
            undefined,
            (model) => {
              const row = model.get(second);
              if (row !== undefined) model.set(second, { ...row, n: 1 });
            },
          );
          before = this.#registry.handed.get(App.RUN)?.calls ?? 0;
          const sent = shared ? [skim, edit] : [skim];
          let left = sent;
          for (let pushes = 0; left.length > 0; pushes += 1) {
            if (pushes >= sent.length) this.#fail("threw", "the device's records never answered");
            const { answered, unstarted } = await this.#push(left);
            left = await this.#rekey(left.slice(answered), unstarted);
          }
          for (const record of sent) answers.push(this.#answers.get(record.counter) ?? "none");
          if ((answers[0] ?? "").includes("EMBEDDED_"))
            this.#fail(
              "refused",
              `the record whose handler read until its metrics left nothing answered ${answers[0] ?? "nothing"}`,
            );
          await this.#settle();
        });
        return { answers, runs: runs(), body: body() };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, answers, runs: runs(), body: body() };
        throw error;
      }
    });
  }

  /**
   * The live `settled` check's `child minted` stage: offline, a device inserts a parent, a row of a
   * table no collaborative field names, whose log its run defers, sets its number and inserts a
   * child naming it by the id it minted, then pushes the three records in one call; with `between`
   * false the number is left unset. The child's argument names a row an earlier record of the call
   * inserts, so the run binds it to the row that record's replay inserted
   * (docs/spec/mutations/replay.yaml, Runs; docs/spec/storage/ids.md, Behind), however many records
   * of the run stand between them. Plain Convex's run of the three applies each, the child copying
   * the parent's number as the edit left it.
   */
  async child(between: boolean): Promise<Child> {
    return await this.#quiet(async () => {
      const parent = this.#key();
      const key = this.#key();
      const answers: string[] = [];
      const before = this.#registry.handed.get(App.RUN)?.calls ?? 0;
      const runs = (): number => (this.#registry.handed.get(App.RUN)?.calls ?? 0) - before;
      const n = (): Value =>
        Registry.value(this.#store.docs(App.TABLE).find((each) => each.key === key)?.n ?? null);
      try {
        await this.#guard(async () => {
          const local = this.#local(App.PARENTS);
          this.#counter += 1;
          const sent: Sent[] = [
            this.#sent(
              "parent",
              { key: parent },
              this.#counter,
              parent,
              false,
              [],
              local,
              () => {},
            ),
          ];
          if (between) {
            this.#counter += 1;
            sent.push(
              this.#sent(
                "rank",
                { key: parent, n: 8 },
                this.#counter,
                parent,
                false,
                [],
                undefined,
                () => {},
              ),
            );
          }
          const minted = this.#local();
          this.#counter += 1;
          sent.push(
            this.#sent(
              "child",
              { parent: local, key },
              this.#counter,
              key,
              false,
              [],
              minted,
              (model) => {
                model.set(key, { ...EMPTY, key, n: between ? 8 : 0 });
              },
            ),
          );
          await this.#push(sent);
          for (const record of sent) answers.push(this.#answers.get(record.counter) ?? "none");
          await this.#settle();
          if (n() !== (between ? 8 : 0))
            this.#fail(
              "lost",
              `the child of a parent its call inserted holds n ${JSON.stringify(n())} on the deployment`,
            );
        });
        return { answers, runs: runs(), n: n() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, answers, runs: runs(), n: n() };
        throw error;
      }
    });
  }

  /**
   * A record naming its row through its text whose handler patches, blind, the row's `props` to the
   * value they hold, which the record does not name (docs/spec/fields/hosted.yaml, Unnamed); another
   * client's hosted write of `props` commits past the push's snapshot and before its commit. Plain
   * Convex's patch reads the row, so its transaction conflicts with that write and its retry leaves
   * the handler's value: the push's transaction reads what that write wrote.
   */
  async skipped(): Promise<Skipped> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let answer = "none";
      let met: string[] = [];
      let wrote: string[] = [];
      const tables = (each: readonly { table: string }[]): string[] => [
        ...new Set(each.map(({ table }) => table)),
      ];
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (model) => {
              model.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const props = { a: "x" };
          await this.#registry.mutation("notes:edit", { key, field: "props", value: props });
          const row = this.#model.get(key);
          if (row !== undefined) this.#model.set(key, { ...row, props });
          this.#settled = false;
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const viewed = await this.#view(key, "body", new Map(), new Map());
          const body = `${Values.text(await viewed.field.render())}!`;
          this.#counter += 1;
          const held = [await this.#held(viewed, "body", body, this.#counter)];
          const blind = this.#sent(
            "blind",
            { id, value: body, props },
            this.#counter,
            key,
            false,
            held,
            undefined,
            () => undefined,
          );
          const at = this.#store.now;
          await this.#push([blind]);
          answer = this.#answers.get(blind.counter) ?? "none";
          const { reads } = this.#store.footprint;
          this.#store.drop(at);
          await this.#registry.mutation("notes:edit", { key, field: "props", value: { a: "y" } });
          const { writes } = this.#store.footprint;
          wrote = tables(writes);
          met = tables(this.#store.overlap(reads, writes));
          if (met.length === 0)
            this.#fail(
              "lost",
              `the push of a record leaving props as found read nothing a hosted write of props past its snapshot wrote (${wrote.join(", ")}), so it commits over that write where plain Convex's patch conflicts and leaves the handler's value`,
            );
        });
        return { answer, met, wrote };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, answer, met, wrote };
        throw error;
      }
    });
  }

  /**
   * {@link skipped} where the row's value lags the field's log (docs/spec/fields/hosted.yaml,
   * Unnamed): a settle's fold of another device's write of `props` failed and narrowed the field's
   * slice, and that device's next write is logged and unfolded, so a hosted write of `props` to
   * `y` is refused its fold and only logged, the row still holding `x`; then a record naming its
   * row through its text patches, blind, `props` to the `x` the row holds. Plain Convex's patch
   * writes `x` last, so `props` settles to `x`. A second row takes the hosted write past the push's
   * snapshot instead: the push's transaction reads what that logged-only write wrote.
   */
  async lagged(): Promise<Lagged> {
    return await this.#quiet(async () => {
      let answer = "none";
      let logged = 0;
      let met: string[] = [];
      const hosted = (ref: string): number =>
        this.#store.docs("chunkRows").filter((row) => row.field === ref && row.hosted !== undefined)
          .length;
      const blind = (key: string, id: string, held: HeldSent[], body: string): Sent =>
        this.#sent(
          "blind",
          { id, value: body, props: { a: "x" } },
          held[0]?.counter ?? this.#counter,
          key,
          false,
          held,
          undefined,
          (model) => {
            const row = model.get(key);
            if (row !== undefined) model.set(key, { ...row, body, props: { a: "x" } });
          },
        );
      try {
        await this.#guard(async () => {
          const key = this.#key();
          const { id, ref, held, body } = await this.#lag(key);
          await this.#registry.mutation("notes:edit", { key, field: "props", value: { a: "y" } });
          const row = this.#model.get(key);
          if (row !== undefined) this.#model.set(key, { ...row, props: { a: "y" } });
          logged = hosted(ref);
          this.#say(`hosted write of ${key}'s props to y: ${logged} hosted row(s) logged unfolded`);
          if (logged === 0)
            this.#fail("threw", "the hosted write of props was folded: no row lags its log");
          const record = blind(key, id, held, body);
          await this.#push([record]);
          answer = this.#answers.get(record.counter) ?? "none";
          await this.#settle();
        });
        await this.#guard(async () => {
          const key = this.#key();
          const { id, ref, held, body } = await this.#lag(key);
          const record = blind(key, id, held, body);
          const at = this.#store.now;
          await this.#push([record]);
          const { reads } = this.#store.footprint;
          this.#store.drop(at);
          await this.#registry.mutation("notes:edit", { key, field: "props", value: { a: "y" } });
          const { writes } = this.#store.footprint;
          if (hosted(ref) === 0)
            this.#fail("threw", "the hosted write of props past the push was folded");
          met = [...new Set(this.#store.overlap(reads, writes).map(({ table }) => table))];
          if (met.length === 0)
            this.#fail(
              "lost",
              `the push of a record leaving props as the row holds it read nothing a logged-only hosted write of props past its snapshot wrote (${[...new Set(writes.map(({ table }) => table))].join(", ")}), so it commits over that write where plain Convex's patch conflicts`,
            );
        });
        return { answer, logged, met };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, answer, logged, met };
        throw error;
      }
    });
  }

  /**
   * {@link lagged}'s row, whose settle's write of the row showing the other device's write throws a
   * fault that refuses no data (docs/spec/fields/log.yaml, Wedged): a stale snapshot three times,
   * which the settle retries at its slice until the write lands, flipping nothing; or an
   * invariant, which wedges the row, its control recording `EMBEDDED_INVARIANT`, and flips nothing
   * either, for no record's data was refused; or a bug, a `TypeError` the render throws before the
   * row's write, which wedges the row the same way.
   */
  async faulted(fault: "stale" | "invariant" | "bug"): Promise<Faulted> {
    return await this.#quiet(async () => {
      let thrown = 0;
      let wedged: string | undefined;
      const other = Hex.encode(Writer.replica(OTHER).bytes);
      const flipped = (): number =>
        this.#store
          .docs("chunkMarkers")
          .filter((marker) => marker.writer === other)
          .reduce((sum, marker) => sum + Values.items(Registry.value(marker.flipped)).length, 0);
      try {
        await this.#guard(async () => {
          const key = this.#key();
          const { id } = await this.#lag(
            key,
            () => {
              thrown += 1;
              if (fault === "bug") return new TypeError(`${key}'s render read a missing value`);
              return fault === "stale"
                ? hostedError(EMBEDDED_SNAPSHOT_STALE, `${key} moved since`)
                : hostedError("EMBEDDED_INVARIANT", `${key}'s render broke`);
            },
            fault === "stale" ? 3 : 1,
            fault === "bug" ? "render" : "write",
          );
          if (fault === "stale") {
            await this.#settle();
            if (flipped() > 0)
              this.#fail("refused", `a stale snapshot under ${key}'s render flipped a record`);
            return;
          }
          const { runs } = await this.#registry.drain(JOBS);
          this.#say(`after the ${fault}, ${runs} job(s)`);
          const control = this.#store
            .docs("rowControls")
            .find((each) => each.table === App.TABLE && each.rowId === id);
          const link: unknown = control?.link;
          const code: unknown = Reflect.get(Object(link), "code");
          wedged = typeof code === "string" ? code : undefined;
          if (flipped() > 0)
            this.#fail("refused", `the ${fault} under ${key}'s render flipped a record`);
          if (wedged !== "EMBEDDED_INVARIANT")
            this.#fail("threw", `the ${fault} under ${key}'s render left the row unwedged`);
        });
        return { thrown, flipped: flipped(), ...(wedged === undefined ? {} : { wedged }) };
      } catch (error) {
        if (error instanceof Stop)
          return {
            failure: error.failure,
            thrown,
            flipped: flipped(),
            ...(wedged === undefined ? {} : { wedged }),
          };
        throw error;
      }
    });
  }

  /** {@link lagged}'s row `key`: a device's insert settled and a hosted write of `props` to `x`;
   * then the device's view of `body` to write over it, and another device's blind write of `props`
   * to `p` its push defers, whose settle throws `refusal` `times` times, at its `site`: the row's
   * write, or the render's measure of the row before it; and its write of `z` over it. */
  async #lag(
    key: string,
    refusal: () => string | Error = () => "Value does not match validator.",
    times = 1,
    site: "write" | "render" = "write",
  ): Promise<{ id: string; ref: string; held: HeldSent[]; body: string }> {
    const local = this.#local();
    this.#counter += 1;
    await this.#push([
      this.#sent("insert", { key }, this.#counter, key, false, [], local, (model) => {
        model.set(key, { ...EMPTY, key });
      }),
    ]);
    await this.#settle();
    await this.#registry.mutation("notes:edit", { key, field: "props", value: { a: "x" } });
    const row = this.#model.get(key);
    if (row !== undefined) this.#model.set(key, { ...row, props: { a: "x" } });
    this.#settled = false;
    await this.#settle();
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
    const viewed = await this.#view(key, "body", new Map(), new Map());
    const found = Values.text(await viewed.field.render());
    const body = `${found}!`;
    this.#counter += 1;
    const held = [await this.#held(viewed, "body", body, this.#counter)];
    const other = await this.#view(key, "props", new Map(), new Map(), OTHER);
    // The other device's records stand on its own view: a blind write of `p` its push defers,
    // then `z` over it.
    this.#others += 1;
    const poison = this.#sent(
      "blind",
      { id, value: found, props: { a: "p" } },
      this.#others,
      key,
      false,
      [{ ...(await this.#held(other, "props", { a: "p" }, this.#others)), argument: "props" }],
      undefined,
      (model) => {
        const was = model.get(key);
        if (was !== undefined) model.set(key, { ...was, props: { a: "p" } });
      },
    );
    const written = { a: "z" };
    this.#others += 1;
    const props = [await this.#held(other, "props", written, this.#others)];
    await this.#push([poison], OTHER);
    this.#settled = false;
    // A settle whose write of the row a validator refuses (a deploy's, since reverted) fails
    // its fold, and its settle narrows the slice (docs/spec/fields/log.yaml, Slice): until
    // the next fold, no fold holds a push's or hosted run's own row.
    let refused = 0;
    const poisoned = (doc: Record<string, unknown>): boolean =>
      doc.key === key && Values.text(Values.get(Registry.value(doc.props ?? null), "a")) === "p";
    const measure = DocumentSize.measure.bind(DocumentSize);
    if (site === "write")
      this.#store.validator = (table, doc) => {
        if (table !== App.TABLE || !poisoned(doc)) return undefined;
        refused += 1;
        return refusal();
      };
    // The render's own code failing before the row's write, as a bug would: the settle's measure of
    // the row it is about to write throws (docs/spec/fields/log.yaml, Wedged).
    else
      Reflect.set(
        DocumentSize,
        "measure",
        (row: Record<string, unknown>, id: number, own?: number) => {
          if (!poisoned(row)) return measure(row, id, own);
          refused += 1;
          const thrown = refusal();
          throw typeof thrown === "string" ? new TypeError(thrown) : thrown;
        },
      );
    try {
      for (let steps = 0; refused < times; steps += 1) {
        if (steps >= JOBS_A_ROW) this.#fail("threw", `no settle of ${key}'s props failed`);
        const failed = await this.#registry.step();
        if (failed !== undefined) this.#fail("threw", `a settle failed whole: ${failed}`);
      }
    } finally {
      this.#store.validator = undefined;
      Reflect.set(DocumentSize, "measure", measure);
    }
    this.#say(`${key}'s props: its settle's write of the row threw ${refused} time(s)`);
    await this.#push(
      [
        this.#sent(
          "edit",
          { key, field: "props", value: written },
          this.#others,
          key,
          false,
          props,
          undefined,
          (model) => {
            const was = model.get(key);
            if (was !== undefined) model.set(key, { ...was, props: written });
          },
        ),
      ],
      OTHER,
    );
    return { id, ref: other.ref, held, body };
  }

  /** The device's view of the block `rowId`'s `name`: settled, the field as the deployment holds
   * it, else seeded from its row. */
  async #block(rowId: string, name: "order" | "cells" = "order"): Promise<Viewed> {
    const kind = name === "order" ? this.#app.order : this.#app.cells;
    const ref = Lineage.ref(App.BLOCKS, rowId, name);
    const doc = this.#store.docs(App.BLOCKS).find((each) => String(each._id) === rowId);
    const seed = Registry.value(doc?.[name] ?? []);
    return await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored = await Field.open(reads, ref, kind);
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.BLOCKS, rowId, name }, kind, seed),
          kind,
          seed,
        );
      if (stored === undefined && (await opened.adopted(seed)).length > 0)
        await opened.finish(opened.control.version.counter + 1);
      await opened.all();
      const own = (await reads.name(ref, WRITER))?.index ?? PENDING;
      return {
        table: App.BLOCKS,
        field: opened,
        own,
        stored: stored !== undefined,
        seed,
        ref,
        rowId,
        writer: WRITER,
      };
    });
  }

  /**
   * A tree a hosted run writes on a row it inserts, each new node naming its parent by its index
   * in the write: the row stores every node under the `_id` its commit assigned and each parent by
   * that `_id` (docs/spec/fields/kinds.yaml, Opaque), so a device reading it places a node under
   * one, and its record applies, the row then holding the device's node under that parent.
   * `blocks`: a list the field log holds, of objects nesting a text, inserted alike: the row holds
   * every item under its `_id` (docs/spec/fields/merge.yaml, Assigned).
   */
  async planted(by: "hosted" | "device", field: "nodes" | "blocks" = "nodes"): Promise<Planted> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const nodes = (): Value => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        return Registry.value(doc?.[field] ?? null);
      };
      const named = (value: Value): string | undefined => {
        const items = Values.items(value);
        const ids = new Set(items.map((node) => Values.get(node, "_id")));
        const unnamed = items.find((node) => typeof Values.get(node, "_id") !== "string");
        if (unnamed !== undefined) return `a node holds no _id: ${JSON.stringify(unnamed)}`;
        const orphan = items.find((node) => {
          const parent = Values.get(node, "parent");
          return parent !== undefined && (typeof parent !== "string" || !ids.has(parent));
        });
        return orphan === undefined
          ? undefined
          : `a parent names no node's _id: ${JSON.stringify(orphan)}`;
      };
      try {
        await this.#guard(async () => {
          const written =
            field === "blocks"
              ? [{ t: "a" }, { t: "b" }]
              : [{ k: "a" }, { k: "b", parent: 0 }, { k: "c", parent: 1 }, { k: "d" }];
          const args = { key, field, value: written };
          if (by === "hosted") {
            await this.#registry.mutation("notes:born", args);
            const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
            if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
            this.#ids.set(key, String(doc._id));
            this.#model.set(key, { ...EMPTY, key, [field]: written });
          } else {
            this.#counter += 1;
            const born = this.#sent(
              "born",
              args,
              this.#counter,
              key,
              false,
              [],
              this.#local(),
              (model) => {
                model.set(key, { ...EMPTY, key, [field]: written });
              },
            );
            let left = [born];
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", "the device's insert never answered");
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          }
          await this.#settle();
          this.#say(`${by} insert of ${key}'s tree; the row holds ${JSON.stringify(nodes())}`);
          const read = named(nodes());
          if (read !== undefined) this.#fail("read", `the ${by} insert's ${field}: ${read}`);
          if (field === "blocks") return;
          const under = Values.items(nodes()).find((node) => Values.get(node, "k") === "b");
          const parent = Values.get(under ?? null, "_id");
          if (typeof parent !== "string") this.#fail("read", "the row holds no node b");
          this.#counter += 1;
          const viewed = await this.#view(key, "nodes", new Map(), new Map());
          const value = [...Values.items(nodes()), { k: "e", parent }];
          const held = [await this.#held(viewed, "nodes", value, this.#counter)];
          let sent = [
            this.#sent(
              "edit",
              { key, field: "nodes", value },
              this.#counter,
              key,
              false,
              held,
              undefined,
              (rows) => {
                const row = rows.get(key);
                if (row !== undefined) rows.set(key, { ...row, nodes: value });
              },
            ),
          ];
          for (let pushes = 0; sent.length > 0; pushes += 1) {
            if (pushes >= 8) this.#fail("threw", "the device's write never answered");
            const { answered, unstarted } = await this.#push(sent);
            sent = await this.#rekey(sent.slice(answered), unstarted);
          }
          await this.#settle();
          const outcome = this.#outcomes;
          this.#say(`the device's node under b; outcomes ${JSON.stringify(outcome)}`);
          if ((outcome.merge ?? 0) !== 1)
            this.#fail("refused", `the device's node under b: ${JSON.stringify(outcome)}`);
          const after = nodes();
          const left = named(after);
          if (left !== undefined) this.#fail("read", `after the device's node: ${left}`);
          const placed = Values.items(after).find((node) => Values.get(node, "k") === "e");
          if (Values.get(placed ?? null, "parent") !== parent)
            this.#fail("lost", `the device's node stands elsewhere: ${JSON.stringify(after)}`);
        });
        return { nodes: nodes() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, nodes: nodes() };
        throw error;
      }
    });
  }

  /**
   * A contract rotation over a window holding an adoption (docs/spec/sync/reset.md, Cleared): a
   * row's text started by a hosted run and settled, written by a plain mutation, then edited by a
   * device's push, whose view logs its adoption of the plain write (docs/spec/fields/log.yaml,
   * Adopted), and the stamp rotated and the reset run before the settle the push scheduled, which
   * the reset waits for, so the device's answered write stands in the row
   * (docs/spec/sync/reset.md, Folded), as does its answered write of the row's rich text, which the
   * sequenced log holds; a second row's rich text, written by the device and the row deleted by a plain
   * mutation before its settle, is collected, its write going with the row, and holds the reset
   * no longer than that collection. A third row's text, written by a hosted run while the reset
   * runs, holds what the run wrote, which the field starts from after it
   * (docs/spec/sync/reset.md, Hosted). The reset leaves no document of any table a
   * field keys; after it the text starts again from the row's value, and two more plain writes,
   * each adopted by a device's push in one window, settle to what plain Convex holds, the field
   * rendering the row's value.
   */
  async reset(): Promise<Reset> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const left = new Map<string, number>();
      const body = (of = key): string => Values.text(this.#model.get(of)?.body ?? "");
      const typing = async (text: string, of = key): Promise<void> => {
        const pos = body(of).length;
        await this.#registry.mutation("notes:type", { key: of, pos, text });
        this.#model.set(of, {
          ...EMPTY,
          ...this.#model.get(of),
          key: of,
          body: typed(body(of), pos, text),
        });
        this.#say(`hosted type ${of} at ${pos}: ${text}`);
      };
      // A plain write appends to what the row holds, which an unfolded edit has not reached yet:
      // the edit merges with it, so plain Convex's row is the model's with the same append.
      const plain = async (text: string): Promise<void> => {
        const id = this.#ids.get(key) ?? "";
        const row = this.#store.docs(App.TABLE).find((each) => each.key === key);
        const value = `${Values.text(Registry.value(row?.body ?? ""))}${text}`;
        await this.#store.write(async (ctx) => {
          await ctx.db.patch(App.TABLE, id, { body: value });
        });
        this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, body: `${body()}${text}` });
        this.#say(`plain write ${key}: ${JSON.stringify(value)}`);
      };
      const counters = new Map<string, number>();
      const edit = async (merged: (row: string) => string, replica = REPLICA): Promise<void> => {
        const counter = (counters.get(replica) ?? -1) + 1;
        counters.set(replica, counter);
        const viewed = await this.#view(key, "body", new Map(), new Map(), replica);
        const view = Values.text(await viewed.field.render());
        const value = merged(view);
        const held = [await this.#held(viewed, "body", value, counter)];
        let sent = [
          this.#sent(
            "edit",
            { key, field: "body", value },
            counter,
            key,
            false,
            held,
            undefined,
            () => undefined,
          ),
        ];
        for (let pushes = 0; sent.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", "the device's write never answered");
          const { answered, unstarted } = await this.#push(sent, replica);
          sent = await this.#rekey(sent.slice(answered), unstarted);
        }
        this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, body: merged(body()) });
        this.#say(
          `device ${replica.slice(0, 2)} edit ${key} over ${JSON.stringify(view)}: ${JSON.stringify(value)}`,
        );
      };
      const rich = (of: string): string =>
        Values.text(Values.get(this.#model.get(of)?.rich ?? null, "text"));
      // A rich text is held by the sequenced log (fieldLog), apart from the text's chunks.
      const append = async (of: string, text: string): Promise<void> => {
        const counter = (counters.get(REPLICA) ?? -1) + 1;
        counters.set(REPLICA, counter);
        const view = Values.text(Values.get(this.#rowValue(of, "rich"), "text"));
        const value = { marks: [], text: `${view}${text}` };
        let sent = [
          this.#sent(
            "edit",
            { key: of, field: "rich", value },
            counter,
            of,
            false,
            [],
            undefined,
            () => undefined,
          ),
        ];
        for (let pushes = 0; sent.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", "the device's write never answered");
          const { answered, unstarted } = await this.#push(sent, REPLICA);
          sent = await this.#rekey(sent.slice(answered), unstarted);
        }
        this.#model.set(of, {
          ...EMPTY,
          ...this.#model.get(of),
          key: of,
          rich: { marks: [], text: `${rich(of)}${text}` },
        });
        this.#say(`device edit ${of}'s rich text over ${JSON.stringify(view)}: appends ${text}`);
      };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await typing("a");
          const during = this.#key();
          await this.#registry.mutation("notes:note", { key: during, insert: true });
          const opened = this.#store.docs(App.TABLE).find((each) => each.key === during);
          if (opened === undefined)
            this.#fail("threw", `the hosted insert of ${during} wrote no row`);
          this.#ids.set(during, String(opened._id));
          this.#model.set(during, { ...EMPTY, key: during });
          await typing("a", during);
          await this.#settle();
          await plain("b");
          await edit((row) => `c${row}`);
          await append(key, "xy");
          const counter = (counters.get(REPLICA) ?? -1) + 1;
          counters.set(REPLICA, counter);
          const put = await this.#put(key, counter);
          this.#model.set(key, {
            ...EMPTY,
            ...this.#model.get(key),
            key,
            rich: { marks: [], text: put },
          });
          const gone = this.#key();
          await this.#registry.mutation("notes:note", { key: gone, insert: true });
          const inserted = this.#store.docs(App.TABLE).find((each) => each.key === gone);
          if (inserted === undefined)
            this.#fail("threw", `the hosted insert of ${gone} wrote no row`);
          this.#ids.set(gone, String(inserted._id));
          this.#model.set(gone, { ...EMPTY, key: gone });
          await append(gone, "y");
          await this.#store.write(async (ctx) => {
            await ctx.db.delete(App.TABLE, this.#ids.get(gone) ?? "");
          });
          this.#model.delete(gone);
          this.#say(`plain delete ${gone}, its rich text's write unfolded`);
          this.#say(`adoptions logged before the rotation: ${this.#store.count("chunkAdoptions")}`);
          await this.#store.write(async (ctx) => {
            const stamp = await ctx.db.query("contracts").first();
            if (stamp === null) this.#fail("threw", "no call stamped the state");
            await ctx.db.patch("contracts", stamp._id, { wire: "rotated" });
          });
          await this.#registry.mutation("contracts:reset", {});
          await typing("z", during);
          for (let slice = this.#store.docs("slices")[0]; slice?.job !== undefined;) {
            const job = this.#store
              .docs("_scheduled_functions")
              .find((each) => each._id === slice?.job);
            if (Reflect.get(Object(job?.state), "kind") !== "pending") break;
            await this.#registry.mutation("steps:reset", {
              stamp: slice.stamp,
              slice: slice.slice,
            });
            const next = this.#store.docs("slices")[0];
            if (next?.slice === slice.slice) break;
            slice = next;
          }
          const waits =
            this.#statusOf("slices") === "parked"
              ? Values.get(Registry.value(this.#store.docs("slices")[0]?.status ?? null), "field")
              : undefined;
          this.#say(
            `reset ran before the settle the push scheduled: ${typeof waits === "string" ? `its slice waits on ${waits}` : "no slice waits"}, ${this.#store.count("chunkAdoptions")} adoption(s) left`,
          );
          const ran = (name: string): number => this.#registry.ran.get(name) ?? 0;
          const [slices, passes] = [ran("steps:reset"), ran("steps:pass")];
          await this.#settle();
          this.#say(
            `the settles ran ${ran("steps:reset") - slices} more slice(s) and ${ran("steps:pass") - passes} pass step(s)`,
          );
          await this.#restored();
          if (this.#statusOf("contracts") === "reset") this.#fail("lost", "the reset never ended");
          this.#epoch = this.#epochBegun();
          counters.clear();
          for (const [table, definition] of Object.entries(schema.tables))
            if ("field" in definition.validator.fields && this.#store.count(table) > 0)
              left.set(table, this.#store.count(table));
          if (left.size > 0)
            this.#fail(
              "lost",
              `the reset left ${[...left].map(([table, docs]) => `${docs} ${table}`).join(", ")}`,
            );
          const written = this.#store.docs(App.TABLE).find((each) => each.key === during);
          const hosted = Values.text(Registry.value(written?.body ?? ""));
          if (hosted !== body(during))
            this.#fail(
              "lost",
              `the hosted write made during the reset left ${JSON.stringify(hosted)}, not ${JSON.stringify(body(during))}`,
            );
          await typing("q", during);
          const held = this.#store.docs(App.TABLE).find((each) => each.key === key);
          const folded = Values.text(Values.get(Registry.value(held?.rich ?? null), "text"));
          if (folded !== rich(key))
            this.#fail(
              "lost",
              `the reset left the rich text ${JSON.stringify(folded)}, its writes fold to ${JSON.stringify(rich(key))}`,
            );
          await typing("d");
          await this.#settle();
          await plain("e");
          await edit((row) => `f${row}`);
          await plain("g");
          await edit((row) => row.replace("abd", "abhd"), OTHER);
          await this.#settle();
          for (const of of [key, during]) {
            const ref = Lineage.ref(App.TABLE, this.#ids.get(of) ?? "", "body");
            const render = await this.#store.read(this.#store.now, async (ctx) => {
              const field = await Field.open(queried(ctx), ref, this.#kind("body"));
              return field === undefined ? undefined : await field.render();
            });
            if (render !== body(of))
              this.#fail(
                "lost",
                `${of}'s field renders ${JSON.stringify(render)}, the row holds ${JSON.stringify(body(of))}`,
              );
          }
        });
        return { left, body: body(), rich: rich(key) };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, left, body: body(), rich: rich(key) };
        throw error;
      }
    });
  }

  /**
   * A reset over a list whose items devices of two writers placed and one retracted
   * (docs/spec/sync/reset.md, Ids): after it the row holds its items in order under `_id`s none
   * read before it, a device's write naming an item by an `_id` read before it, offline across it,
   * is refused `EMBEDDED_INVALID_ARGUMENT` on the device (docs/spec/fields/kinds.yaml, Opaque),
   * which keeps it a rejected revision, and an item a device appends after it takes an `_id` no
   * read before it gave (`lean/Embedded/ResetIds.lean`, `remint_fresh`, `after_fresh`,
   * `stale_refused`).
   */
  async reminted(): Promise<Reminted> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const before = new Set<string>();
      let stale = "none";
      let rotated = false;
      const items = (): Value =>
        Registry.value(this.#store.docs(App.TABLE).find((each) => each.key === key)?.items ?? null);
      const named = (value: Value): string[] =>
        Values.items(value).flatMap((item) => {
          const id = Values.get(item, "_id");
          return typeof id === "string" ? [id] : [];
        });
      const plain = (value: Value): Value[] =>
        Values.items(value).map((item) => ({ k: Values.text(Values.get(item, "k")) }));
      const counters = new Map<string, number>();
      const edit = async (written: (row: Value) => Value, replica = REPLICA): Promise<void> => {
        const counter = (counters.get(replica) ?? -1) + 1;
        counters.set(replica, counter);
        const viewed = await this.#view(key, "items", new Map(), new Map(), replica);
        const value = written(await viewed.field.render());
        const held = [await this.#held(viewed, "items", value, counter)];
        let sent = [
          this.#sent(
            "edit",
            { key, field: "items", value },
            counter,
            key,
            false,
            held,
            undefined,
            () => undefined,
          ),
        ];
        for (let pushes = 0; sent.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", "the device's write never answered");
          const { answered, unstarted } = await this.#push(sent, replica);
          sent = await this.#rekey(sent.slice(answered), unstarted);
        }
        this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, items: plain(value) });
        await this.#settle();
        if (!rotated) for (const id of named(items())) before.add(id);
        this.#say(`device ${replica.slice(0, 2)} wrote ${key}'s list: ${JSON.stringify(items())}`);
      };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await edit(() => [{ k: "a" }, { k: "b" }, { k: "c" }]);
          await edit((row) => [...Values.items(row), { k: "d" }], OTHER);
          await edit((row) => Values.items(row).filter((item) => Values.get(item, "k") !== "b"));
          const old = named(items());
          for (const id of old) before.add(id);
          await this.#store.write(async (ctx) => {
            const row = await ctx.db.query("contracts").first();
            if (row === null) this.#fail("threw", "no call stamped the state");
            await ctx.db.patch("contracts", row._id, { wire: "rotated" });
          });
          rotated = true;
          // No device is connected: a hosted write begins the reset (docs/spec/sync/reset.md,
          // Unreached), and nothing but its own jobs ends it (Minted).
          await this.#registry.mutation("notes:type", { key, pos: 0, text: "x" });
          this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, body: "x" });
          for (let jobs = 0; this.#statusOf("slices") !== "remint"; jobs += 1) {
            if (jobs >= JOBS || !this.#registry.pending)
              this.#fail("lost", "the reset never reached minting the rows again");
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("lost", `a scheduled job failed: ${failed}`);
          }
          const hosted = [
            ...Values.items(items()).filter((item) => Values.get(item, "k") !== "d"),
            { _id: old[2] ?? "", k: "d" },
            { k: "h" },
          ];
          await this.#registry.mutation("notes:edit", { key, field: "items", value: hosted });
          this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, items: plain(hosted) });
          const written = named(items()).filter((id) => before.has(id));
          this.#say(
            `a hosted write naming the row's _ids while they are minted again: ${JSON.stringify(items())}`,
          );
          if (written.length > 0)
            this.#fail(
              "read",
              `a hosted write while the rows are minted again kept ${written.join(", ")}`,
            );
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const steps = (): number => this.#registry.ran.get(REMINT) ?? 0;
          await this.#settle();
          this.#say(`the rows minted again in ${steps()} step(s)`);
          if (steps() !== 1)
            this.#fail("lost", `the rows were minted again in ${steps()} steps, not 1`);
          if (this.#statusOf("contracts") === "reset") this.#fail("lost", "the reset never ended");
          this.#epoch = this.#epochBegun();
          counters.clear();
          const restored = items();
          this.#say(`after the reset the row holds ${JSON.stringify(restored)}`);
          if (JSON.stringify(plain(restored)) !== JSON.stringify(plain(hosted)))
            this.#fail("lost", `the reset left the list ${JSON.stringify(restored)}`);
          const stood = old[0];
          if (stood === undefined) this.#fail("threw", "the list held no item before the reset");
          const viewed = await this.#view(key, "items", new Map(), new Map());
          const offline = [{ _id: stood, k: "z" }, ...Values.items(restored).slice(1)];
          try {
            await this.#held(viewed, "items", offline, 0);
            stale = "applied";
          } catch (error) {
            stale = error instanceof EmbeddedInvalidArgumentError ? error.code : message(error);
          }
          this.#say(`the device's offline write naming ${stood}: ${stale}`);
          const kept = named(restored).filter((id) => before.has(id));
          if (kept.length > 0)
            this.#fail(
              "read",
              `the reset kept _ids read before it: ${kept.join(", ")}; the offline write naming ${stood}: ${stale}`,
            );
          if (stale !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `the device's write naming ${stood}, read before the reset, ${stale === "applied" ? "applied" : `met ${stale}`}`,
            );
          await edit((row) => [...Values.items(row), { k: "e" }]);
          const reused = named(items()).filter((id) => before.has(id));
          if (reused.length > 0)
            this.#fail(
              "read",
              `an item after the reset took an _id read before it: ${reused.join(", ")}`,
            );
        });
        return { before: [...before], after: named(items()), stale };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, before: [...before], after: named(items()), stale };
        throw error;
      }
    });
  }

  /**
   * The live `raw` check's list stage (`bench/linear/large.ts`; docs/spec/sync/drift.yaml, Raw;
   * docs/spec/fields/log.yaml, Parted, Adopted): a row's held {@link GRID}, started by a hosted
   * run, written plainly by an operator, `place` an item of 14 arrays of 8,192 int64s near −2⁶³
   * (its codec past a document's bytes, Convex's measure of it within) at the list's head, past
   * it, or none so large, and its row settled as `fieldlog:kick` settles it; then a device appends
   * an item over the row it reads and its push settles. The row holds the operator's items and the
   * device's after them, as plain Convex's run of the two writes does; a read after each settle
   * where it does not counts under its class. The device's settle hands the list across its calls
   * once into the row's fold and once out of it, {@link CROSSED} bytes beside them at most
   * (docs/spec/fields/log.yaml, Unmoved): Convex carries a call's arguments and answer as its
   * JSON, an int64 an object of its own, under the user timeout of the call that settles.
   */
  async raw(place: "head" | "tail" | "small"): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const large = Array.from({ length: 14 }, (_, at) =>
        Array.from({ length: 8192 }, (_, n) => -(2n ** 63n) + BigInt(at * 8192 + n)),
      );
      const written: Value[] =
        place === "head" ? [large] : place === "tail" ? [[[0n]], large] : [[[0n]]];
      const edited: Value[] = [...written, [[1n]]];
      const grid = (): Value =>
        Registry.value(this.#store.docs(App.TABLE).find((each) => each.key === key)?.grid ?? null);
      const shown = (value: Value): string =>
        JSON.stringify(
          Values.items(value).map((item) =>
            Values.items(item)
              .map((array) => Values.items(array).length)
              .join("+"),
          ),
        );
      const read = (where: string, want: Value): void => {
        reads += 1;
        const held = grid();
        this.#say(`${where}: the row holds ${shown(held)}`);
        if (Values.equal(held, want)) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(where, `holds ${shown(held)}, plain Convex ${shown(want)}`);
      };
      const settle = async (want: Value, what: string): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
        }
        read(`${place} ${what} settled`, want);
      };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          const id = String(doc._id);
          this.#ids.set(key, id);
          await this.#registry.mutation("notes:edit", { key, field: GRID, value: [] });
          await settle([], "hosted");
          await this.#store.write(async (ctx) => {
            await ctx.db.patch(App.TABLE, id, { [GRID]: written });
            await ctx.db.insert("_scheduled_functions", {
              name: `${SETTLES}run`,
              args: { table: App.TABLE, rowId: id },
              scheduledTime: 0,
              // Convex's own `_scheduled_functions` state, spelled as Convex spells it.
              // ast-grep-ignore: no-ing-name-ts
              state: { kind: "pending" },
            });
          });
          await settle(written, "operator");
          const viewed = await this.#view(key, GRID, new Map(), new Map());
          const value = [...Values.items(await viewed.field.render()), [[1n]]];
          this.#counter += 1;
          const counter = this.#counter;
          await this.#push([
            this.#sent(
              "edit",
              { key, field: GRID, value },
              counter,
              key,
              false,
              [await this.#held(viewed, GRID, value, counter)],
              undefined,
              () => undefined,
            ),
          ]);
          this.#say(`edit #${counter} answered ${this.#answers.get(counter) ?? "none"}`);
          const crossings = new Map<string, { calls: number; args: number; result: number }>();
          this.#registry.crossings = crossings;
          try {
            await settle(edited, "device");
          } finally {
            this.#registry.crossings = undefined;
          }
          const sized = (value: Value): number => JSON.stringify(convexToJson(value)).length;
          const crossed = [...crossings.values()].reduce(
            (sum, { args, result }) => sum + args + result,
            0,
          );
          const floor = sized(written) + sized(edited);
          this.#say(
            `${place} device settle: its calls carried ${crossed} B, the list ${sized(written)} B in and ${sized(edited)} B out (${(crossed / floor).toFixed(2)}x): ${[...crossings].map(([name, { calls, args, result }]) => `${name} ${calls} call(s) ${args}+${result} B`).join(", ")}`,
          );
          reads += 1;
          if (crossed > floor + CROSSED) {
            const where = `${place} device settle crossed`;
            torn.set(where, (torn.get(where) ?? 0) + 1);
            first.set(
              where,
              `its calls carried ${crossed} B, ${crossed - floor} B past the list in and out`,
            );
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * {@link reminted} over a list the sequenced log holds, of objects nesting a text, written by
   * hosted runs alone (docs/spec/sync/reset.md, Ids): the `_id`s the row holds after the reset, a
   * hosted write naming an item by an `_id` read before it, and an item appended after it.
   */
  async blocked(): Promise<Reminted> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const before = new Set<string>();
      let stale = "none";
      const blocks = (): Value =>
        Registry.value(
          this.#store.docs(App.TABLE).find((each) => each.key === key)?.blocks ?? null,
        );
      const named = (value: Value): string[] =>
        Values.items(value).flatMap((item) => {
          const id = Values.get(item, "_id");
          return typeof id === "string" ? [id] : [];
        });
      const write = async (value: Value): Promise<void> => {
        await this.#registry.mutation("notes:edit", { key, field: BLOCKS, value });
        await this.#settle();
        this.#say(`hosted write of ${key}'s blocks: ${JSON.stringify(blocks())}`);
      };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:born", {
            key,
            field: BLOCKS,
            value: [{ t: "a" }, { t: "b" }, { t: "c" }],
          });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await this.#settle();
          for (const id of named(blocks())) before.add(id);
          await write([
            ...Values.items(blocks()).filter((item) => Values.get(item, "t") !== "b"),
            { t: "d" },
          ]);
          const old = named(blocks());
          for (const id of old) before.add(id);
          await this.#store.write(async (ctx) => {
            const row = await ctx.db.query("contracts").first();
            if (row === null) this.#fail("threw", "no call stamped the state");
            await ctx.db.patch("contracts", row._id, { wire: "rotated" });
          });
          await this.#registry.mutation("notes:type", { key, pos: 0, text: "x" });
          this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, body: "x" });
          await this.#settle();
          if (this.#statusOf("contracts") === "reset") this.#fail("lost", "the reset never ended");
          const restored = blocks();
          this.#say(`after the reset the row holds ${JSON.stringify(restored)}`);
          const stood = old[0];
          if (stood === undefined) this.#fail("threw", "the list held no block before the reset");
          try {
            await this.#registry.mutation("notes:edit", {
              key,
              field: BLOCKS,
              value: [{ _id: stood, t: "z" }, ...Values.items(restored).slice(1)],
            });
            stale = "applied";
          } catch (error) {
            const text = message(error);
            stale = text.includes("EMBEDDED_INVALID_ARGUMENT")
              ? "EMBEDDED_INVALID_ARGUMENT"
              : `threw ${text}`;
          }
          await this.#settle();
          this.#say(`a write naming ${stood}, read before the reset: ${stale}`);
          const kept = named(restored).filter((id) => before.has(id));
          if (kept.length > 0)
            this.#fail(
              "read",
              `the reset kept _ids read before it: ${kept.join(", ")}; the write naming ${stood}: ${stale}`,
            );
          if (stale !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail("refused", `the write naming ${stood}, read before the reset: ${stale}`);
          await write([...Values.items(blocks()), { t: "e" }]);
          const reused = named(blocks()).filter((id) => before.has(id));
          if (reused.length > 0)
            this.#fail(
              "read",
              `a block after the reset took an _id read before it: ${reused.join(", ")}`,
            );
        });
        return { before: [...before], after: named(blocks()), stale };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, before: [...before], after: named(blocks()), stale };
        throw error;
      }
    });
  }

  /** The state rotated under the deployment, as a release of another contract finds it. */
  async #rotate(): Promise<void> {
    await this.#store.write(async (ctx) => {
      const row = await ctx.db.query("contracts").first();
      if (row === null) this.#fail("threw", "no call stamped the state");
      await ctx.db.patch("contracts", row._id, { wire: "rotated" });
    });
  }

  /** A hosted write of `key`'s text, `body` what it holds after: with no device connected, it
   * begins a reset (docs/spec/sync/reset.md, Unreached) and hands the step minting the rows again
   * (Minted). */
  async #typed(key: string, body: string): Promise<void> {
    await this.#registry.mutation("notes:type", { key, pos: 0, text: "x" });
    this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, body });
  }

  /** The reset's end, or a failure naming what it waits on. */
  #ended(): void {
    if (this.#statusOf("contracts") === "reset")
      this.#fail(
        "lost",
        `the reset never ended: its slice ${JSON.stringify(this.#store.docs("slices")[0] ?? null)}`,
      );
    this.#epoch = this.#epochBegun();
  }

  /** The `status` kind of the component's one `contracts` or `slices` row. */
  #statusOf(table: "contracts" | "slices"): unknown {
    return Values.get(Registry.value(this.#store.docs(table)[0]?.status ?? null), "kind");
  }

  /** The epoch the `contracts` row began, none while a reset runs or before the first. */
  #epochBegun(): string | undefined {
    const status = Registry.value(this.#store.docs("contracts")[0]?.status ?? null);
    const epoch = Values.get(status, "epoch");
    return Values.get(status, "kind") === "begun" && typeof epoch === "string" ? epoch : undefined;
  }

  /**
   * Three resets in sequence over a list devices of two writers, then one, then two filled and
   * emptied before each, each era's devices new to the field, whose dictionary gives them its
   * lowest indexes and whose counters start again (docs/spec/sync/reset.md, Ids): every item `_id` an era after a reset
   * gives is none any era before it gave, and a device's write naming an item by an `_id` read two
   * resets before is refused `EMBEDDED_INVALID_ARGUMENT` (`lean/Embedded/ResetIds.lean`,
   * `resets_fresh`, `eras_apart`).
   */
  async resets(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const eras: string[][] = [];
      let stale = "none";
      let body = "";
      const items = (): Value =>
        Registry.value(this.#store.docs(App.TABLE).find((each) => each.key === key)?.items ?? null);
      const named = (value: Value): string[] =>
        Values.items(value).flatMap((item) => {
          const id = Values.get(item, "_id");
          return typeof id === "string" ? [id] : [];
        });
      const plain = (value: Value): Value[] =>
        Values.items(value).map((item) => ({ k: Values.text(Values.get(item, "k")) }));
      const counters = new Map<string, number>();
      // Each device mints its items' counters from its own, from 0 on a device new to the field.
      const minted = new Map<string, number>();
      const edit = async (written: (row: Value) => Value, replica = REPLICA): Promise<void> => {
        const counter = (counters.get(replica) ?? -1) + 1;
        counters.set(replica, counter);
        const viewed = await this.#view(key, "items", new Map(), new Map(), replica);
        const value = written(await viewed.field.render());
        const shared = this.#offs.next;
        this.#offs.next = minted.get(replica) ?? 0;
        const held = [await this.#held(viewed, "items", value, counter)];
        minted.set(replica, this.#offs.next);
        this.#offs.next = Math.max(shared, this.#offs.next);
        let sent = [
          this.#sent(
            "edit",
            { key, field: "items", value },
            counter,
            key,
            false,
            held,
            undefined,
            () => undefined,
          ),
        ];
        for (let pushes = 0; sent.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", "the device's write never answered");
          const { answered, unstarted } = await this.#push(sent, replica);
          sent = await this.#rekey(sent.slice(answered), unstarted);
        }
        this.#model.set(key, { ...EMPTY, ...this.#model.get(key), key, items: plain(value) });
        await this.#settle();
      };
      const said = (): string =>
        `eras ${JSON.stringify(eras)}, the write naming an _id two resets before: ${stale}`;
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          const writers = [["a1", "a2"], ["a3"], ["a4", "a5"], ["a6"]].map((era) =>
            era.map((replica) => replica.repeat(16)),
          );
          for (const [era, replicas] of writers.entries()) {
            const gave = new Set<string>();
            for (const [at, replica] of replicas.entries()) {
              await edit(
                (row) => [...Values.items(row), { k: `${era}${at}a` }, { k: `${era}${at}b` }],
                replica,
              );
              for (const id of named(items())) gave.add(id);
            }
            eras.push([...gave]);
            this.#say(`era ${era}: ${JSON.stringify(items())}`);
            const met = eras.slice(0, era).flatMap((before) => before.filter((id) => gave.has(id)));
            if (met.length > 0)
              this.#fail("read", `era ${era} gave _ids an era before it gave: ${met.join(", ")}`);
            if (era === writers.length - 1) break;
            await edit(() => []);
            await this.#rotate();
            body = `x${body}`;
            await this.#typed(key, body);
            await this.#settle();
            this.#ended();
            counters.clear();
          }
          const read = eras[1]?.[0];
          if (read === undefined) this.#fail("threw", "the era two resets before gave no _id");
          const viewed = await this.#view(key, "items", new Map(), new Map());
          const offline = [{ _id: read, k: "z" }, ...Values.items(items()).slice(1)];
          try {
            await this.#held(viewed, "items", offline, 0);
            stale = "applied";
          } catch (error) {
            stale = error instanceof EmbeddedInvalidArgumentError ? error.code : message(error);
          }
          this.#say(`the device's write naming ${read}, read two resets before: ${stale}`);
          if (stale !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `the device's write naming ${read}, read two resets before, ${stale === "applied" ? "applied" : `met ${stale}`}`,
            );
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * A device's writing batch naming the epoch before a reset, sent after it ended
   * (docs/spec/sync/reset.md, Pushed): the deployment refuses it `EMBEDDED_PROTOCOL_MISMATCH`
   * and writes nothing, so every table holds the documents it held before the push.
   */
  async refused(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let met = "none";
      let kept = true;
      const said = (): string =>
        `the batch naming the epoch before the reset: ${met}, the deployment unchanged: ${kept}`;
      const held = (): string =>
        JSON.stringify(
          [...Object.keys(schema.tables), App.TABLE, "_scheduled_functions"]
            .sort()
            .map((table) => [table, this.#store.docs(table)]),
          (_, value: unknown) =>
            typeof value === "bigint"
              ? String(value)
              : value instanceof ArrayBuffer
                ? [...new Uint8Array(value)]
                : value,
        );
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await this.#typed(key, "x");
          await this.#settle();
          this.#ended();
          const stale = this.#epoch;
          if (stale === undefined) this.#fail("threw", "no call began the state's first epoch");
          await this.#rotate();
          await this.#typed(key, "xx");
          await this.#settle();
          this.#ended();
          const current = this.#epoch;
          if (current === undefined || current === stale)
            this.#fail("lost", "the reset began no epoch other than the one before it");
          const viewed = await this.#view(key, "items", new Map(), new Map());
          const value = [{ k: "a" }];
          const sent = [
            this.#sent(
              "edit",
              { key, field: "items", value },
              0,
              key,
              false,
              [await this.#held(viewed, "items", value, 0)],
              undefined,
              () => undefined,
            ),
          ];
          const before = held();
          this.#epoch = stale;
          try {
            await this.#push(sent);
            met = "answered";
          } catch (error) {
            met =
              error instanceof ConvexError &&
              typeof error.data === "object" &&
              error.data !== null &&
              "code" in error.data
                ? String(error.data.code)
                : message(error);
          } finally {
            this.#epoch = current;
          }
          kept = held() === before;
          this.#say(`the batch naming epoch ${stale}, the state at ${current}: ${met}`);
          if (met !== "EMBEDDED_PROTOCOL_MISMATCH")
            this.#fail(
              "refused",
              `a writing batch naming another epoch ${met === "answered" ? "was answered" : `met ${met}`}`,
            );
          if (!kept) this.#fail("lost", "the refused batch wrote to the deployment");
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * A reset no device reaches whose step minting the rows again fails (docs/spec/sync/reset.md,
   * Minted, Job): the next hosted write, which hands the step, revives it, and the reset ends with
   * no device connected.
   */
  async revived(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let failed = "none";
      const said = (): string => `the failed step: ${failed}`;
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:born", {
            key,
            field: "items",
            value: [{ k: "a" }, { k: "b" }],
          });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key, items: [{ k: "a" }, { k: "b" }] });
          await this.#typed(key, "x");
          await this.#settle();
          await this.#rotate();
          await this.#typed(key, "xx");
          for (let jobs = 0; this.#statusOf("slices") !== "remint"; jobs += 1) {
            if (jobs >= JOBS || !this.#registry.pending)
              this.#fail("lost", "the reset never reached minting the rows again");
            const ran = await this.#registry.step();
            if (ran !== undefined) this.#fail("lost", `a scheduled job failed: ${ran}`);
          }
          const step = this.#store
            .docs("_scheduled_functions")
            .find(
              (job) => job.name === REMINT && Reflect.get(Object(job.state), "kind") === "pending",
            );
          if (step === undefined) this.#fail("lost", "the reset scheduled no step");
          await this.#store.write(async (ctx) => {
            await ctx.db.patch("_scheduled_functions", step._id, { state: { kind: "failed" } });
          });
          failed = String(step._id);
          this.#say(`the step ${failed} failed; a hosted write follows, no device`);
          await this.#settle();
          await this.#typed(key, "xxx");
          await this.#settle();
          this.#ended();
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * An operator's imports of the stamp after a reset ended, each replacing the `contracts` row
   * (docs/spec/sync/reset.md, Epoch, Ids, Job): one naming this contract and no epoch, which
   * begins a reset as a stamp of another contract does (Detected), and one naming a reset begun,
   * with no slice of its own, which the hosted write reviving it starts at its clearing, never
   * at the step minting the rows where the reset before stopped (Minted, Hosted). The index the
   * resets mint under, kept apart from the stamp, still grows: no item `_id` a reset gives is one
   * an era before it gave, and a device's write naming an `_id` the reset before the imports
   * minted is refused `EMBEDDED_INVALID_ARGUMENT` (`lean/Embedded/ResetIds.lean`,
   * `imported_fresh`, `imported_reused`).
   */
  async imported(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let first = "none";
      let stale = "none";
      const eras: string[][] = [];
      const reused: string[] = [];
      let sliced = -1;
      const slices = (): number =>
        this.#store.docs("_scheduled_functions").filter((job) => job.name === "steps:reset").length;
      const items = (): Value =>
        Registry.value(this.#store.docs(App.TABLE).find((each) => each.key === key)?.items ?? null);
      const named = (): string[] =>
        Values.items(items()).flatMap((item) => {
          const id = Values.get(item, "_id");
          return typeof id === "string" ? [id] : [];
        });
      const era = (): boolean => {
        if (slices() === sliced) return false;
        sliced = slices();
        const gave = named();
        for (const id of eras.flatMap((before) => before.filter((each) => gave.includes(each))))
          reused.push(`era ${eras.length}: ${id}`);
        eras.push(gave);
        this.#say(`era ${eras.length - 1}: ${JSON.stringify(items())}`);
        return true;
      };
      const imported = async (resetting: boolean): Promise<void> => {
        await this.#store.write(async (ctx) => {
          const row = await ctx.db.query("contracts").first();
          if (row === null) this.#fail("threw", "no call stamped the state");
          await ctx.db.delete("contracts", row._id);
          await ctx.db.insert("contracts", {
            wire: CURRENT_WIRE_CONTRACT_ID,
            status: resetting ? { kind: "reset" } : { kind: "unbegun" },
          });
        });
      };
      const said = (): string =>
        `the revived reset's first job: ${first}, eras ${JSON.stringify(eras)}, the write naming an _id minted before the imports: ${stale}`;
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:born", {
            key,
            field: "items",
            value: [{ k: "a" }, { k: "b" }],
          });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key, items: [{ k: "a" }, { k: "b" }] });
          await this.#typed(key, "x");
          await this.#settle();
          this.#ended();
          era();
          await this.#rotate();
          await this.#typed(key, "xx");
          await this.#settle();
          this.#ended();
          era();
          const read = eras[1]?.[0];
          if (read === undefined) this.#fail("threw", "the reset before the imports gave no _id");
          await imported(false);
          await this.#typed(key, "xxx");
          await this.#settle();
          this.#ended();
          era();
          await this.#rotate();
          await this.#typed(key, "xxxx");
          await this.#settle();
          this.#ended();
          era();
          const viewed = await this.#view(key, "items", new Map(), new Map());
          const offline = [{ _id: read, k: "z" }, ...Values.items(items()).slice(1)];
          try {
            await this.#held(viewed, "items", offline, 0);
            stale = "applied";
          } catch (error) {
            stale = error instanceof EmbeddedInvalidArgumentError ? error.code : message(error);
          }
          this.#say(`the device's write naming ${read}, minted before the imports: ${stale}`);
          await this.#typed(key, "xxxxx");
          await this.#settle();
          await imported(false);
          await this.#typed(key, "xxxxxx");
          await this.#settle();
          this.#ended();
          if (!era())
            this.#fail(
              "lost",
              "an import of a stamp naming this contract and no epoch over the state began no reset",
            );
          await imported(true);
          await this.#typed(key, "xxxxxxx");
          const job = this.#store
            .docs("_scheduled_functions")
            .find((each) => each._id === this.#store.docs("slices")[0]?.job);
          first = typeof job?.name === "string" ? job.name : "none";
          if (first === REMINT)
            this.#fail(
              "lost",
              "the revived reset minted the rows from where the reset before stopped, its state never cleared",
            );
          await this.#settle();
          this.#ended();
          era();
          if (reused.length > 0)
            this.#fail(
              "read",
              `a reset gave _ids an era before it gave: ${reused.join(", ")}; the write naming ${read}: ${stale}`,
            );
          if (stale !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `the device's write naming ${read}, minted before the imports, ${stale === "applied" ? "applied" : `met ${stale}`}`,
            );
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * A reset begun as the live checks begin one (`sequencer:reset`, a device's `reset`,
   * docs/spec/sync/reset.md, Begin), with no other call after: the call hands the step minting the
   * rows (Minted), so the reset's own jobs end it, the stamp current (Ended).
   */
  async begun(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const said = (): string =>
        `the reset is ${JSON.stringify(this.#store.docs("contracts")[0]?.status ?? null)} resetting, its slice ${JSON.stringify(this.#store.docs("slices")[0]?.status ?? null)}`;
      try {
        await this.#guard(async () => {
          this.#registry.add("sequencer:reset", sequencer.reset);
          await this.#registry.mutation("notes:born", {
            key,
            field: "items",
            value: [{ k: "a" }, { k: "b" }],
          });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key, items: [{ k: "a" }, { k: "b" }] });
          await this.#typed(key, "x");
          await this.#settle();
          await this.#rotate();
          await this.#registry.mutation("sequencer:reset", {});
          await this.#settle();
          this.#ended();
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * A reset meeting a device's answered writes whose settles' jobs failed before they ran, as
   * Convex fails a job that threw (docs/spec/sync/reset.md, Folded, Job): one to a text held as
   * chunks and one to a rich text the sequenced log holds. Each slice waiting on a field schedules
   * the field's settle itself, whose fold wakes it, so the reset ends on the jobs of the device's
   * one `reset`, each write folded into the row.
   */
  async parked(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let failed: string[] = [];
      let settles = 0;
      const stored = () => this.#store.docs(App.TABLE).find((each) => each.key === key);
      const said = (): string =>
        `the failed settles ${JSON.stringify(failed)}, the settles run after the rotation ${settles}, the text ${JSON.stringify(stored()?.body ?? null)}, the rich text ${JSON.stringify(Values.get(Registry.value(stored()?.rich ?? null), "text") ?? null)}`;
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:note", { key, insert: true });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          await this.#registry.mutation("notes:type", { key, pos: 0, text: "a" });
          await this.#registry.mutation("notes:edit", {
            key,
            field: "rich",
            value: { marks: [], text: "ab" },
          });
          this.#model.set(key, { ...EMPTY, key, body: "a", rich: { marks: [], text: "ab" } });
          await this.#settle();
          const viewed = await this.#view(key, "body", new Map(), new Map());
          const value = `c${Values.text(await viewed.field.render())}`;
          let sent = [
            this.#sent(
              "edit",
              { key, field: "body", value },
              0,
              key,
              false,
              [await this.#held(viewed, "body", value, 0)],
              undefined,
              () => undefined,
            ),
          ];
          for (let pushes = 0; sent.length > 0; pushes += 1) {
            if (pushes >= 8) this.#fail("threw", "the device's write never answered");
            const { answered, unstarted } = await this.#push(sent, REPLICA);
            sent = await this.#rekey(sent.slice(answered), unstarted);
          }
          const put = await this.#put(key, 1);
          const pending = this.#store
            .docs("_scheduled_functions")
            .filter(
              (job) =>
                String(job.name).startsWith(SETTLES) &&
                Reflect.get(Object(job.state), "kind") === "pending",
            );
          if (pending.length === 0) this.#fail("threw", "the device's writes scheduled no settle");
          await this.#store.write(async (ctx) => {
            for (const job of pending)
              await ctx.db.patch("_scheduled_functions", job._id, { state: { kind: "failed" } });
          });
          failed = pending.map((job) => String(job.name));
          this.#say(`the device's writes ${JSON.stringify([value, put])}, their settles failed`);
          await this.#rotate();
          const ran = (): number =>
            [...this.#registry.ran]
              .filter(([name]) => name.startsWith(SETTLES) && !name.endsWith(":remint"))
              .reduce((sum, [, runs]) => sum + runs, 0);
          const before = ran();
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const drained = await this.#registry.drain(JOBS);
          settles = ran() - before;
          if (drained.failed.length > 0)
            this.#fail("lost", `a scheduled job failed: ${drained.failed.join("; ")}`);
          this.#ended();
          if (Values.text(Registry.value(stored()?.body ?? null)) !== value)
            this.#fail(
              "lost",
              `the device's answered text ${JSON.stringify(value)} is not the row's`,
            );
          if (Values.get(Registry.value(stored()?.rich ?? null), "text") !== put)
            this.#fail(
              "lost",
              `the device's answered rich text ${JSON.stringify(put)} is not the row's`,
            );
          this.#model.set(key, { ...EMPTY, key, body: value, rich: { marks: [], text: put } });
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /**
   * A field the sequenced log holds, cleared by a reset that keeps its deployment's clock
   * (docs/spec/sync/reset.md, Ids), whose row a hosted run then deletes: the pass collecting the
   * row deletes the kept clock (docs/spec/fields/log.yaml, Collected).
   */
  async clocked(): Promise<Resets> {
    return await this.#quiet(async () => {
      const key = this.#key();
      let kept = -1;
      let left = -1;
      const said = (): string =>
        `kept clocks after the reset ${kept}, after the row's delete ${left}`;
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:born", {
            key,
            field: BLOCKS,
            value: [{ t: "a" }, { t: "b" }],
          });
          const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
          if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
          this.#ids.set(key, String(doc._id));
          this.#model.set(key, { ...EMPTY, key });
          await this.#settle();
          const value = Registry.value(
            this.#store.docs(App.TABLE).find((each) => each.key === key)?.blocks ?? null,
          );
          await this.#registry.mutation("notes:edit", {
            key,
            field: BLOCKS,
            value: [...Values.items(value), { t: "c" }],
          });
          await this.#settle();
          await this.#rotate();
          await this.#typed(key, "x");
          await this.#settle();
          this.#ended();
          kept = this.#store.count("fieldClocks");
          if (kept === 0) this.#fail("threw", "the reset kept no clock of the blocks");
          await this.#registry.mutation("notes:remove", { key });
          this.#model.delete(key);
          this.#ids.delete(key);
          await this.#settle();
          left = this.#store.count("fieldClocks");
          if (left > 0)
            this.#fail("lost", `the deleted row's field kept ${left} clock(s) past its collection`);
        });
        return { said: said() };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, said: said() };
        throw error;
      }
    });
  }

  /** docs/spec/sync/reset.md, Begin: the reset's end, as a device's `reset` sends it on each
   * `stalled` answer, every job it schedules run. */
  async #restored(): Promise<void> {
    for (let calls = 0; this.#statusOf("contracts") === "reset"; calls += 1) {
      if (calls >= 8) this.#fail("lost", "the device's resets never ended the reset");
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const { failed } = await this.#registry.drain(JOBS);
      if (failed.length > 0) this.#fail("lost", `a scheduled job failed: ${failed.join("; ")}`);
    }
  }

  /**
   * A reset over three fields whose settles cannot fold a device's answered write
   * (docs/spec/sync/reset.md, Folded, Denied): one row's text whose settle's write of the row the
   * application's schema refuses (its validator after a deploy), another row's text whose field
   * is wedged, and a third row's rich text, held by the sequenced log, whose settle's write the
   * schema refuses too. The first settle narrows and flips the write rather than failing its job,
   * and the flip's marker, which the device never read, is denied with the flip's code; the rich
   * text's settle wedges its field, so its write, still past the field's cursor, is denied; the
   * wedged text's write is denied beside the epoch. The device's identity read names all three,
   * so its device archives each `rejected` before its store empties.
   */
  async wedge(): Promise<Wedge> {
    return await this.#quiet(async () => {
      const denied: string[] = [];
      const edit = async (key: string, counter: number): Promise<void> => {
        const viewed = await this.#view(key, "body", new Map(), new Map());
        const view = Values.text(await viewed.field.render());
        const value = `c${view}`;
        const held = [await this.#held(viewed, "body", value, counter)];
        let sent = [
          this.#sent(
            "edit",
            { key, field: "body", value },
            counter,
            key,
            false,
            held,
            undefined,
            () => undefined,
          ),
        ];
        for (let pushes = 0; sent.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", "the device's write never answered");
          const { answered, unstarted } = await this.#push(sent, REPLICA);
          sent = await this.#rekey(sent.slice(answered), unstarted);
        }
        this.#say(`device edit ${key} over ${JSON.stringify(view)}: ${JSON.stringify(value)}`);
      };
      try {
        await this.#guard(async () => {
          const [refused, wedged, logged] = [this.#key(), this.#key(), this.#key()];
          await this.#registry.mutation("notes:note", { key: logged, insert: true });
          const row = this.#store.docs(App.TABLE).find((each) => each.key === logged);
          if (row === undefined) this.#fail("threw", `the hosted insert of ${logged} wrote no row`);
          this.#ids.set(logged, String(row._id));
          await this.#registry.mutation("notes:edit", {
            key: logged,
            field: "rich",
            value: { marks: [], text: "ab" },
          });
          this.#model.set(logged, { ...EMPTY, key: logged, rich: { marks: [], text: "ab" } });
          for (const key of [refused, wedged]) {
            await this.#registry.mutation("notes:note", { key, insert: true });
            const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
            if (doc === undefined) this.#fail("threw", `the hosted insert of ${key} wrote no row`);
            this.#ids.set(key, String(doc._id));
            await this.#registry.mutation("notes:type", { key, pos: 0, text: "a" });
            this.#model.set(key, { ...EMPTY, key, body: "a" });
          }
          await this.#settle();
          await edit(refused, 0);
          await edit(wedged, 1);
          const put = await this.#put(logged, 2);
          const rowId = this.#ids.get(wedged) ?? "";
          const ref = Lineage.ref(App.TABLE, rowId, "body");
          if (!this.#store.docs("chunkHeads").some((each) => each.field === ref))
            this.#fail("threw", `no control holds ${wedged}'s text`);
          const control = this.#store
            .docs("rowControls")
            .find((each) => each.table === App.TABLE && each.rowId === rowId);
          const link = {
            kind: "wedged" as const,
            code: "EMBEDDED_INVARIANT",
            message: "fold",
            digest: CURRENT_WIRE_CONTRACT_ID,
          };
          await this.#store.write(async (ctx) => {
            if (control === undefined)
              await ctx.db.insert("rowControls", { table: App.TABLE, rowId, term: 0, link });
            else await ctx.db.patch("rowControls", control._id, { link });
            const stamp = await ctx.db.query("contracts").first();
            if (stamp === null) this.#fail("threw", "no call stamped the state");
            await ctx.db.patch("contracts", stamp._id, { wire: "rotated" });
          });
          this.#say(`${wedged}'s text wedged, the stamp rotated`);
          this.#store.validator = (table, doc) =>
            table === App.TABLE &&
            ((doc.key === refused && Values.text(Registry.value(doc.body)).startsWith("c")) ||
              (doc.key === logged &&
                Values.text(Values.get(Registry.value(doc.rich), "text")) === put))
              ? `Value does not match validator.`
              : undefined;
          await this.#registry.mutation("contracts:reset", {});
          const { runs, failed } = await this.#registry.drain(JOBS);
          this.#store.validator = undefined;
          this.#say(`the reset and the settles ran ${runs} job(s)`);
          if (failed.length > 0) this.#fail("lost", `a scheduled job failed: ${failed.join("; ")}`);
          await this.#restored();
          if (this.#statusOf("contracts") === "reset") this.#fail("lost", "the reset never ended");
          this.#epoch = this.#epochBegun();
          const writer = Writer.replica(REPLICA);
          const answer = await this.#registry.query("embedded:pull", {
            request: {
              kind: "identity",
              contractIds: [CURRENT_WIRE_CONTRACT_ID],
              answered: { writer: writer.bytes.buffer, through: 1 },
            },
          });
          const listed: unknown = Reflect.get(Object(answer), "denied");
          for (const each of Array.isArray(listed) ? listed : [])
            denied.push(
              `${String(Reflect.get(Object(each), "counter"))} ${String(Reflect.get(Object(each), "code"))}`,
            );
          this.#say(`the identity answer denies ${JSON.stringify(denied)}`);
          // Each log names a record by its own counter: the chunks by the record's, the sequenced
          // log by its row's dot, one past it.
          for (const [counter, of] of [
            [0, `${refused}'s flipped text`],
            [1, `${wedged}'s wedged text`],
            [3, `${logged}'s wedged rich text`],
          ] as const)
            if (!denied.some((each) => each.startsWith(`${counter} EMBEDDED_`)))
              this.#fail(
                "lost",
                `the device's write the reset cleared from ${of} is not denied to it: ${JSON.stringify(denied)}`,
              );
        });
        return { denied };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, denied };
        throw error;
      }
    });
  }

  /**
   * The live `reset` check's bulk seed (`bench/reset.ts`) over the whole push path: `rows` rows a
   * device inserts holding a text (`body`) or a rich text (`rich`) of `size` characters, `batch`
   * records a push, then settled; the bytes every mutation wrote, by table, beside the texts' own.
   */
  async bulk(
    rows: number,
    size: number,
    batch: number,
    field: "body" | "rich",
  ): Promise<{ failure?: Failure; written: ReadonlyMap<string, number> }> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (let from = 0; from < rows; from += batch) {
            const sent: Sent[] = [];
            for (let n = from; n < Math.min(rows, from + batch); n += 1) {
              const key = this.#key();
              const local = this.#local();
              this.#counter += 1;
              const text = String.fromCharCode(0x61 + (n % 26)).repeat(size);
              const value: Value = field === "body" ? text : { marks: [], text };
              sent.push(
                this.#sent(
                  "born",
                  { key, field, value },
                  this.#counter,
                  key,
                  false,
                  [],
                  local,
                  (model) => {
                    model.set(key, { ...EMPTY, key, [field]: value });
                  },
                ),
              );
            }
            let left = sent;
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", `${left.length} bulk records never answered`);
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          }
          await this.#settle();
        });
        return { written: this.#store.written };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, written: this.#store.written };
        throw error;
      }
    });
  }

  /**
   * The `torn` shape (docs/spec/fields/merge.yaml, Cut): one row whose rich text mirrors its text,
   * each write typing into the text and writing the rich text as the text it leaves (`mirror`), so
   * plain Convex's every read of the row finds the two alike. Each round the device builds one or
   * two calls of one to three records over its views, the second over the first's records pending;
   * a call's record now and then writes the text unnamed (its device's run named no held write of
   * it): the first, before one naming it, or a later one, after one naming it, its run writing the
   * text through the hosted path on the call's earlier records (docs/spec/fields/log.yaml, Hold,
   * Hosted). Between the calls'
   * pushes another client types into the row as often as not, the row settled first, as plain
   * Convex runs it between them. Every push, hosted write and settle job commits one at a time and
   * the row is read after each: the deployment's row as every query answers it, and the device's
   * row as it lands both fields: the text's chunks as the deployment holds them (a push answers
   * them at its commit, docs/spec/fields/log.yaml, Hold; a feed read at its snapshot) beside the
   * rich text the deployment renders there, at every push and after a drawn half of the other
   * commits. The TypeScript oracle holds no device fold of the field log, so the rich text a
   * device lands is taken at its best, the deployment's at that commit, and a torn device read is
   * one the deployment's own two fields hand it. Each read whose rich text is not its text counts
   * under its class; every settled row is held to plain Convex's run besides.
   */
  async torn(rounds = 8): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const kind = this.#kind("body");
      const read = (where: string, body: string, rich: string): void => {
        reads += 1;
        if (rich === body) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(
            where,
            `round ${this.#step}: text ${JSON.stringify(body)}, rich ${JSON.stringify(rich)}`,
          );
      };
      const row = (): { body: string; rich: string } => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the torn row ${key} is gone`);
        return {
          body: Values.text(Registry.value(doc.body ?? "")),
          rich: Values.text(Values.get(Registry.value(doc.rich ?? null), "text")),
        };
      };
      const landed = async (where: string): Promise<void> => {
        const ref = Lineage.ref(App.TABLE, this.#ids.get(key) ?? "", "body");
        const opened = await this.#store.read(
          this.#store.now,
          async (ctx) => await Field.open(queried(ctx), ref, kind),
        );
        const { body, rich } = row();
        read(where, opened === undefined ? body : Values.text(await opened.render()), rich);
      };
      const committed = async (label: string): Promise<void> => {
        const { body, rich } = row();
        read(`deployment after ${label}`, body, rich);
        if (this.#random.next() < 0.5) await landed(`device feed after ${label}`);
      };
      const settle = async (): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the torn row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          await committed(`job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
        await this.#settle();
        const { body, rich } = row();
        read("deployment settled", body, rich);
        await landed("device feed settled");
      };
      const hosted = async (): Promise<void> => {
        await settle();
        const was = this.#model.get(key);
        if (was === undefined) return;
        const body = Values.text(was.body);
        const pos = this.#random.below(body.length + 1);
        const text = String.fromCharCode(0x41 + this.#random.below(26));
        await this.#registry.mutation("notes:mirror", { key, pos, text });
        const now = typed(body, pos, text);
        this.#model.set(key, { ...was, body: now, rich: mirrored(now) });
        this.#say(`outside mirror ${key} at ${pos}: ${text}`);
        this.#settled = false;
        await committed("hosted");
      };
      const call = async (views: Map<string, Viewed>): Promise<Sent[]> => {
        const sent: Sent[] = [];
        const count = 1 + this.#random.below(3);
        const unnamed =
          count > 1 && this.#random.next() < 0.3
            ? this.#random.next() < 0.5
              ? 0
              : 1 + this.#random.below(count - 1)
            : undefined;
        for (let at = 0; at < count; at += 1) {
          const viewed = await this.#view(key, "body", new Map(), views);
          const view = Values.text(await viewed.field.render());
          const pos = this.#random.below(view.length + 1);
          const text = String.fromCharCode(0x61 + this.#random.below(26));
          this.#counter += 1;
          const held =
            unnamed === at
              ? []
              : [await this.#held(viewed, "body", typed(view, pos, text), this.#counter, true)];
          if (held.length === 0) this.#say(`#${this.#counter} writes ${key}'s text unnamed`);
          sent.push(
            this.#sent(
              "mirror",
              { key, pos, text },
              this.#counter,
              key,
              false,
              held,
              undefined,
              (rows) => {
                const was = rows.get(key);
                if (was === undefined) return;
                const body = typed(Values.text(was.body), pos, text);
                rows.set(key, { ...was, body, rich: mirrored(body) });
              },
            ),
          );
        }
        return sent;
      };
      const push = async (sent: readonly Sent[]): Promise<void> => {
        let left = sent;
        for (let pushes = 0; left.length > 0; pushes += 1) {
          if (pushes >= 8) this.#fail("threw", `a call's ${left.length} records never answered`);
          const { answered, unstarted } = await this.#push(left);
          this.#settled = false;
          const { body, rich } = row();
          read("deployment after push", body, rich);
          await landed("device after push answer");
          left = await this.#rekey(left.slice(answered), unstarted);
        }
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await settle();
          for (; this.#step < rounds; this.#step += 1) {
            if (!this.#settled) await settle();
            const views = new Map<string, Viewed>();
            const calls = [await call(views)];
            if (this.#random.next() < 0.5) calls.push(await call(views));
            for (const [at, sent] of calls.entries()) {
              const roll = this.#random.next();
              if (roll < 0.5) await hosted();
              else if (at > 0 && roll < 0.75) await settle();
              await push(sent);
            }
          }
          await settle();
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `cut` shape (docs/spec/fields/merge.yaml, Cut; docs/spec/fields/log.yaml, Control): one
   * row whose second rich text, `gloss`, mirrors its rich text. Each record appends one character
   * to both, its device's rows for the two fields authored over the row's log, and its run patches
   * the row by its id unread with the two values those rows render (`twin`), so it merges and its
   * fold is deferred to the row's settle (docs/spec/fields/log.yaml, Deferred), and plain Convex's
   * every read of the row finds the two alike. Each round the device pushes one such record, over
   * the row as the last round's settle left it, for a list item's origin a deferred record placed
   * is one no view of the field holds; every scheduled job commits one at a time and the
   * deployment's row is read after each, as every query answers it, and after each push. Each read whose gloss is not its
   * rich text counts under its class; every settled row is held to plain Convex's run besides.
   */
  async cut(rounds = 8): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const read = (where: string): void => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the cut row ${key} is gone`);
        const rich = Values.text(Values.get(Registry.value(doc.rich ?? null), "text"));
        const gloss = Values.text(Values.get(Registry.value(doc.gloss ?? null), "text"));
        reads += 1;
        if (rich === gloss) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(
            where,
            `round ${this.#step}: rich ${JSON.stringify(rich)}, gloss ${JSON.stringify(gloss)}`,
          );
      };
      const settle = async (): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the cut row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          read(`deployment after job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
        await this.#settle();
        read("deployment settled");
      };
      const device = new Typed();
      let text = "";
      const call = (): Sent[] => {
        const typing = String.fromCharCode(0x61 + this.#random.below(26));
        text = `${text}${typing}`;
        return [
          this.#twin(
            device,
            key,
            typing,
            new Map([
              ["rich", text],
              ["gloss", text],
            ]),
          ),
        ];
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await settle();
          for (; this.#step < rounds; this.#step += 1) {
            let left = call();
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8)
                this.#fail("threw", `a call's ${left.length} records never answered`);
              const { answered } = await this.#push(left);
              this.#settled = false;
              read("deployment after push");
              left = left.slice(answered);
            }
            await settle();
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `pair` shape (docs/spec/fields/merge.yaml, Cut; docs/spec/fields/log.yaml, Settled): one
   * row's two held texts, `body` and {@link NOTE}. Another device views the row, then a hosted
   * write grows `body` to `GROWN` characters; that device's `jot`, viewing `body` as it was,
   * appends `ADDED` more and writes `note`, both unread, so its push logs them for the settle. Its
   * fold finds `body` past a document's bytes and flips the record there, which must flip it in
   * `note` as well. The row is read after every job and push; a read where one text holds the
   * record's characters and the other does not counts under its class.
   */
  async pair(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const read = (where: string): void => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the pair row ${key} is gone`);
        const body = Values.text(Registry.value(doc.body ?? ""));
        const note = Values.text(Registry.value(doc.note ?? ""));
        const holds = body.includes("b");
        reads += 1;
        if (note.includes("b") === holds) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(where, `body of ${body.length} characters holding b: ${holds}, note "${note}"`);
      };
      const settle = async (): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the pair row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          read(`deployment after job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const text = await this.#view(key, "body", new Map(), new Map(), OTHER);
          const note = await this.#view(key, NOTE, new Map(), new Map(), OTHER);
          const was = Values.text(await text.field.render());
          await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
          this.#say(
            `the first jot left ${this.#store.docs("chunkRows").length} chunk row(s) unfolded`,
          );
          read("deployment after the first push");
          const value = `${was}${"b".repeat(ADDED)}`;
          const record = this.#sent(
            "jot",
            { id, body: value, note: "b" },
            0,
            key,
            false,
            [
              { ...(await this.#held(text, "body", value, 0)), argument: "body" },
              { ...(await this.#held(note, NOTE, "b", 0)), argument: NOTE },
            ],
            undefined,
            () => undefined,
          );
          await this.#push([record], OTHER);
          read("deployment after push");
          await settle();
          read("deployment settled");
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `beyond` shape (docs/spec/fields/log.yaml, Deferred; docs/spec/principles.yaml, NoLoss):
   * a `span` record inserts a row and appends {@link LAGGED} characters to the first of two rows'
   * rich texts and one to the second's, by their ids unread, over the first row's held text grown
   * and settled to {@link GROWN} characters and another device's {@link SPANNED} characters of its
   * rich text the row's settle has not folded: the record's run, on the rendered row, fits a
   * document's bytes, and the row with every record past them does not. Whether its push applies
   * it or refuses it, the record is in all three rows or in none. The three rows are read after
   * the push and after every settle job; a read where the inserted row, the first row's append and
   * the second's are not all there or all absent counts under its class.
   */
  async beyond(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const [grown, other, inserted] = [this.#key(), this.#key(), this.#key()];
      const rich = (key: string): string => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the beyond row ${key} is gone`);
        return Values.text(Values.get(Registry.value(doc.rich ?? null), "text"));
      };
      const read = (where: string): void => {
        const there = [
          this.#store.docs(App.PARENTS).some((each) => each.key === inserted),
          rich(grown).includes("b"),
          rich(other).includes("b"),
        ];
        reads += 1;
        if (there.every((each) => each) || there.every((each) => !each)) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(
            where,
            `inserted ${there[0]}, grown row's append ${there[1]}, other row's append ${there[2]}`,
          );
      };
      const settle = async (): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the beyond rows' settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          read(`deployment after job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
      };
      try {
        await this.#guard(async () => {
          for (const key of [grown, other]) {
            const local = this.#local();
            this.#counter += 1;
            await this.#push([
              this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
                rows.set(key, { ...EMPTY, key });
              }),
            ]);
          }
          await this.#settle();
          await this.#push([await this.#jot(grown, ["body"], "a".repeat(GROWN))]);
          await this.#settle();
          const record = this.#span(inserted, this.#counter + 1, [
            {
              device: new Typed(),
              key: grown,
              typing: "b".repeat(LAGGED),
              text: "b".repeat(LAGGED),
            },
            { device: new Typed(), key: other, typing: "b", text: "b" },
          ]);
          const rowId = this.#ids.get(grown) ?? "";
          const lagging = "c".repeat(SPANNED);
          await this.#push(
            [
              {
                ...this.#sent(
                  "twin",
                  { id: rowId, rich: mirrored(lagging) },
                  0,
                  grown,
                  false,
                  [],
                  undefined,
                  () => undefined,
                ),
                logged: [
                  {
                    ...this.#line(new Typed(), rowId, "rich", 0, lagging, 0, OTHER),
                    argument: "rich",
                  },
                ],
                minted: lagging.length,
              },
            ],
            OTHER,
          );
          const at = { ...this.#store.metered };
          try {
            await this.#push([record]);
          } catch (error) {
            if (!(error instanceof Stop) || error.failure.check !== "refused") throw error;
            this.#say(error.failure.message.slice(0, 600));
          }
          const now = this.#store.metered;
          this.#say(
            `span #${record.counter} answered ${this.#answers.get(record.counter) ?? "none"}; its push ${now.ranges - at.ranges} index ranges, ${now.read - at.read + now.gets - at.gets} documents read, ${now.written - at.written} written`,
          );
          read("deployment after push");
          await settle();
          read("deployment settled");
          const held = rich(grown);
          this.#say(
            `settled: the grown row's rich text holds ${held.length} characters, the other device's ${held.includes("c") ? "applied" : "refused"}`,
          );
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `reads` shape (docs/spec/fields/log.yaml, Reads; docs/spec/fields/merge.yaml, Cut): one
   * row's rich text and `gloss`. The device builds a `twain` record over the row as it holds it,
   * appending to the rich text; another device's `twin` then appends `x` to both texts and the
   * row's settle renders it; the device's record is pushed after. Its run reads both texts and
   * stores in the row's plain number which of them held `x`: one read of the row is one state, so
   * both or neither, never one.
   */
  async reads(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const doc = () => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the reads row ${key} is gone`);
        return found;
      };
      const text = (field: string): string =>
        Values.text(Values.get(Registry.value(doc()[field] ?? null), "text"));
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          this.#counter += 1;
          const counter = this.#counter;
          const record: Sent = {
            ...this.#sent(
              "twain",
              { id: rowId, rich: mirrored("a"), seen: "x" },
              counter,
              key,
              false,
              [],
              undefined,
              (rows) => {
                const was = rows.get(key);
                if (was !== undefined)
                  rows.set(key, { ...was, rich: Registry.value(doc().rich ?? null), n: 3 });
              },
            ),
            logged: [{ ...this.#line(new Typed(), rowId, "rich", counter, "a"), argument: "rich" }],
            minted: 1,
          };
          await this.#push(
            [
              {
                ...this.#sent(
                  "twin",
                  { id: rowId, rich: mirrored("x"), gloss: mirrored("x") },
                  0,
                  key,
                  false,
                  [],
                  undefined,
                  (rows) => {
                    const was = rows.get(key);
                    if (was !== undefined) rows.set(key, { ...was, rich: mirrored("x") });
                  },
                ),
                logged: ["rich", "gloss"].map((field) => ({
                  ...this.#line(new Typed(), rowId, field, 0, "x", 0, OTHER),
                  argument: field,
                })),
                minted: 1,
              },
            ],
            OTHER,
          );
          await this.#settle();
          this.#say(
            `settled the other device's x: rich "${text("rich")}", gloss "${text("gloss")}"`,
          );
          await this.#push([record]);
          const n = doc().n;
          const read = typeof n === "number" ? n : -1;
          reads += 1;
          this.#say(
            `twain #${counter} answered ${this.#answers.get(counter) ?? "none"}: its run read x in ${["neither text", "the rich text alone", "gloss alone", "both texts"][read] ?? `n ${read}`}`,
          );
          if (read === 1 || read === 2) {
            torn.set("run of a replayed record", 1);
            first.set(
              "run of a replayed record",
              `read x in ${read === 1 ? "the rich text" : "gloss"} alone`,
            );
          }
          await this.#settle();
          this.#say(`settled: rich "${text("rich")}", gloss "${text("gloss")}"`);
          if (!text("rich").includes("a") || !text("rich").includes("x") || text("gloss") !== "x")
            this.#fail(
              "lost",
              `the reads row settled rich "${text("rich")}", gloss "${text("gloss")}"`,
            );
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `away` shape (docs/spec/fields/log.yaml, Reads, Unplaced; docs/spec/fields/merge.yaml,
   * Head), as the live `reconnect` check's `logged` case plays it: the device types a row's rich
   * text, `-`, and goes offline with another device; each types {@link AWAY} `press` records over
   * its own view, the device `a`s at the end, the other `b`s at the start, its rows each naming the
   * one before, while a hosted `press` types `h`s at the start. Each pushes its records in one call,
   * and the device types two `A`s at the end online after. Their runs read the head, where a
   * position the device read lands elsewhere, so they run at head; each character stands exactly as
   * many times as plain Convex's runs of the same calls write it.
   */
  async away(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const doc = () => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the away row ${key} is gone`);
        return found;
      };
      const rich = (): string =>
        Values.text(Values.get(Registry.value(doc().rich ?? null), "text"));
      const modeled = (): string =>
        Values.text(Values.get(this.#model.get(key)?.rich ?? null, "text"));
      const pressed = (pos: number, text: string) => (rows: Map<string, Row>) => {
        const was = rows.get(key);
        if (was !== undefined)
          rows.set(key, {
            ...was,
            rich: mirrored(typed(Values.text(Values.get(was.rich ?? null, "text")), pos, text)),
          });
      };
      const press = (
        device: Typed,
        rowId: string,
        pos: number,
        text: string,
        replica = REPLICA,
      ) => {
        const counter = replica === REPLICA ? (this.#counter += 1) : (this.#others += 1);
        return {
          ...this.#sent(
            "press",
            { id: rowId, pos, text },
            counter,
            key,
            false,
            [],
            undefined,
            pressed(pos, text),
          ),
          logged: [this.#line(device, rowId, "rich", counter, text, counter, replica)],
          minted: text.length,
        };
      };
      const counts = (text: string): string =>
        JSON.stringify(
          Object.fromEntries(
            ["-", "a", "b", "h", "A"].map((char) => [char, text.split(char).length - 1]),
          ),
        );
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const device = new Typed();
          await this.#push([press(device, rowId, 0, "-")]);
          await this.#settle();
          const other = new Typed();
          const typing: Sent[] = [];
          const others: Sent[] = [];
          for (let at = 0; at < AWAY; at += 1) {
            typing.push(press(device, rowId, 1 + at, "a"));
            others.push(press(other, rowId, 0, "b", OTHER));
          }
          for (let at = 0; at < AWAY; at += 1) {
            await this.#registry.mutation("notes:press", { id: rowId, pos: 0, text: "h" });
            pressed(0, "h")(this.#model);
          }
          await this.#settle();
          this.#say(`while away: rich "${rich()}"`);
          await this.#push(typing);
          this.#say(`the device's records pushed: rich "${rich()}"`);
          await this.#push(others, OTHER);
          this.#say(`the other's records pushed: rich "${rich()}"`);
          await this.#settle();
          const end = modeled().length;
          await this.#push([press(device, rowId, end, "A"), press(device, rowId, end + 1, "A")]);
          await this.#settle();
          reads += 1;
          const held = counts(rich());
          const intended = counts(modeled());
          this.#say(
            `settled: rich "${rich()}", ${held} of ${intended}; the device's typed records answered ${typing.map(({ counter }) => this.#answers.get(counter) ?? "none").join(", ")}`,
          );
          if (held !== intended) {
            torn.set("characters of records typed away", 1);
            first.set("characters of records typed away", `held ${held} of ${intended}`);
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `trailed` shape (docs/spec/fields/log.yaml, Listed, Unplaced, Reads; docs/spec/fields/
   * merge.yaml, Head): the device lays `abcd` and `r` in a row's {@link REFS}; another device lays
   * `x`, then `y`, each settled, so the list's seed passes the device's view. The device, still at
   * that view, pushes in one call a `trim` putting `n` first, a merge that defers, and a `trim`
   * cutting `bc` from `abcd`, a range behind the seed, which its run reads, and its Head compiles,
   * at what is shown. Every item stands as plain Convex's runs of the same records leave it.
   */
  async trailed(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const kind =
        this.#app.installation.kinds.get(App.TABLE)?.get(REFS) ??
        this.#fail("threw", "oracle trailed: no kind");
      const texts = (): string[] => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the trailed row ${key} is gone`);
        return Values.items(Registry.value(found[REFS] ?? null)).map((item) =>
          Values.text(Values.get(item, "t") ?? null),
        );
      };
      const items = (fold: Fold): Value[] => [...Values.items(fold.value(undefined))];
      const named = (item: Value): string => Values.text(Values.get(item, "t") ?? null);
      const trim = (
        fold: Fold,
        rowId: string,
        add: string | undefined,
        cut: string | undefined,
      ): Sent => {
        this.#counter += 1;
        const kept = items(fold).map((item) => {
          const fields = Values.object(item) ?? {};
          return cut === undefined ? item : { ...fields, t: named(item).replace(cut, "") };
        });
        const written = add === undefined ? kept : [{ t: add }, ...kept];
        const clock = this.#clock;
        const logged = this.#authored(fold, REPLICA, this.#counter, clock, written);
        this.#clock += logged.minted;
        fold.apply(LogRow.decode(new Uint8Array(logged.row)));
        return {
          ...this.#sent(
            "trim",
            {
              id: rowId,
              ...(add === undefined ? {} : { add }),
              ...(cut === undefined ? {} : { cut }),
            },
            this.#counter,
            key,
            false,
            [],
            undefined,
            () => undefined,
          ),
          logged: [{ table: App.TABLE, rowId, field: REFS, row: logged.row }],
          minted: logged.minted,
          clock,
        };
      };
      const lay = (
        rowId: string,
        ref: string,
        replica: string,
        laying: readonly string[],
      ): Sent => {
        const fold = this.#folded(ref, kind);
        const counter = replica === REPLICA ? (this.#counter += 1) : (this.#others += 1);
        const clock = replica === REPLICA ? this.#clock : counter * 1_000;
        const value = [...items(fold), ...laying.map((t) => ({ t }))];
        const laid = this.#authored(fold, replica, counter, clock, value);
        if (replica === REPLICA) this.#clock += laid.minted;
        return {
          ...this.#sent(
            "lay",
            { id: rowId, field: REFS, value },
            counter,
            key,
            false,
            [],
            undefined,
            () => undefined,
          ),
          logged: [{ table: App.TABLE, rowId, field: REFS, row: laid.row, argument: "value" }],
          minted: laid.minted,
          clock,
        };
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          const clock = this.#clock;
          this.#clock += 1;
          await this.#push([
            {
              ...this.#sent(
                "born",
                { key, field: REFS, value: [] },
                this.#counter,
                key,
                false,
                [],
                local,
                (rows) => {
                  rows.set(key, { ...EMPTY, key });
                },
              ),
              clock,
              minted: 1,
            },
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const ref = Lineage.ref(App.TABLE, rowId, REFS);
          await this.#push([lay(rowId, ref, REPLICA, ["abcd", "r"])]);
          await this.#settle();
          const viewed = this.#folded(ref, kind);
          for (const text of ["x", "y"]) {
            await this.#push([lay(rowId, ref, OTHER, [text])], OTHER);
            await this.#settle();
          }
          const root = this.#store.docs("fieldRoots").find((doc) => doc.field === ref);
          const seeded = root?.seeded instanceof ArrayBuffer ? root.seeded.byteLength : 0;
          this.#say(
            `trailed before the device's call: ${JSON.stringify(texts())}, seeded ${seeded} bytes, the device's frontier ${JSON.stringify(viewed.frontier().entries.map(([writer, counter]) => [writer.hex.slice(0, 4), counter]))}`,
          );
          const put = trim(viewed, rowId, "n", undefined);
          const taken = trim(viewed, rowId, undefined, "bc");
          await this.#push([put, taken]);
          await this.#settle();
          reads += 1;
          const held = texts();
          const intended = ["ad", "n", "r", "x", "y"];
          this.#say(
            `trailed settled: ${JSON.stringify(held)}, plain Convex ${JSON.stringify(intended)}; answered ${[put, taken].map(({ counter }) => this.#answers.get(counter) ?? "none").join(", ")}`,
          );
          if (JSON.stringify([...held].sort()) !== JSON.stringify(intended)) {
            torn.set("items of a call behind the seed", 1);
            first.set(
              "items of a call behind the seed",
              `held ${JSON.stringify(held)} of ${JSON.stringify(intended)}`,
            );
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `beside` shape (docs/spec/fields/log.yaml, Reads, Unplaced; docs/spec/fields/merge.yaml,
   * Reads, Head): the device lays `-` in a row's rich text and `gloss`, settled; then pushes in one
   * call a `twin` typing `g` into `gloss`, a record that defers, and a `beside` typing `a` into the
   * rich text that writes `gloss` back as its run reads it. Its device's run read `gloss` with `g`
   * and wrote it unchanged, so its record names the rich text alone and its run writes `gloss` at
   * head. Both texts stand as plain Convex's runs of the same calls leave them: rich `-a`, gloss `-g`.
   */
  async beside(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const doc = () => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the beside row ${key} is gone`);
        return found;
      };
      const text = (field: string): string =>
        Values.text(Values.get(Registry.value(doc()[field] ?? null), "text"));
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const device = new Typed();
          const twin = (values: Record<string, string>): Sent => {
            this.#counter += 1;
            const counter = this.#counter;
            return {
              ...this.#sent(
                "twin",
                {
                  id: rowId,
                  ...Object.fromEntries(
                    Object.entries(values).map(([field, held]) => [field, mirrored(held)]),
                  ),
                },
                counter,
                key,
                false,
                [],
                undefined,
                (rows) => {
                  const was = rows.get(key);
                  if (was === undefined) return;
                  const next = { ...was };
                  for (const [field, held] of Object.entries(values)) next[field] = mirrored(held);
                  rows.set(key, next);
                },
              ),
              logged: Object.entries(values).map(([field, held]) => ({
                ...this.#line(device, rowId, field, counter, held.slice(-1)),
                argument: field,
              })),
              minted: 1,
            };
          };
          await this.#push([twin({ rich: "-", gloss: "-" })]);
          await this.#settle();
          const typing = twin({ gloss: "-g" });
          this.#counter += 1;
          const counter = this.#counter;
          const beside: Sent = {
            ...this.#sent(
              "beside",
              { id: rowId, pos: 1, text: "a" },
              counter,
              key,
              false,
              [],
              undefined,
              (rows) => {
                const was = rows.get(key);
                if (was !== undefined)
                  rows.set(key, {
                    ...was,
                    rich: mirrored(
                      typed(Values.text(Values.get(was.rich ?? null, "text")), 1, "a"),
                    ),
                  });
              },
            ),
            logged: [this.#line(device, rowId, "rich", counter, "a")],
            minted: 1,
          };
          await this.#push([typing, beside]);
          this.#say(
            `pushed: rich "${text("rich")}", gloss "${text("gloss")}"; answered ${[typing, beside].map((sent) => this.#answers.get(sent.counter) ?? "none").join(", ")}`,
          );
          await this.#settle();
          reads += 1;
          const held = { rich: text("rich"), gloss: text("gloss") };
          const intended = { rich: "-a", gloss: "-g" };
          this.#say(
            `beside settled: ${JSON.stringify(held)}, plain Convex ${JSON.stringify(intended)}`,
          );
          if (JSON.stringify(held) !== JSON.stringify(intended)) {
            torn.set("a field beside the one a record names", 1);
            first.set(
              "a field beside the one a record names",
              `held ${JSON.stringify(held)} of ${JSON.stringify(intended)}`,
            );
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `restore` shape (docs/spec/mutations/revisions.yaml, Restore, Patch, Items; docs/spec/
   * fields/log.yaml, Reads, Faithful): the device lays `ab` in a row's rich text and `p`, `q` in
   * its {@link REFS}, both fields the field log holds, and a hosted client saves the row; then the
   * device writes `abcd`, drops `p` and appends `r`, each settled. At that view it builds a
   * `restore` of the savepoint, whose handler writes the saved value whole over both fields and
   * whose rows are its edit from its view to that value. Another device then types `x` at the
   * start of the rich text and appends `s`, settled, and the restore is pushed: its run reads the
   * head, which holds them. The restore's effect is its device's edit applied at head: rich `xab`,
   * items `p` under a fresh `_id`, `q` and `s`, answered merge. `forged`, the device's client is
   * modified and its rich text row adds `zz` the restore never wrote: the row is not the edit at
   * its frontier that the run's write is, so the rich text is a Head, `ab` as the run wrote it at
   * head, never `zz` (docs/spec/principles.yaml, Authorization), and the items merge as before.
   */
  async restore(forged = false): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const kinds = this.#app.installation.kinds.get(App.TABLE);
      const richKind = kinds?.get("rich") ?? this.#fail("threw", "oracle restore: no kind rich");
      const refsKind = kinds?.get(REFS) ?? this.#fail("threw", "oracle restore: no kind refs");
      const doc = () => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the restore row ${key} is gone`);
        return found;
      };
      const rich = (): string =>
        Values.text(Values.get(Registry.value(doc().rich ?? null), "text"));
      const items = (value: Value | undefined): Value[] => [...Values.items(value ?? null)];
      const named = (item: Value): string => Values.text(Values.get(item, "t") ?? null);
      const id = (item: Value): string => Values.text(Values.get(item, "_id") ?? null);
      const refs = (): Value[] => items(Registry.value(doc()[REFS] ?? null));
      const laid = (text: string) => (rows: Map<string, Row>) => {
        const was = rows.get(key);
        if (was !== undefined) rows.set(key, { ...was, rich: mirrored(text) });
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const richRef = Lineage.ref(App.TABLE, rowId, "rich");
          const refsRef = Lineage.ref(App.TABLE, rowId, REFS);
          /** A record of `replica` writing `value` whole over `field`, as `twin` or `lay` does. */
          const wrote = (replica: string, field: string, value: Value): Sent => {
            const counter = replica === REPLICA ? (this.#counter += 1) : (this.#others += 1);
            const clock = replica === REPLICA ? this.#clock : counter * 1_000;
            const fold =
              field === REFS ? this.#folded(refsRef, refsKind) : this.#folded(richRef, richKind);
            const authored = this.#authored(fold, replica, counter, clock, value);
            if (replica === REPLICA) this.#clock += authored.minted;
            const lay = field === REFS;
            return {
              ...this.#sent(
                lay ? "lay" : "twin",
                lay ? { id: rowId, field, value } : { id: rowId, [field]: value },
                counter,
                key,
                false,
                [],
                undefined,
                lay ? () => undefined : laid(Values.text(Values.get(value, "text"))),
              ),
              logged: [
                {
                  table: App.TABLE,
                  rowId,
                  field,
                  row: authored.row,
                  argument: lay ? "value" : field,
                },
              ],
              minted: authored.minted,
              clock,
            };
          };
          await this.#push([wrote(REPLICA, "rich", mirrored("ab"))]);
          await this.#push([wrote(REPLICA, REFS, [{ t: "p" }, { t: "q" }])]);
          await this.#settle();
          const savedRich = this.#folded(richRef, richKind).value(undefined);
          const savedRefs = items(this.#folded(refsRef, refsKind).value(undefined));
          const revId = Values.text(
            Registry.value(await this.#registry.mutation("notes:save", { id: rowId })),
          );
          const [p, q] = savedRefs;
          if (p === undefined || q === undefined)
            this.#fail("threw", `the restore row's items stand ${JSON.stringify(savedRefs)}`);
          await this.#push([wrote(REPLICA, "rich", mirrored("abcd"))]);
          await this.#push([wrote(REPLICA, REFS, [q, { t: "r" }])]);
          await this.#settle();
          const richView = this.#folded(richRef, richKind);
          const refsView = this.#folded(refsRef, refsKind);
          const viewed = items(refsView.value(undefined));
          const held = new Set(viewed.map(id));
          const written = savedRefs.map((item) =>
            held.has(id(item))
              ? item
              : Object.fromEntries(
                  Object.entries(Values.object(item) ?? {}).filter(([name]) => name !== "_id"),
                ),
          );
          this.#counter += 1;
          const counter = this.#counter;
          const clock = this.#clock;
          const richRow = this.#authored(
            richView,
            REPLICA,
            counter,
            clock,
            forged ? mirrored("abzz") : savedRich,
          );
          const refsRow = this.#authored(
            refsView,
            REPLICA,
            counter,
            clock + richRow.minted,
            written,
          );
          this.#clock += richRow.minted + refsRow.minted;
          const restore: Sent = {
            ...this.#sent(
              "restore",
              { id: rowId, revId },
              counter,
              key,
              false,
              [],
              undefined,
              laid(forged ? "ab" : "xab"),
            ),
            logged: [
              { table: App.TABLE, rowId, field: "rich", row: richRow.row },
              { table: App.TABLE, rowId, field: REFS, row: refsRow.row },
            ],
            minted: richRow.minted + refsRow.minted,
            clock,
          };
          await this.#push(
            [wrote(OTHER, "rich", mirrored("xabcd")), wrote(OTHER, REFS, [...viewed, { t: "s" }])],
            OTHER,
          );
          await this.#settle();
          this.#say(`before the restore: rich "${rich()}", items ${JSON.stringify(refs())}`);
          await this.#push([restore]);
          await this.#settle();
          reads += 1;
          const answered = this.#answers.get(counter) ?? "none";
          const stood = refs();
          const settled = { rich: rich(), refs: stood.map(named), answered };
          const intended = forged
            ? { rich: "ab", refs: ["p", "q", "s"], answered: "head" }
            : { rich: "xab", refs: ["p", "q", "s"], answered: "merge" };
          this.#say(
            `restore settled: ${JSON.stringify(settled)}, its edit applied at head ${JSON.stringify(intended)}`,
          );
          if (JSON.stringify(settled) !== JSON.stringify(intended)) {
            const torned = forged
              ? "a restore's row carrying ops its run never wrote"
              : "a restore beside another device's concurrent writes";
            torn.set(torned, 1);
            first.set(torned, `held ${JSON.stringify(settled)} of ${JSON.stringify(intended)}`);
          }
          const back = stood.find((item) => named(item) === "p");
          if (back !== undefined && id(back) === id(p)) {
            torn.set("a dropped item restored under its old _id", 1);
            first.set("a dropped item restored under its old _id", id(p));
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `rewrite` shape (docs/spec/fields/merge.yaml, Reads, Head; docs/spec/fields/log.yaml,
   * Unplaced, Faithful): the device lays `abcd` in a row's rich text and `p`, `q` in its
   * {@link REFS}, settled, and at that view builds a `keep` record, whose handler reads both and
   * writes the last character and the first item, its rows its edit from its view to `d` and
   * `[p]`. Another device then types `x` at the start of the rich text and appends `s`, settled,
   * and the record is pushed: its run reads the head, which holds them, and writes `d` and `[p]`,
   * deleting the other device's `x` and `s`, which its frontier does not name, `x` its first id, at
   * clock 0, which the root's clocks cannot hold (docs/spec/fields/log.yaml, Highest). Its rows applied at
   * head render `xd` and `[p, s]`, not what the run wrote, so it is a Head: rich `d`, items `[p]`
   * under `p`'s own `_id`, answered head, as plain Convex's run of it at head writes.
   */
  async rewrite(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      const kinds = this.#app.installation.kinds.get(App.TABLE);
      const richKind = kinds?.get("rich") ?? this.#fail("threw", "oracle rewrite: no kind rich");
      const refsKind = kinds?.get(REFS) ?? this.#fail("threw", "oracle rewrite: no kind refs");
      const doc = () => {
        const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (found === undefined) this.#fail("lost", `the rewrite row ${key} is gone`);
        return found;
      };
      const rich = (): string =>
        Values.text(Values.get(Registry.value(doc().rich ?? null), "text"));
      const items = (value: Value | undefined): Value[] => [...Values.items(value ?? null)];
      const named = (item: Value): string => Values.text(Values.get(item, "t") ?? null);
      const id = (item: Value): string => Values.text(Values.get(item, "_id") ?? null);
      const refs = (): Value[] => items(Registry.value(doc()[REFS] ?? null));
      const laid = (text: string) => (rows: Map<string, Row>) => {
        const was = rows.get(key);
        if (was !== undefined) rows.set(key, { ...was, rich: mirrored(text) });
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const richRef = Lineage.ref(App.TABLE, rowId, "rich");
          const refsRef = Lineage.ref(App.TABLE, rowId, REFS);
          /** A record of `replica` writing `value` whole over `field`, as `twin` or `lay` does. */
          const wrote = (replica: string, field: string, value: Value): Sent => {
            const counter = replica === REPLICA ? (this.#counter += 1) : (this.#others += 1);
            const clock = replica === REPLICA ? this.#clock : counter * 1_000;
            const fold =
              field === REFS ? this.#folded(refsRef, refsKind) : this.#folded(richRef, richKind);
            const authored = this.#authored(fold, replica, counter, clock, value);
            if (replica === REPLICA) this.#clock += authored.minted;
            const lay = field === REFS;
            return {
              ...this.#sent(
                lay ? "lay" : "twin",
                lay ? { id: rowId, field, value } : { id: rowId, [field]: value },
                counter,
                key,
                false,
                [],
                undefined,
                lay ? () => undefined : laid(Values.text(Values.get(value, "text"))),
              ),
              logged: [
                {
                  table: App.TABLE,
                  rowId,
                  field,
                  row: authored.row,
                  argument: lay ? "value" : field,
                },
              ],
              minted: authored.minted,
              clock,
            };
          };
          await this.#push([wrote(REPLICA, "rich", mirrored("abcd"))]);
          await this.#push([wrote(REPLICA, REFS, [{ t: "p" }, { t: "q" }])]);
          await this.#settle();
          const richView = this.#folded(richRef, richKind);
          const refsView = this.#folded(refsRef, refsKind);
          const viewed = items(refsView.value(undefined));
          const [p] = viewed;
          if (p === undefined)
            this.#fail("threw", `the rewrite row's items stand ${JSON.stringify(viewed)}`);
          this.#counter += 1;
          const counter = this.#counter;
          const clock = this.#clock;
          const richRow = this.#authored(richView, REPLICA, counter, clock, mirrored("d"));
          const refsRow = this.#authored(refsView, REPLICA, counter, clock + richRow.minted, [p]);
          this.#clock += richRow.minted + refsRow.minted;
          const keep: Sent = {
            ...this.#sent(
              "keep",
              { id: rowId, n: 1 },
              counter,
              key,
              false,
              [],
              undefined,
              laid("d"),
            ),
            logged: [
              { table: App.TABLE, rowId, field: "rich", row: richRow.row },
              { table: App.TABLE, rowId, field: REFS, row: refsRow.row },
            ],
            minted: richRow.minted + refsRow.minted,
            clock,
          };
          await this.#push(
            [wrote(OTHER, "rich", mirrored("xabcd")), wrote(OTHER, REFS, [...viewed, { t: "s" }])],
            OTHER,
          );
          await this.#settle();
          this.#say(`before the rewrite: rich "${rich()}", items ${JSON.stringify(refs())}`);
          await this.#push([keep]);
          await this.#settle();
          reads += 1;
          const answered = this.#answers.get(counter) ?? "none";
          const stood = refs();
          const settled = { rich: rich(), refs: stood.map(named), answered };
          const intended = { rich: "d", refs: ["p"], answered: "head" };
          this.#say(
            `rewrite settled: ${JSON.stringify(settled)}, plain Convex at head ${JSON.stringify(intended)}`,
          );
          if (JSON.stringify(settled) !== JSON.stringify(intended)) {
            torn.set("a Head deleting another device's newer ids", 1);
            first.set(
              "a Head deleting another device's newer ids",
              `held ${JSON.stringify(settled)} of ${JSON.stringify(intended)}`,
            );
          }
          const kept = stood.find((item) => named(item) === "p");
          if (kept !== undefined && id(kept) !== id(p)) {
            torn.set("a kept item under a fresh _id", 1);
            first.set("a kept item under a fresh _id", `${id(kept)} of ${id(p)}`);
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `rivals` shape (docs/spec/fields/log.yaml, Reads, Control): the device lays `-` in a row's
   * rich text and `gloss`, settled; then the view a run of its next record on the rich text takes
   * of `gloss` beside it, entered as a push's transaction takes it where its stale view differs
   * (docs/spec/fields/log.yaml, Snapshot), reads on one snapshot with another device's push typing
   * into `gloss`, and again, that push settled, on one snapshot with the settle that folds the
   * other device's typing into the rich text. Plain Convex's runs of them meet only on the row's
   * document; each read of the view that the other's writes land in, as Convex's OCC check finds
   * them, counts under its class.
   */
  async rivals(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const key = this.#key();
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const device = new Typed();
          this.#counter += 1;
          const laid = this.#counter;
          await this.#push([
            {
              ...this.#sent(
                "twin",
                { id: rowId, rich: mirrored("-"), gloss: mirrored("-") },
                laid,
                key,
                false,
                [],
                undefined,
                (rows) => {
                  const was = rows.get(key);
                  if (was !== undefined)
                    rows.set(key, { ...was, rich: mirrored("-"), gloss: mirrored("-") });
                },
              ),
              logged: ["rich", "gloss"].map((field) => ({
                ...this.#line(device, rowId, field, laid, "-"),
                argument: field,
              })),
              minted: 1,
            },
          ]);
          await this.#settle();
          const view = async (): Promise<{ reads: readonly Read[]; at: number }> => {
            const at = this.#store.now;
            await this.#registry.query("fields:view", {
              entered: true,
              fields: [
                {
                  field: Lineage.ref(App.TABLE, rowId, "gloss"),
                  kind: this.#app.installation.kinds.get(App.TABLE)?.get("gloss"),
                  dot: { writer: buffer(Writer.replica(REPLICA).bytes), counter: laid + 2 },
                  owner: { table: App.TABLE, rowId },
                },
              ],
              inserting: [],
            });
            return { reads: this.#store.queried, at };
          };
          const met = (where: string, read: readonly Read[], writes: readonly Write[]): void => {
            reads += 1;
            const landed = this.#store
              .overlap(read, writes)
              .map((each) => `${each.table}.${"index" in each ? each.index : "get"}`);
            this.#say(
              `${where}: the view read ${read.length} range(s) and document(s) (${read.map((each) => `${each.table}.${"index" in each ? each.index : "get"}`).join(", ")}), ${landed.length} met`,
            );
            if (landed.length === 0) return;
            torn.set(where, landed.length);
            first.set(where, `${landed.length} read(s) met: ${[...new Set(landed)].join(", ")}`);
          };
          const beside = await view();
          const other = new Typed();
          this.#others += 1;
          const count = this.#others;
          await this.#push(
            [
              {
                ...this.#sent(
                  "twin",
                  { id: rowId, gloss: mirrored("g-") },
                  count,
                  key,
                  false,
                  [],
                  undefined,
                  (rows) => {
                    const was = rows.get(key);
                    if (was !== undefined) rows.set(key, { ...was, gloss: mirrored("g-") });
                  },
                ),
                logged: [
                  {
                    ...this.#line(other, rowId, "gloss", count, "g", count, OTHER),
                    argument: "gloss",
                  },
                ],
                minted: 1,
              },
            ],
            OTHER,
          );
          met("a view beside another device's push", beside.reads, this.#store.since(beside.at));
          await this.#settle();
          this.#others += 1;
          const pressed = this.#others;
          await this.#push(
            [
              {
                ...this.#sent(
                  "press",
                  { id: rowId, pos: 0, text: "b" },
                  pressed,
                  key,
                  false,
                  [],
                  undefined,
                  (rows) => {
                    const was = rows.get(key);
                    if (was !== undefined) rows.set(key, { ...was, rich: mirrored("b-") });
                  },
                ),
                logged: [this.#line(other, rowId, "rich", pressed, "b", pressed, OTHER)],
                minted: 1,
              },
            ],
            OTHER,
          );
          const folded = await view();
          await this.#settle();
          met(
            "a view beside a fold of its row's other field",
            folded.reads,
            this.#store.since(folded.at),
          );
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `apart` probe (docs/spec/fields/log.yaml, Hold, Behind, Deferred): three devices each
   * write a held field of their own of one row (a list, an object, a text) by `name`: `write`,
   * whose plain write of the row folds it in the push, `edit`, which reads the row and defers, or
   * `put`, which patches it by its id unread and defers. Every device's record is viewed on the
   * same settled state, then pushed one after another and settled, `rounds` times past a first
   * round that starts the fields. Each push's transaction reads count by `table.index`, and so do
   * the reads of each push that another push of its round writes land in, and those the round's
   * settle lands in with its writes of the other fields, as Convex's OCC check finds them. Plain
   * Convex's runs of the same records meet only on the row their handlers read and patch.
   */
  async apart(rounds: number, name: "write" | "edit" | "put"): Promise<Apart> {
    return await this.#quiet(async () => {
      const reads = new Map<string, number>();
      const writes = new Map<string, number>();
      const met = new Map<string, number>();
      const settled = new Map<string, number>();
      let pushes = 0;
      const count = (into: Map<string, number>, read: readonly Read[]): void => {
        for (const each of read) {
          const at = `${each.table}.${"index" in each ? each.index : "get"}`;
          into.set(at, (into.get(at) ?? 0) + 1);
        }
      };
      const key = this.#key();
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const devices = [
            [REPLICA, "items"],
            [OTHER, "props"],
            [THIRD, "body"],
          ] as const;
          for (let round = 0; round <= rounds; round += 1) {
            const sent: [string, Sent][] = [];
            for (const [replica, field] of devices) {
              const viewed = await this.#view(key, field, new Map(), new Map(), replica);
              const was = await viewed.field.render();
              const value: Value =
                field === "items"
                  ? [...Values.items(was), { k: `r${round}` }]
                  : field === "props"
                    ? { a: `o${round}` }
                    : `${Values.text(was)}x`;
              const counter =
                replica === REPLICA
                  ? (this.#counter += 1)
                  : replica === OTHER
                    ? (this.#others += 1)
                    : (this.#thirds += 1);
              const held = [await this.#held(viewed, field, value, counter)];
              sent.push([
                replica,
                this.#sent(
                  name,
                  name === "put" ? { id, field, value } : { key, field, value },
                  counter,
                  key,
                  false,
                  held,
                  undefined,
                  (rows) => {
                    const row = rows.get(key);
                    if (row !== undefined)
                      rows.set(key, {
                        ...row,
                        [field]: value,
                        ...(name === "write" ? { n: Number(row.n) + 1 } : {}),
                      });
                  },
                ),
              ]);
            }
            const footprints: Versions["footprint"][] = [];
            for (const [replica, record] of sent) {
              await this.#push([record], replica);
              footprints.push(this.#store.footprint);
            }
            const pushed = this.#store.now;
            await this.#settle();
            const folded = this.#store.since(pushed);
            if (round === 0) continue;
            for (const [at, { reads: read, writes: wrote }] of footprints.entries()) {
              pushes += 1;
              count(reads, read);
              for (const { table } of wrote) writes.set(table, (writes.get(table) ?? 0) + 1);
              for (const [other, footprint] of footprints.entries())
                if (other !== at) count(met, this.#store.overlap(read, footprint.writes));
              const own = Lineage.ref(App.TABLE, id, devices[at]?.[1] ?? "");
              const beside = folded.filter(({ before, after }) => {
                const field = (after ?? before)?.field;
                return typeof field === "string" && field !== own;
              });
              count(settled, this.#store.overlap(read, beside));
            }
          }
        });
        return { pushes, reads, writes, met, settled };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, pushes, reads, writes, met, settled };
        throw error;
      }
    });
  }

  /**
   * The `stored` shape (docs/spec/fields/log.yaml, Walk, Adopted, Started): on each of two rows the
   * device lays `-` in the rich text alone, settled, and an operator writes `gloss` plainly to `s`,
   * which starts no field; then a `press` on the rich text, whose run reads `gloss` beside it, and a
   * `twin` typing `g` into `gloss` and writing it whole. On the first row both go in one call, so
   * the walk reaches `gloss` first beside, never started, then named; on the second each goes in a
   * call of its own, the second record viewing `gloss` alone. Both rows hold one `gloss`: the walk
   * adopts the stored value as a record alone does.
   */
  async stored(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const text = (key: string, field: string): string =>
        Values.text(
          Values.get(
            Registry.value(
              this.#store.docs(App.TABLE).find((each) => each.key === key)?.[field] ?? null,
            ),
            "text",
          ),
        );
      const row = async (walked: boolean): Promise<string> => {
        const key = this.#key();
        const local = this.#local();
        this.#counter += 1;
        await this.#push([
          this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
            rows.set(key, { ...EMPTY, key });
          }),
        ]);
        await this.#settle();
        const rowId = this.#ids.get(key) ?? "";
        const device = new Typed();
        this.#counter += 1;
        const laid = this.#counter;
        await this.#push([
          {
            ...this.#sent(
              "twin",
              { id: rowId, rich: mirrored("-") },
              laid,
              key,
              false,
              [],
              undefined,
              (rows) => {
                const was = rows.get(key);
                if (was !== undefined) rows.set(key, { ...was, rich: mirrored("-") });
              },
            ),
            logged: [{ ...this.#line(device, rowId, "rich", laid, "-"), argument: "rich" }],
            minted: 1,
          },
        ]);
        await this.#settle();
        await this.#store.write(async (ctx) => {
          await ctx.db.patch(App.TABLE, rowId, { gloss: mirrored("s") });
        });
        const was = this.#model.get(key);
        if (was !== undefined) this.#model.set(key, { ...was, gloss: mirrored("s") });
        this.#counter += 1;
        const pressed = this.#counter;
        const press: Sent = {
          ...this.#sent(
            "press",
            { id: rowId, pos: 1, text: "a" },
            pressed,
            key,
            false,
            [],
            undefined,
            (rows) => {
              const held = rows.get(key);
              if (held !== undefined) rows.set(key, { ...held, rich: mirrored("-a") });
            },
          ),
          logged: [this.#line(device, rowId, "rich", pressed, "a")],
          minted: 1,
        };
        this.#counter += 1;
        const written = this.#counter;
        const twin: Sent = {
          ...this.#sent(
            "twin",
            { id: rowId, gloss: mirrored("sg") },
            written,
            key,
            false,
            [],
            undefined,
            (rows) => {
              const held = rows.get(key);
              if (held !== undefined) rows.set(key, { ...held, gloss: mirrored("sg") });
            },
          ),
          logged: [{ ...this.#line(device, rowId, "gloss", written, "g"), argument: "gloss" }],
          minted: 1,
        };
        if (walked) await this.#push([press, twin]);
        else {
          await this.#push([press]);
          await this.#settle();
          await this.#push([twin]);
        }
        this.#say(
          `${walked ? "walked" : "alone"}: answered ${[press, twin].map((sent) => this.#answers.get(sent.counter) ?? "none").join(", ")}`,
        );
        await this.#settle();
        return text(key, "gloss");
      };
      try {
        await this.#guard(async () => {
          const walked = await row(true);
          const alone = await row(false);
          reads += 1;
          this.#say(`stored settled: gloss "${walked}" walked, "${alone}" a record a call`);
          if (walked !== alone) {
            torn.set("a stored value a walk reaches beside before it names it", 1);
            first.set(
              "a stored value a walk reaches beside before it names it",
              `walked "${walked}", a record a call "${alone}"`,
            );
          }
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `pins` shape (docs/spec/fields/log.yaml, Reads; docs/spec/fields/lineage.yaml, Row;
   * docs/spec/fields/kinds.yaml, Opaque), over {@link REFS} and {@link OUTLINE} in turn: the device
   * inserts a `blocks` row and, in the same call, a `pin` record writing two items, each nesting a
   * text and naming the block by the id the device minted for it; its run stores, in a `parents`
   * row, the `_id`, `ref` and `parent` of an item of its argument. Once both settle, the device
   * builds a second `pin` adding an item; another device's `lay` then adds one too and settles, and
   * the second `pin` is pushed after. Each stored id is held to what plain Convex's run of the same
   * records stores: a new item no `_id`, an item the row holds the `_id` the settled row renders
   * for it, its parent likewise, and the block its hosted id.
   */
  async pins(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      try {
        for (const field of [REFS, OUTLINE] as const) {
          const ran = await this.#pinned(field);
          reads += ran.reads;
          for (const [where, count] of ran.torn) torn.set(where, count);
          for (const [where, text] of ran.first) first.set(where, text);
        }
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  async #pinned(field: typeof REFS | typeof OUTLINE): Promise<Torn> {
    const torn = new Map<string, number>();
    const first = new Map<string, string>();
    let reads = 0;
    const tree = field === OUTLINE;
    const kind =
      this.#app.installation.kinds.get(App.TABLE)?.get(field) ??
      this.#fail("threw", `oracle pins: no kind ${field}`);
    const key = this.#key();
    const block = this.#key();
    const stored = (pinned: string): Doc => {
      const found = this.#store.docs(App.PARENTS).find((each) => each.key === pinned);
      if (found === undefined) this.#fail("lost", `the pins row ${pinned} is gone`);
      return found;
    };
    const items = (): readonly Value[] => {
      const found = this.#store.docs(App.TABLE).find((each) => each.key === key);
      if (found === undefined) this.#fail("lost", `the pins row ${key} is gone`);
      return Values.items(Registry.value(found[field] ?? null));
    };
    const spelled = (value: Value, from: string, to: string): Value => {
      if (value === from) return to;
      if (Array.isArray(value)) return value.map((item) => spelled(item, from, to));
      const fields = Values.object(value);
      if (fields === undefined) return value;
      return Object.fromEntries(
        Object.entries(fields).map(([name, item]) => [name, spelled(item ?? null, from, to)]),
      );
    };
    const pin = (
      rowId: string,
      pinned: string,
      value: Value,
      pick: string,
      logged: { row: ArrayBuffer; minted: number },
      clock: number,
    ): Sent => {
      const local = this.#local(App.PARENTS);
      this.#counter += 1;
      return {
        ...this.#sent(
          "pin",
          { id: rowId, key: pinned, field, value, pick },
          this.#counter,
          pinned,
          false,
          [],
          local,
          () => undefined,
        ),
        logged: [{ table: App.TABLE, rowId, field, row: logged.row, argument: "value" }],
        minted: logged.minted,
        clock,
      };
    };
    const judge = (record: string, pinned: string, want: Record<string, string>): void => {
      const row = stored(pinned);
      for (const [name, plain] of Object.entries(want)) {
        reads += 1;
        const held = Values.text(Registry.value(row[name] ?? "none"));
        this.#say(`${field} ${record} stored ${name} ${held}, plain Convex ${plain}`);
        if (held === plain) continue;
        const where = `${field} ${record} ${name}`;
        torn.set(where, 1);
        first.set(where, `stored ${held}, plain Convex ${plain}`);
      }
    };
    await this.#guard(async () => {
      const local = this.#local();
      this.#counter += 1;
      const clocked = (sent: Sent): Sent => {
        const clock = this.#clock;
        this.#clock += 1;
        return { ...sent, clock, minted: 1 };
      };
      await this.#push([
        clocked(
          this.#sent(
            "born",
            { key, field, value: [] },
            this.#counter,
            key,
            false,
            [],
            local,
            (rows) => {
              rows.set(key, { ...EMPTY, key });
            },
          ),
        ),
      ]);
      await this.#settle();
      const rowId = this.#ids.get(key) ?? "";
      const ref = Lineage.ref(App.TABLE, rowId, field);
      const minted = this.#local(App.BLOCKS);
      this.#counter += 1;
      const inserted = clocked(
        this.#sent(
          "block",
          { key: block },
          this.#counter,
          block,
          false,
          [],
          minted,
          () => undefined,
        ),
      );
      let clock = this.#clock;
      const written: Value[] = tree
        ? [
            { t: "a", ref: minted },
            { t: "b", parent: 0, ref: minted },
          ]
        : [{ t: "a", ref: minted }, { t: "b" }];
      const once = this.#authored(
        this.#folded(ref, kind),
        REPLICA,
        this.#counter + 1,
        clock,
        written,
      );
      const pinnedOnce = `${key}:1`;
      const opening = pin(rowId, pinnedOnce, written, "a", once, clock);
      clock += once.minted;
      await this.#push([inserted, opening]);
      await this.#settle();
      const hosted = this.#ids.get(block) ?? "";
      this.#say(`${field} after the first pin: ${JSON.stringify(items())}`);
      const viewed = this.#folded(ref, kind);
      const seen = Values.items(viewed.value(undefined));
      const pick = tree ? "b" : "a";
      const added = tree
        ? {
            t: "c",
            parent:
              Values.get(seen.find((item) => Values.get(item, "t") === "b") ?? null, "_id") ?? null,
          }
        : { t: "c" };
      const argued = spelled([...seen, added], minted, hosted);
      const twice = this.#authored(viewed, REPLICA, this.#counter + 1, clock, argued);
      this.#say(`${field} the device's second pin argues ${JSON.stringify(argued)}`);
      const pinnedTwice = `${key}:2`;
      const second = pin(rowId, pinnedTwice, argued, pick, twice, clock);
      this.#clock = clock + twice.minted;
      const other = this.#folded(ref, kind);
      const shown = Values.items(other.value(undefined));
      this.#others += 1;
      const turn = this.#others;
      const laying = spelled([...shown, { t: "x" }], minted, hosted);
      const laid = this.#authored(other, OTHER, turn, turn * 1_000, laying);
      await this.#push(
        [
          {
            ...this.#sent(
              "lay",
              { id: rowId, field, value: laying },
              turn,
              key,
              false,
              [],
              undefined,
              () => undefined,
            ),
            logged: [{ table: App.TABLE, rowId, field, row: laid.row, argument: "value" }],
            minted: laid.minted,
            clock: turn * 1_000,
          },
        ],
        OTHER,
      );
      const before = { ...this.#store.metered };
      await this.#push([second]);
      const spent = this.#store.metered;
      this.#say(
        `${field} the second pin's push spent ${JSON.stringify(Object.fromEntries(Object.entries(spent).map(([name, count]) => [name, Number(count) - Number(Reflect.get(before, name) ?? 0)])))}`,
      );
      await this.#settle();
      const settled = items();
      this.#say(`${field} settled: ${JSON.stringify(settled)}`);
      const named = (text: string): Value | undefined =>
        settled.find((item) => Values.get(item, "t") === text);
      const id = (text: string, name = "_id"): string =>
        Values.text(Values.get(named(text) ?? null, name) ?? "none");
      if (["a", "b", "c", "x"].some((text) => named(text) === undefined))
        this.#fail("lost", `the pins row ${key} settled ${JSON.stringify(settled)}`);
      judge("first pin", pinnedOnce, { pin: "none", ref: hosted, under: "none" });
      judge("second pin", pinnedTwice, {
        pin: id(pick),
        ref: hosted,
        under: tree ? id(pick, "parent") : "none",
      });
    });
    return { reads, torn, first };
  }

  /** `replica`'s row of its record `counter` writing `written` over `fold`, at `fold`'s frontier,
   * its ids minted from `clock`, and how many ids it mints. */
  #authored(
    fold: Fold,
    replica: string,
    counter: number,
    clock: number,
    written: Value,
  ): { row: ArrayBuffer; minted: number } {
    const writer = Writer.replica(replica);
    const frontier = fold.frontier();
    const ops = fold.write(frontier, [writer, counter + 1], [writer, clock], written);
    let minted = 0;
    for (const { form } of ops)
      minted +=
        form.kind === "insert"
          ? Array.from(form.text).length
          : form.kind === "place"
            ? form.values.length
            : form.kind === "move"
              ? 1
              : 0;
    return {
      row: buffer(new LogRow(writer, counter + 1, UNLANDED, frontier, ops).encode()),
      minted,
    };
  }

  /** The device's fold of the field `ref` names, every row the log holds of it applied in log
   * order but a refused one. */
  #folded(ref: string, kind: Kind): Fold {
    const fold = new Fold(kind, Fold.TOP);
    const rows = this.#store
      .docs("fieldLog")
      .filter((doc) => doc.field === ref && doc.verdict !== "refused");
    const at = (doc: Doc): number => Number(doc.ts);
    rows.sort((a, b) => at(a) - at(b) || Number(a.seq) - Number(b.seq));
    for (const doc of rows) {
      const bytes = doc.row;
      if (bytes instanceof ArrayBuffer) fold.apply(LogRow.decode(new Uint8Array(bytes)));
    }
    return fold;
  }

  /**
   * The `wait` shape (docs/spec/fields/log.yaml, Hold, Owed; docs/spec/principles.yaml, NoLoss,
   * Convex): a `tag` record inserts a `parents` row and appends to a row's held `body`, settled at
   * {@link GROWN} characters, while another device's {@link POISON} characters of `body` are logged
   * unfolded, a backlog no push folds (its fold would pass a document's bytes, which only the
   * settle's isolated fold flips). The record is answered `held`, its counter unspent, and waits
   * until `embedded:pull` `owed` answers its row's key; then, in case `applied`, its resend is
   * applied; in `shrunk`, the other device logs as much again before the resend, which is refused
   * `EMBEDDED_INADMISSIBLE` `limitExceeded` for its backlog did not shrink; in `gone`, a plain
   * delete of the row before the wait answers the key `gone`, and the resend meets the deleted row
   * as plain Convex's run would, refused `EMBEDDED_REJECTED`. In every case the inserted row and
   * the append are in the store together or not at all.
   */
  async wait(): Promise<Waited> {
    return await this.#quiet(async () => {
      const cases: Waited["cases"][number][] = [];
      try {
        for (const name of ["applied", "shrunk", "gone"] as const)
          await this.#guard(async () => {
            const key = this.#key();
            const inserted = this.#key();
            const local = this.#local();
            this.#counter += 1;
            await this.#push([
              this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
                rows.set(key, { ...EMPTY, key });
              }),
            ]);
            await this.#settle();
            await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
            await this.#settle();
            const id = this.#ids.get(key);
            if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
            const poison = async (size: number): Promise<void> => {
              for (const [replica, typed] of [
                [OTHER, "c"],
                [THIRD, "d"],
              ] as const) {
                const other = await this.#view(key, "body", new Map(), new Map(), replica);
                const lagging = `${Values.text(await other.field.render())}${typed.repeat(size)}`;
                const counter = replica === OTHER ? (this.#others += 1) : (this.#thirds += 1);
                await this.#push(
                  [
                    this.#sent(
                      "jot",
                      { id, body: lagging },
                      counter,
                      key,
                      false,
                      [
                        {
                          ...(await this.#held(other, "body", lagging, counter)),
                          argument: "body",
                        },
                      ],
                      undefined,
                      () => undefined,
                    ),
                  ],
                  replica,
                );
              }
            };
            await poison(POISON);
            const viewed = await this.#view(key, "body", new Map(), new Map());
            const value = `${Values.text(await viewed.field.render())}b`;
            const parent = this.#local(App.PARENTS);
            this.#counter += 1;
            const counter = this.#counter;
            const record = this.#sent(
              "tag",
              { key: inserted, id, body: value },
              counter,
              inserted,
              false,
              [{ ...(await this.#held(viewed, "body", value, counter)), argument: "body" }],
              parent,
              (rows) => {
                const row = rows.get(key);
                if (row !== undefined) rows.set(key, { ...row, body: value });
              },
            );
            if (name === "shrunk") this.#onPassed = () => poison(POISON / 3);
            if (name === "gone")
              this.#onHeld = async () => {
                await this.#registry.mutation("notes:remove", { key });
                this.#model.delete(key);
              };
            const passes = this.#passes.length;
            const at = { ...this.#store.metered };
            try {
              await this.#push([record]);
            } catch (error) {
              if (!(error instanceof Stop) || error.failure.check !== "refused") throw error;
            }
            const now = this.#store.metered;
            const answers = [
              ...(this.#waited.has(`${REPLICA}:${counter}`) ? ["held"] : []),
              this.#answers.get(counter) ?? "none",
            ];
            const spent = `${now.ranges - at.ranges} index ranges, ${now.read - at.read + now.gets - at.gets} documents read, ${now.written - at.written} written`;
            cases.push({ name, answers, passes: this.#passes.slice(passes), spent });
            this.#say(`${name}: tag #${counter} answered ${answers.join(", then ")}; ${spent}`);
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0)
              this.#fail("threw", `a scheduled job failed: ${failed.join("; ")}`);
            const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
            // The other devices' appends interleave with the record's as the engine merges them,
            // which the plain model does not: it takes the row's text as the settle left it.
            const modeled = this.#model.get(key);
            if (doc !== undefined && modeled !== undefined)
              this.#model.set(key, {
                ...modeled,
                body: Values.text(Registry.value(doc.body ?? "")),
              });
            const there = [
              this.#store.docs(App.PARENTS).some((each) => each.key === inserted),
              doc !== undefined && Values.text(Registry.value(doc.body ?? "")).includes("b"),
            ];
            if (there[0] !== there[1])
              this.#fail(
                "lost",
                `${name}: tag #${counter} torn: inserted ${there[0]}, its append ${there[1]}`,
              );
            const expected =
              name === "applied"
                ? ["held", "merge"]
                : name === "shrunk"
                  ? ["held", "limitExceeded EMBEDDED_INADMISSIBLE limitExceeded"]
                  : ["held", "rejected EMBEDDED_REJECTED"];
            const pass = name === "gone" ? "gone" : "through";
            if (answers.join("|") !== expected.join("|") || cases.at(-1)?.passes[0] !== pass)
              this.#fail(
                "refused",
                `${name}: tag #${counter} answered ${answers.join(", then ")} (its row ${cases.at(-1)?.passes.join(", ") ?? ""}), not ${expected.join(", then ")} (its row ${pass})`,
              );
          });
        return { cases };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, cases };
        throw error;
      }
    });
  }

  /**
   * The `whole` shape (docs/spec/fields/log.yaml, Deferred, Hold; docs/spec/principles.yaml,
   * NoLoss): a `tag` record inserts a `parents` row and appends {@link LAGGED} characters to a
   * row's held `body`, by its id unread, over `body` grown and settled to {@link GROWN} characters
   * and another device's {@link SPANNED} characters of `body` its push logged and no settle folded:
   * the record's run, on the settled row, fits a document's bytes, and the row's hold, folding the
   * other device's rows before the record's own, does not. Whether its push applies it or refuses
   * it, the record is in both rows or in neither. Both are read after the push and after every
   * settle job; a read where the inserted row and the append are not both there or both absent
   * counts under its class.
   */
  async whole(): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const [key, inserted] = [this.#key(), this.#key()];
      const read = (where: string): void => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the whole row ${key} is gone`);
        const there = [
          this.#store.docs(App.PARENTS).some((each) => each.key === inserted),
          Values.text(Registry.value(doc.body ?? "")).includes("b"),
        ];
        reads += 1;
        if (there[0] === there[1]) return;
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where))
          first.set(where, `inserted ${there[0]}, the held text's append ${there[1]}`);
      };
      const settle = async (): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the whole row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          read(`deployment after job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
      };
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const other = await this.#view(key, "body", new Map(), new Map(), OTHER);
          const lagging = `${Values.text(await other.field.render())}${"c".repeat(SPANNED)}`;
          await this.#push(
            [
              this.#sent(
                "jot",
                { id, body: lagging },
                0,
                key,
                false,
                [{ ...(await this.#held(other, "body", lagging, 0)), argument: "body" }],
                undefined,
                () => undefined,
              ),
            ],
            OTHER,
          );
          read("deployment after the other device's push");
          const viewed = await this.#view(key, "body", new Map(), new Map());
          const value = `${Values.text(await viewed.field.render())}${"b".repeat(LAGGED)}`;
          const parent = this.#local(App.PARENTS);
          this.#counter += 1;
          const counter = this.#counter;
          const record = this.#sent(
            "tag",
            { key: inserted, id, body: value },
            counter,
            inserted,
            false,
            [{ ...(await this.#held(viewed, "body", value, counter)), argument: "body" }],
            parent,
            (rows) => {
              const row = rows.get(key);
              if (row !== undefined) rows.set(key, { ...row, body: value });
            },
          );
          const at = { ...this.#store.metered };
          try {
            await this.#push([record]);
          } catch (error) {
            if (!(error instanceof Stop) || error.failure.check !== "refused") throw error;
            this.#say(error.failure.message.slice(0, 600));
          }
          const now = this.#store.metered;
          this.#say(
            `tag #${counter} answered ${this.#answers.get(counter) ?? "none"}; its push ${now.ranges - at.ranges} index ranges, ${now.read - at.read + now.gets - at.gets} documents read, ${now.written - at.written} written`,
          );
          read("deployment after push");
          await settle();
          read("deployment settled");
          const held = Values.text(
            Registry.value(
              this.#store.docs(App.TABLE).find((each) => each.key === key)?.body ?? "",
            ),
          );
          this.#say(
            `settled: body holds ${held.length} characters, the other device's ${held.includes("c") ? "applied" : "refused"}`,
          );
        });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * The `labeled` shape (docs/spec/fields/log.yaml, Hold; docs/spec/principles.yaml, NoLoss,
   * Convex): one call of two records over a row whose held `body` was grown and settled to
   * {@link GROWN} characters. The first sets `body` to {@link FILLED} characters by the row's id
   * unread, which fit a document beside the row's other fields: a `tag`, which inserts a `parents`
   * row too, or a `jot`, which writes the body alone and defers its fold. The second sets the row's
   * plain `label` to {@link LABEL} characters, which beside that body do not: a `label`, or with
   * `via` `relabel`, a `relabel` whose nested `label` call writes it (docs/spec/mutations/nested.yaml,
   * Seated). Plain Convex applies the first and refuses the second, whose patch would leave the row
   * past a document's bytes. A read where the inserted row and the body's append are not both there
   * or both absent counts under its class, and so does an answer that refuses the first record or
   * applies the second, or a settled row whose body holds no append or whose label is written.
   */
  async labeled(via: "label" | "relabel" = "label"): Promise<Torn> {
    return await this.#quiet(async () => {
      const torn = new Map<string, number>();
      const first = new Map<string, string>();
      let reads = 0;
      const count = (where: string, what: string): void => {
        torn.set(where, (torn.get(where) ?? 0) + 1);
        if (!first.has(where)) first.set(where, what);
      };
      const row = (key: string): Doc => {
        const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
        if (doc === undefined) this.#fail("lost", `the labeled row ${key} is gone`);
        return doc;
      };
      const appended = (key: string): boolean =>
        Values.text(Registry.value(row(key).body ?? "")).includes("b");
      const labeled = (key: string): number =>
        Values.text(Registry.value(row(key).label ?? "")).length;
      const shown = (key: string): string => {
        const body = Values.text(Registry.value(row(key).body ?? ""));
        return `body ${body.length} characters (${appended(key) ? "appended" : "unappended"}), label ${labeled(key)}`;
      };
      const settle = async (read: (where: string) => void): Promise<void> => {
        for (let runs = 0; ; runs += 1) {
          if (runs >= JOBS) this.#fail("threw", `the labeled row's settle ran ${JOBS} jobs`);
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
          read(`after job ${(this.#registry.last ?? "").split(":").pop() ?? ""}`);
        }
      };
      // The shape judges the call's answers itself; the model takes the body the row was left.
      const kept = (key: string): void => {
        const modeled = this.#model.get(key);
        if (modeled !== undefined)
          this.#model.set(key, {
            ...modeled,
            body: Values.text(Registry.value(row(key).body ?? "")),
          });
      };
      const answered = (counter: number): string => this.#answers.get(counter) ?? "none";
      const applied = (counter: number): boolean =>
        ["merge", "head", "none"].includes(answered(counter).split(" ")[0] ?? "");
      try {
        for (const writer of ["tag", "jot"] as const)
          await this.#guard(async () => {
            const { key, id, viewed } = await this.#grown();
            const inserted = this.#key();
            const read = (where: string): void => {
              reads += 1;
              if (writer === "jot") return;
              const there = [
                this.#store.docs(App.PARENTS).some((each) => each.key === inserted),
                appended(key),
              ];
              if (there[0] !== there[1])
                count(where, `inserted ${there[0]}, the held text's append ${there[1]}`);
            };
            const value = `${viewed}${"b".repeat(FILLED - viewed.length)}`;
            const viewing = await this.#view(key, "body", new Map(), new Map());
            const parent = writer === "tag" ? this.#local(App.PARENTS) : undefined;
            this.#counter += 1;
            const written: Sent = {
              ...this.#sent(
                writer,
                writer === "tag" ? { key: inserted, id, body: value } : { id, body: value },
                this.#counter,
                writer === "tag" ? inserted : key,
                false,
                [
                  {
                    ...(await this.#held(viewing, "body", value, this.#counter)),
                    argument: "body",
                  },
                ],
                parent,
                () => undefined,
              ),
              asked: true,
            };
            const labeling = this.#labeling(via, key, id, "l".repeat(LABEL));
            for (let left: Sent[] = [written, labeling]; left.length > 0;) {
              left = left.slice((await this.#push(left)).answered);
              read(`after a push of ${left.length} record(s) left`);
            }
            const answers = `${writer} #${written.counter} answered ${answered(written.counter)}, ${via} #${labeling.counter} answered ${answered(labeling.counter)}`;
            this.#say(`${writer} then ${via}: ${answers}; the row ${shown(key)}`);
            await settle(read);
            read("settled");
            this.#say(`${writer} then ${via} settled: the row ${shown(key)}`);
            kept(key);
            if (
              !applied(written.counter) ||
              applied(labeling.counter) ||
              !appended(key) ||
              labeled(key) > 0
            )
              count(
                `${writer} then ${via} apart from plain Convex`,
                `${answers}, the settled row ${shown(key)}, where plain Convex applies the ${writer} and refuses the ${via}`,
              );
          });
        return { reads, torn, first };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, reads, torn, first };
        throw error;
      }
    });
  }

  /**
   * docs/spec/fields/log.yaml, Hold: one call of a `jot` setting a row's held `body`, which
   * defers its fold, then `n` `label`s of the same row, each a plain write that fits beside it, as
   * plain Convex applies them all. `applies` counts the records the chunk fields apply and
   * `crossed` every function call the pushes made, by name.
   */
  async labels(
    n: number,
    applies?: Applies,
  ): Promise<{
    failure?: Failure;
    crossed: ReadonlyMap<string, { calls: number; args: number; result: number }>;
  }> {
    return await this.#quiet(async () => {
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          const { key, id, viewed } = await this.#grown();
          const value = `${viewed}${"b".repeat(1_000)}`;
          const viewing = await this.#view(key, "body", new Map(), new Map());
          this.#counter += 1;
          const sent: Sent[] = [
            this.#sent(
              "jot",
              { id, body: value },
              this.#counter,
              key,
              false,
              [{ ...(await this.#held(viewing, "body", value, this.#counter)), argument: "body" }],
              undefined,
              () => undefined,
            ),
          ];
          for (let at = 0; at < n; at += 1)
            sent.push(this.#labeling("label", key, id, `label ${at}`));
          this.#registry.crossings = crossed;
          applies?.open();
          try {
            for (let left = sent, pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8 + n) this.#fail("threw", `the ${n} labels never answered`);
              left = left.slice((await this.#push(left)).answered);
            }
          } finally {
            applies?.close();
            this.#registry.crossings = undefined;
          }
          const modeled = this.#model.get(key);
          if (modeled !== undefined) this.#model.set(key, { ...modeled, body: value });
          await this.#settle();
          const refused = sent.filter(
            ({ counter }) =>
              !["merge", "head", "none"].includes(
                (this.#answers.get(counter) ?? "none").split(" ")[0] ?? "",
              ),
          );
          const label = Values.text(Registry.value(this.#row(key).label ?? ""));
          const body = Values.text(Registry.value(this.#row(key).body ?? ""));
          this.#say(
            `jot then ${n} labels: ${refused.length} refused, label ${JSON.stringify(label)}, body ${body.length} characters`,
          );
          if (refused.length > 0 || label !== `label ${n - 1}` || body !== value)
            this.#fail(
              "refused",
              `jot then ${n} labels: ${refused.map(({ name, counter }) => `${name} #${counter} ${this.#answers.get(counter) ?? ""}`).join(", ")}; label ${JSON.stringify(label)}, body ${body.length} characters, plain Convex applies each`,
            );
        });
        return { crossed };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, crossed };
        throw error;
      }
    });
  }

  /** The deployment's `notes` row of `key`. */
  #row(key: string): Doc {
    const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
    if (doc === undefined) this.#fail("lost", `the row ${key} is gone`);
    return doc;
  }

  /** A row inserted and its held `body` grown to {@link GROWN} characters, settled: its key, its
   * hosted id and the body a view of it renders. */
  async #grown(): Promise<{ key: string; id: string; viewed: string }> {
    const key = this.#key();
    const local = this.#local();
    this.#counter += 1;
    await this.#push([
      this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
        rows.set(key, { ...EMPTY, key });
      }),
    ]);
    await this.#settle();
    await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
    await this.#settle();
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
    const viewed = await this.#view(key, "body", new Map(), new Map());
    return { key, id, viewed: Values.text(await viewed.field.render()) };
  }

  /** A record setting the plain `label` of `key`'s row, `id`, to `label`: a `label`, or a
   * `relabel` whose nested call writes it. Its answer is its shape's to judge. */
  #labeling(via: "label" | "relabel", key: string, id: string, label: string): Sent {
    this.#counter += 1;
    return {
      ...this.#sent(via, { id, label }, this.#counter, key, false, [], undefined, () => undefined),
      asked: true,
    };
  }

  /** A `jot` record appending `typing` to each held text of `key`'s row that `written` names, each
   * viewed as the deployment settled it. */
  async #jot(key: string, written: readonly string[], typing: string): Promise<Sent> {
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", `the device holds no id for ${key}`);
    this.#counter += 1;
    const counter = this.#counter;
    const values: Record<string, string> = {};
    const held: HeldSent[] = [];
    for (const field of written) {
      const name = [...this.#app.kinds.keys()].find((each) => each === field);
      if (name === undefined) this.#fail("threw", `jot names no held text ${field}`);
      const viewed = await this.#view(key, name, new Map(), new Map());
      const value = `${Values.text(await viewed.field.render())}${typing}`;
      values[field] = value;
      held.push({ ...(await this.#held(viewed, name, value, counter)), argument: field });
    }
    return this.#sent("jot", { id, ...values }, counter, key, false, held, undefined, (model) => {
      const row = model.get(key);
      if (row !== undefined) model.set(key, { ...row, ...values });
    });
  }

  /**
   * A `twin` record appending `typing` to each rich text of `key`'s row that `texts` names, leaving
   * the text it names: its device's row a field, each inserting the character after the field's
   * last over every row its log holds, and its run patching the row by its id unread with the
   * texts, so it merges and defers.
   */
  #twin(device: Typed, key: string, typing: string, texts: ReadonlyMap<string, string>): Sent {
    const rowId = this.#ids.get(key) ?? "";
    this.#counter += 1;
    const counter = this.#counter;
    const logged = [...texts.keys()].map((field) => ({
      ...this.#line(device, rowId, field, counter, typing),
      argument: field,
    }));
    const values = Object.fromEntries([...texts].map(([field, text]) => [field, mirrored(text)]));
    const rich = texts.get("rich");
    return {
      ...this.#sent(
        "twin",
        { id: rowId, ...values },
        counter,
        key,
        false,
        [],
        undefined,
        (rows) => {
          const was = rows.get(key);
          if (was !== undefined && rich !== undefined)
            rows.set(key, { ...was, rich: mirrored(rich) });
        },
      ),
      logged,
      minted: typing.length,
    };
  }

  /**
   * A `span` record inserting `key`'s `parents` row and appending to the rich text of each row `typed`
   * names, each by its id unread: an effect beyond one row's collaborative fields
   * (docs/spec/fields/log.yaml, Deferred).
   */
  #span(
    key: string,
    clock: number,
    typed: readonly { device: Typed; key: string; typing: string; text: string }[],
  ): Sent {
    const local = this.#local(App.PARENTS);
    this.#counter += 1;
    const counter = this.#counter;
    let minted = clock;
    const [a, b] = typed.map(({ device, key: row, typing, text }, at) => {
      const first = minted;
      minted += typing.length;
      return {
        key: row,
        rowId: this.#ids.get(row) ?? "",
        text,
        argument: at === 0 ? "ra" : "rb",
        logged: this.#line(device, this.#ids.get(row) ?? "", "rich", counter, typing, first),
      };
    });
    if (a === undefined || b === undefined) this.#fail("threw", "a span names two rows");
    return {
      ...this.#sent(
        "span",
        { key, a: a.rowId, b: b.rowId, ra: mirrored(a.text), rb: mirrored(b.text) },
        counter,
        key,
        false,
        [],
        local,
        (rows) => {
          for (const { key: row, text } of [a, b]) {
            const was = rows.get(row);
            if (was !== undefined) rows.set(row, { ...was, rich: mirrored(text) });
          }
        },
      ),
      logged: [a, b].map(({ logged, argument }) => ({ ...logged, argument })),
      minted: minted - clock,
      clock,
    };
  }

  /** The device's row of `rowId`'s rich text `field` for record `counter`: `typing` inserted after
   * the field's last character, its first id minted at `at` by `replica`, over every row its log
   * holds. */
  #line(
    device: Typed,
    rowId: string,
    field: string,
    counter: number,
    typing: string,
    at = counter,
    replica = REPLICA,
  ): Omit<LoggedSent, "argument"> {
    const writer = Writer.replica(replica);
    const id = new Id(writer, at);
    const held = device.seen.get(field) ?? new Map<string, number>();
    const ref = Lineage.ref(App.TABLE, rowId, field);
    for (const doc of this.#store.docs("fieldLog"))
      if (doc.field === ref && typeof doc.writer === "string" && typeof doc.counter === "number")
        held.set(doc.writer, Math.max(held.get(doc.writer) ?? 0, doc.counter));
    const frontier = new Frontier(
      [...held].flatMap(([hex, at]) => {
        const named = Hex.decode(hex);
        return named === undefined ? [] : [[new Writer(named), at] as const];
      }),
    );
    const op = {
      path: [],
      form: {
        kind: "insert" as const,
        left: device.last.get(field),
        right: undefined,
        side: "right" as const,
        first: id,
        text: typing,
      },
    };
    const row = new LogRow(writer, counter + 1, 0, frontier, [op]);
    device.last.set(field, id);
    held.set(writer.hex, counter + 1);
    device.seen.set(field, held);
    return { table: App.TABLE, rowId, field, row: buffer(row.encode()) };
  }

  /**
   * docs/spec/fields/log.yaml, Control: what the settle of one row of `f` rich texts spends, the
   * documents and index ranges of every job it runs, counted by the store: once after a record
   * writing the first field alone, then after one writing all `f`, each over a row the record
   * before started and settled.
   */
  async seeks(f: number, held = false): Promise<Seeks> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const fields = (held ? ["body", NOTE, ...TEXTS] : ["rich", "gloss", ...GLOSSES]).slice(0, f);
      const device = new Typed();
      const texts = new Map(fields.map((field) => [field, ""]));
      const append = async (written: readonly string[], typing: string): Promise<Sent> => {
        if (held) return await this.#jot(key, written, typing);
        const next = new Map(
          written.map((field) => [field, `${texts.get(field) ?? ""}${typing}`] as const),
        );
        for (const [field, text] of next) texts.set(field, text);
        return this.#twin(device, key, typing, next);
      };
      const spent = async (): Promise<Settled> => {
        const at = { ...this.#store.metered };
        let jobs = 0;
        for (; jobs < JOBS; jobs += 1) {
          const before = this.#registry.job;
          const failed = await this.#registry.step();
          if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
          if (this.#registry.job === before) break;
        }
        const now = this.#store.metered;
        return {
          jobs,
          ranges: now.ranges - at.ranges,
          documents: now.read - at.read + now.gets - at.gets,
          written: now.written - at.written,
        };
      };
      let one: Settled | undefined;
      let all: Settled | undefined;
      let failure: Failure | undefined;
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          await this.#push([await append(fields, "a")]);
          await this.#settle();
          await this.#push([await append(fields.slice(0, 1), "b")]);
          one = await spent();
          await this.#push([await append(fields, "c")]);
          all = await spent();
        });
      } catch (error) {
        if (!(error instanceof Stop)) throw error;
        failure = error.failure;
      }
      return {
        ...(failure === undefined ? {} : { failure }),
        one: one ?? { jobs: 0, ranges: 0, documents: 0, written: 0 },
        all: all ?? { jobs: 0, ranges: 0, documents: 0, written: 0 },
      };
    });
  }

  /**
   * docs/spec/fields/log.yaml, Reads: what a push spends on a row whose first `f` rich texts are
   * started, once for one `press` on its rich text replayed alone and once for {@link AWAY} of them
   * in one call, which its walk runs together: the index ranges and documents the push read, and
   * the calls and reads of the component's views and walks, by name.
   */
  async heads(f: number): Promise<{
    readonly failure?: Failure;
    readonly alone: Settled;
    readonly walked: Settled;
    readonly views: string;
  }> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const fields = ["rich", "gloss", ...GLOSSES].slice(0, f);
      const crossings = new Map<string, { calls: number; args: number; result: number }>();
      const spent = async (push: () => Promise<unknown>): Promise<Settled> => {
        const at = { ...this.#store.metered };
        this.#registry.crossings = crossings;
        try {
          await push();
        } finally {
          this.#registry.crossings = undefined;
        }
        const now = this.#store.metered;
        return {
          jobs: 0,
          ranges: now.ranges - at.ranges,
          documents: now.read - at.read + now.gets - at.gets,
          written: now.written - at.written,
        };
      };
      let alone: Settled | undefined;
      let walked: Settled | undefined;
      let failure: Failure | undefined;
      try {
        await this.#guard(async () => {
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const rowId = this.#ids.get(key) ?? "";
          const device = new Typed();
          this.#counter += 1;
          const counter = this.#counter;
          await this.#push([
            {
              ...this.#sent(
                "twin",
                { id: rowId, ...Object.fromEntries(fields.map((field) => [field, mirrored("-")])) },
                counter,
                key,
                false,
                [],
                undefined,
                (rows) => {
                  const was = rows.get(key);
                  if (was !== undefined)
                    rows.set(key, {
                      ...was,
                      ...Object.fromEntries(fields.map((field) => [field, mirrored("-")])),
                    });
                },
              ),
              logged: fields.map((field) => ({
                ...this.#line(device, rowId, field, counter, "-"),
                argument: field,
              })),
              minted: 1,
            },
          ]);
          await this.#settle();
          let length = 1;
          const press = (): Sent => {
            this.#counter += 1;
            const at = this.#counter;
            const pos = length;
            length += 1;
            return {
              ...this.#sent(
                "press",
                { id: rowId, pos, text: "a" },
                at,
                key,
                false,
                [],
                undefined,
                (rows) => {
                  const was = rows.get(key);
                  if (was !== undefined)
                    rows.set(key, {
                      ...was,
                      rich: mirrored(
                        typed(Values.text(Values.get(was.rich ?? null, "text")), pos, "a"),
                      ),
                    });
                },
              ),
              logged: [this.#line(device, rowId, "rich", at, "a")],
              minted: 1,
            };
          };
          alone = await spent(async () => await this.#push([press()]));
          await this.#settle();
          const call = Array.from({ length: AWAY }, () => press());
          walked = await spent(async () => await this.#push(call));
        });
      } catch (error) {
        if (!(error instanceof Stop)) throw error;
        failure = error.failure;
      }
      const views = [...crossings]
        .filter(([name]) => name.includes("fields:view") || name.includes("fields:walk"))
        .map(([name, { calls }]) => `${name} ${calls}`)
        .join(", ");
      return {
        ...(failure === undefined ? {} : { failure }),
        alone: alone ?? { jobs: 0, ranges: 0, documents: 0, written: 0 },
        walked: walked ?? { jobs: 0, ranges: 0, documents: 0, written: 0 },
        views,
      };
    });
  }

  /** `body` under the entropy its seed starts, what the deployment's functions log kept as its
   * lines under `ORACLE_DEBUG` alone, as Convex keeps a function's logs apart. */
  async #quiet<T>(body: () => Promise<T>): Promise<T> {
    const kept = { log: console.log, error: console.error, warn: console.warn };
    const said = (...args: unknown[]): void => {
      if (process.env.ORACLE_DEBUG !== undefined)
        this.#say(
          `debug log: ${args
            .map((arg) => message(arg))
            .join(" ")
            .slice(0, 300)}`,
        );
    };
    Object.assign(console, { log: said, error: said, warn: said });
    try {
      return await withEntropy(EPOCH, EntropyStream.seeded(`replay:${this.seed}`), body);
    } finally {
      Object.assign(console, kept);
    }
  }

  async #run(): Promise<Replayed> {
    try {
      const calls = Math.min(this.most, 3 + this.#random.below(6));
      for (; this.#step < calls; this.#step += 1) {
        if (this.#random.next() < 0.5) await this.#settle();
        await this.#guard(async () => await this.#call());
      }
      await this.#guard(async () => {
        await this.#settle();
      });
      return this.#ran();
    } catch (error) {
      if (error instanceof Stop) return this.#ran(error.failure);
      throw error;
    }
  }

  #ran(failure?: Failure): Replayed {
    return {
      ...(failure === undefined ? {} : { failure }),
      calls: this.#calls,
      records: this.#records,
      outcomes: this.#outcomes,
      flipped: this.#flipped.size,
      costs: this.#costs.failures,
    };
  }

  async #guard(body: () => Promise<void>): Promise<void> {
    try {
      await body();
    } catch (error) {
      if (error instanceof Stop) throw error;
      if (process.env.ORACLE_DEBUG !== undefined && error instanceof Error)
        this.#say(`debug stack: ${error.stack ?? ""}`);
      const text = message(error);
      this.#fail(
        text.includes("INVARIANT") || text.includes("Invariant") ? "invariant" : "threw",
        text,
      );
    }
  }

  /** Every scheduled job run until none is left, then every row held to the model. */
  async #settle(most = JOBS): Promise<number> {
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug before settle: logged ${JSON.stringify(this.#store.docs("chunkRows").map((row) => [row.rowId, row.seed, row.hosted ?? null]))}; ids ${JSON.stringify([...this.#ids])}; ${["chunkRows", "chunkHeads", "chunkBodies", "_scheduled_functions"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; rows ${JSON.stringify(this.#store.docs(App.TABLE).map((doc) => [doc.key, doc.body]))}; jobs ${JSON.stringify([...this.#store.docs("_scheduled_functions")].filter((job) => Reflect.get(Object(job.state), "kind") === "pending").map((job) => job.name))}`,
      );
    const { runs, failed } = await this.#registry.drain(most);
    this.#cost();
    if (runs > 0) this.#say(`settled in ${runs} job(s)`);
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug after settle: markers ${JSON.stringify(this.#store.docs("chunkMarkers").map((marker) => marker.flipped))}; ${["chunkRows", "chunkHeads", "chunkBodies", "chunkMarkers"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; ran ${JSON.stringify([...this.#registry.ran])}; rows ${JSON.stringify(this.#store.docs(App.TABLE).map((doc) => [doc.key, doc.items, doc.nodes, doc.embedded]))}`,
      );
    if (failed.length > 0) this.#fail("threw", `a scheduled job failed: ${failed.join("; ")}`);
    this.#settled = true;
    this.#unfolded.clear();
    this.#flips();
    this.#hold();
    return runs;
  }

  /** docs/spec/fields/log.yaml, Flipped: a record a fold flipped after its answer said applied
   * fails where plain Convex's run applied it, as every record not drawn to throw it does, for one
   * writer's records over its own views meet no conflict and a row's delete after them takes
   * their writes as Convex's does (docs/spec/fields/log.yaml, Collected). */
  #flips(): void {
    for (const marker of this.#store.docs("chunkMarkers")) {
      if (marker.writer !== WRITER) continue;
      for (const each of Values.items(Registry.value(marker.flipped))) {
        const counter = Number(Values.get(each, "counter"));
        if (this.#flipped.has(counter)) continue;
        this.#flipped.add(counter);
        const said = `#${counter} (${this.#origins.get(counter) ?? "?"}): ${Values.text(Values.get(each, "code"))}`;
        this.#say(`fold flipped ${said}`);
        if (this.#applied.has(counter))
          this.#fail("refused", `the fold flipped ${said}, which plain Convex's run applies`);
      }
    }
  }

  /** {@link principles.NoLoss}: every row as plain Convex's run of the applied records leaves it. */
  #hold(): void {
    const stored = new Map<string, Record<string, unknown>>();
    for (const doc of this.#store.docs(App.TABLE)) stored.set(String(doc.key), doc);
    for (const key of new Set([...stored.keys(), ...this.#model.keys()])) {
      const row = stored.get(key);
      const model = this.#model.get(key);
      if (row === undefined || model === undefined) {
        this.#fail(
          "lost",
          row === undefined
            ? `row ${key} plain Convex holds is gone`
            : `row ${key} plain Convex does not hold stands`,
        );
      }
      for (const name of Object.keys(EMPTY)) {
        const named = column(name);
        const kind = named === "n" ? "n" : HELD[named];
        const [at, want] = [shown(kind, Registry.value(row[name])), shown(kind, model[name])];
        if (at !== want)
          this.#fail("lost", `row ${key}'s ${name} holds ${at}, plain Convex ${want}`);
      }
    }
  }

  /** One call: its records drawn over the device's views, pushed until every one is answered,
   * each answer judged and the model moved by each applied record. */
  async #call(): Promise<void> {
    const count = 1 + this.#random.below(4);
    const sent: Sent[] = [];
    /** Each row a record of this call inserted, by key: its local id, and whether it throws. */
    const born = new Map<string, Born>();
    const removed = new Set<string>();
    /** The fields a record of the call wrote more than asked: none later edits them. */
    const replaced = new Set<string>();
    const views = new Map<string, Viewed>();
    /** What the call's records wrote of each field the device holds no chunk of, by row and field. */
    const written = new Map<string, Value>();
    this.#follow = undefined;
    for (let at = 0; at < count; at += 1) {
      const record = await this.#draw(born, removed, replaced, views, written);
      if (record !== undefined) sent.push(record);
    }
    if (sent.length === 0) return;
    const whole = new Set(
      sent.flatMap((record) =>
        record.name !== "type" && record.args.field === "body" ? [record.key] : [],
      ),
    );
    const typing = [
      ...new Set(
        sent.flatMap((record) =>
          record.name === "type" && !born.has(record.key) && !whole.has(record.key)
            ? [record.key]
            : [],
        ),
      ),
    ];
    if (typing.length > 0 && this.#random.next() < 0.5)
      await this.#outside(this.#random.of(typing));
    // docs/spec/fields/log.yaml, Root, Spelled: a push meets no fold and no other writer's push. Each
    // call's first push is interleaved by its index alone, so the seed's draws stay as they were:
    // beside a settle that began after it, beside a settle job that began before it, or beside
    // another writer's push of a row the call does not name.
    const beside = (this.seed + this.#calls) % 4;
    const other =
      beside === 3 ? await this.#member(new Set(sent.map(({ key }) => key))) : undefined;
    const began = this.#store.now;
    if (beside === 1 && this.#registry.pending) {
      this.#say("a settle commits beside the call's first push");
      await this.#settle();
    }
    this.#calls += 1;
    this.#records += sent.length;
    this.#settled = false;
    let left = sent;
    for (let pushes = 0; left.length > 0; pushes += 1) {
      if (pushes >= 8) this.#fail("threw", `a call's ${left.length} records never answered`);
      const { answered, unstarted } = await this.#push(
        left,
        REPLICA,
        pushes === 0 && beside === 1 ? began : undefined,
      );
      left = await this.#rekey(left.slice(answered), unstarted);
      if (pushes > 0) continue;
      if (beside === 2 && this.#registry.pending) {
        this.#say("a settle job that began before the call's first push commits after it");
        const failed = await this.#registry.step(began);
        if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
        this.#cost();
      }
      if (other !== undefined) {
        this.#say(
          `${other.key}: another writer's push that began before the call's commits after it`,
        );
        await this.#push([other], OTHER, began);
      }
    }
  }

  /** Another writer's append to the list of a settled row `names` does not hold, over its own
   * view, or none where no such row stands. */
  async #member(names: ReadonlySet<string>): Promise<Sent | undefined> {
    const key = [...this.#ids.keys()].find((each) => !names.has(each) && this.#model.has(each));
    if (key === undefined) return undefined;
    const viewed = await this.#view(key, "items", new Map(), new Map(), OTHER);
    const k = `m${this.#calls}`;
    const items = [...Values.items(await viewed.field.render()), { k }];
    this.#others += 1;
    const held = [await this.#held(viewed, "items", items, this.#others)];
    return this.#sent(
      "edit",
      { key, field: "items", value: items },
      this.#others,
      key,
      false,
      held,
      undefined,
      (model) => {
        const row = model.get(key);
        if (row !== undefined) model.set(key, { ...row, items });
      },
    );
  }

  /** docs/spec/fields/log.yaml, Hosted: another client types into the text of `key` the call's
   * records type into, after the device built them over its views and before their push holds
   * them, as plain Convex runs its write before theirs; settled first, so it reads the row as
   * plain Convex holds it. */
  async #outside(key: string): Promise<void> {
    if (!this.#settled) await this.#settle();
    const row = this.#model.get(key);
    if (row === undefined) return;
    const body = Values.text(row.body);
    const pos = this.#random.below(body.length + 1);
    const text = String.fromCharCode(0x41 + this.#random.below(26));
    await this.#registry.mutation("notes:type", { key, pos, text });
    this.#say(`outside type ${key} at ${pos}: ${text}`);
    this.#model.set(key, { ...row, body: typed(body, pos, text) });
    this.#settled = false;
  }

  /** docs/spec/fields/log.yaml, Unlanded: a push answering a field unstarted with the digest of
   * what its row holds makes that value's seed the field's head, and the device keys each record
   * it wrote since again onto it, so the records the push left go keyed on the row's value, under
   * the row's hosted id, never on the seed of the value an insert stored. */
  async #rekey(records: readonly Sent[], unstarted: ReadonlyMap<string, string>): Promise<Sent[]> {
    if (unstarted.size === 0) return [...records];
    const views = new Map<string, Viewed>();
    const out: Sent[] = [];
    for (const record of records) {
      const held: HeldSent[] = [];
      for (const each of record.held) {
        const field = HELDS.find((name) => name === each.name);
        const value = record.args.value;
        if (
          !unstarted.has(each.field) ||
          field === undefined ||
          (value === undefined && record.name !== "type" && record.name !== "mirror")
        ) {
          held.push(each);
          continue;
        }
        const first = !views.has(`${record.key}\u0000${field}`);
        const viewed = await this.#view(record.key, field, new Map(), views);
        if (first && digest(viewed.seed) !== unstarted.get(each.field))
          this.#fail(
            "threw",
            `record #${record.counter}'s ${field} answered unstarted on a value its row does not hold`,
          );
        const retyped =
          value ??
          typed(
            Values.text(await viewed.field.render()),
            Number(record.args.pos),
            Values.text(record.args.text ?? ""),
          );
        held.push(await this.#held(viewed, field, retyped, record.counter, value === undefined));
      }
      out.push({ ...record, held });
    }
    return out;
  }

  /** One push of `records`: how many its answer covers, and each field it answered unstarted, with
   * the digest of what its row holds. */
  async #push(
    records: readonly Sent[],
    replica = REPLICA,
    at?: number,
  ): Promise<{ answered: number; unstarted: Map<string, string> }> {
    const held = records.some(
      (record) => record.held.length > 0 || this.#read(record).b !== undefined,
    );
    const writer = Hex.encode(Writer.replica(replica).bytes);
    const front = records[0];
    const waited =
      front === undefined ? undefined : this.#waited.get(`${replica}:${front.counter}`);
    const request = {
      kind: "batch",
      ...(front === undefined || waited === undefined
        ? {}
        : { waited: { counter: front.counter, rows: waited } }),
      contract: CURRENT_WIRE_CONTRACT_ID,
      replicaId: replica,
      partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      ...(this.#acked >= 0 && replica === REPLICA ? { acked: this.#acked } : {}),
      ...(this.#epoch === undefined ? {} : { epoch: this.#epoch }),
      ...(held ? { held: { writer, forget: [], members: [], whole: false } } : {}),
      records: records.map((record) => {
        const inserts = record.local === undefined ? [] : [record.local];
        return {
          n: `notes:${record.name}`,
          a: record.args,
          c: record.counter,
          k: record.clock ?? record.counter,
          s: "0".repeat(32),
          t: EPOCH + record.counter,
          p: new ArrayBuffer(8),
          ...(inserts.length > 0
            ? { i: inserts.join(","), m: record.minted ?? inserts.length }
            : record.minted === undefined
              ? {}
              : { m: record.minted }),
          ...(record.held.length > 0
            ? {
                h: Paged.encode(
                  record.held.map((each) => ({ ...each, rows: Paged.encode(each.rows) })),
                ),
              }
            : {}),
          ...(record.logged === undefined ? {} : { w: Paged.encode([...record.logged]) }),
          ...this.#read(record),
        };
      }),
    };
    const answer = await this.#registry.mutation(App.PUSH, { request }, at);
    this.#cost(records);
    const answers = Values.items(Values.get(Registry.value(answer), "answers"));
    if (answers.length === 0) this.#fail("threw", "a push answered no record");
    for (const [at, each] of answers.entries()) {
      const record = records[at];
      if (record === undefined) this.#fail("threw", "a push answered more records than it sent");
      if (Values.text(Values.get(each, "outcome")) === "held") {
        if (at !== answers.length - 1)
          this.#fail("threw", `held record #${record.counter} is not its call's last answer`);
        await this.#wait(record, each, replica);
        const again = await this.#push(records.slice(at), replica);
        return { answered: at + again.answered, unstarted: again.unstarted };
      }
      this.#judge(record, each, replica);
    }
    const unstarted = new Map<string, string>();
    for (const landed of Paged.decode(
      Values.items(Values.get(Registry.value(answer), "chunks") ?? []).map((page) =>
        Values.items(page),
      ),
    )) {
      const chunks = Values.get(landed, "chunks");
      if (Values.get(chunks, "kind") === "unstarted")
        unstarted.set(
          Values.text(Values.get(landed, "field")),
          Values.text(Values.get(Values.get(chunks, "row") ?? null, "digest")),
        );
    }
    return { answered: answers.length, unstarted };
  }

  /** docs/spec/fields/log.yaml, Reads: the rows of `notes` its device's run read, past the row it
   * inserts, by hosted id, as `crates/remote` sends them (`q`): its own row, and every row a `count`
   * query before or after its write reads. A row a record of the call inserted, which no answer
   * named yet, goes unsent, a superset elsewhere: a row sent it did not read is handed unread.
   * With them each held field of those rows it holds a record of that no fold folded (`b`). */
  #read(record: Sent): {
    q?: string;
    b?: { table: string; rowId: string; name: string; field: string }[][];
  } {
    if (
      record.name === "insert" ||
      record.name === "born" ||
      record.name === "put" ||
      record.name === "twin" ||
      record.name === "jot" ||
      record.name === "span" ||
      record.name === "tag" ||
      record.name === "label" ||
      record.name === "relabel" ||
      record.name === "parent" ||
      record.name === "pin" ||
      record.name === "lay"
    )
      return {};
    const split =
      record.name === "split" ||
      record.name === "join" ||
      record.name === "link" ||
      record.name === "relink";
    const table = split ? App.BLOCKS : App.TABLE;
    const keys = split
      ? [record.args.into, record.args.after].flatMap((each) =>
          typeof each === "string" ? [each] : [],
        )
      : record.args.query === undefined
        ? [record.key]
        : [...this.#model.keys()];
    const rows = keys.flatMap((key) => {
      const rowId = this.#ids.get(key);
      return rowId === undefined ? [] : [{ key, table, rowId }];
    });
    const unfolded = rows.flatMap(({ key, rowId }) =>
      [...(this.#unfolded.get(key) ?? [])].flatMap((name) =>
        record.held.some((each) => each.rowId === rowId && each.name === name)
          ? []
          : [
              {
                table,
                rowId,
                name,
                field: Lineage.ref(table, rowId, name),
              },
            ],
      ),
    );
    return {
      ...(rows.length === 0 ? {} : { q: Packed.encode(rows) }),
      ...(unfolded.length === 0 ? {} : { b: Paged.encode(unfolded) }),
    };
  }

  /** docs/spec/fields/log.yaml, Hold, Owed: a record answered `held` waits, as its device does,
   * until `embedded:pull` `owed` answers its row's key, the settle's jobs running one at a time
   * meanwhile; its resend, and every record after it, states the backlog it was held at. */
  async #wait(record: Sent, answer: Value, replica: string): Promise<void> {
    const wait = Values.get(answer, "wait");
    const backlog = Values.get(wait, "backlog");
    if (wait === undefined || typeof backlog !== "number")
      this.#fail("threw", `held record #${record.counter} answered no row to wait on`);
    const row = {
      table: Values.text(Values.get(wait, "table")),
      rowId: Values.text(Values.get(wait, "rowId")),
      ts: Values.get(wait, "ts"),
      seq: Values.get(wait, "seq"),
    };
    this.#outcomes.held = (this.#outcomes.held ?? 0) + 1;
    this.#waited.set(`${replica}:${record.counter}`, backlog);
    this.#say(
      `#${record.counter} ${record.name} ${record.key}: held at ${row.table} ${row.rowId}, a backlog of ${backlog} row(s)`,
    );
    const held = this.#onHeld;
    this.#onHeld = undefined;
    await held?.();
    for (let jobs = 0; ; jobs += 1) {
      const owed = Registry.value(
        await this.#registry.query("embedded:pull", {
          request: { kind: "owed", rows: [], row },
        }),
      );
      const passed = Values.text(Values.get(owed, "row"));
      if (passed !== "") {
        this.#passes.push(passed);
        this.#say(`#${record.counter}'s row answered ${passed} after ${jobs} job(s)`);
        const after = this.#onPassed;
        this.#onPassed = undefined;
        await after?.();
        return;
      }
      if (jobs >= JOBS)
        this.#fail("threw", `held record #${record.counter}'s row passed no bound in ${JOBS} jobs`);
      const before = this.#registry.job;
      const failed = await this.#registry.step();
      this.#cost();
      if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
      if (this.#registry.job === before)
        this.#fail("threw", `held record #${record.counter}'s row waits on no job`);
    }
  }

  /** A record's answer: the outcome its draw expects, the model moved where it applied. */
  #judge(record: Sent, answer: Value, replica = REPLICA): void {
    const outcome = Values.text(Values.get(answer, "outcome"));
    const code = Values.text(Values.get(Values.get(answer, "error") ?? null, "code"));
    this.#outcomes[outcome] = (this.#outcomes[outcome] ?? 0) + 1;
    const refusal = Values.text(Values.get(Values.get(answer, "error") ?? null, "refusal"));
    this.#answers.set(
      record.counter,
      [outcome, code, refusal].filter((each) => each !== "").join(" "),
    );
    this.#acked = Math.max(this.#acked, record.counter);
    this.#say(
      `#${record.counter} ${record.name} ${record.key} ${JSON.stringify(record.args, int64s).slice(0, 80)}: ${outcome}${code === "" ? "" : ` ${code}`}`,
    );
    if (code.includes("INVARIANT"))
      this.#fail("invariant", `record #${record.counter} answered ${code}`);
    if (record.asked === true) return;
    this.#verdicts.set(
      record.counter,
      Paged.decode(
        Values.items(Values.get(answer, "held") ?? []).map((page) => Values.items(page)),
      ).map((held) => Values.text(Values.get(held, "verdict"))),
    );
    if (record.fails) {
      if (outcome !== "rejected" || !code.startsWith("EMBEDDED_"))
        this.#fail(
          "refused",
          `record #${record.counter} (${record.name}) throws, answered ${outcome} ${code}`,
        );
      return;
    }
    if (outcome !== "merge" && outcome !== "head" && outcome !== "none")
      this.#fail(
        "refused",
        `record #${record.counter} (${record.name} ${record.key}) answered ${outcome} ${code}: ${JSON.stringify(Values.get(answer, "error") ?? null).slice(0, 300)}`,
      );
    record.apply(this.#model);
    this.#applied.add(record.counter);
    for (const each of replica === REPLICA ? record.held : []) {
      const fields = this.#unfolded.get(record.key) ?? new Set<string>();
      fields.add(each.name);
      this.#unfolded.set(record.key, fields);
    }
    if (record.local !== undefined) {
      const inserts = Values.get(Values.get(answer, "effects") ?? null, "inserts");
      const id = Paged.decode(Values.items(inserts).map((page) => Values.items(page)))[0];
      if (typeof id !== "string")
        this.#fail("threw", `record #${record.counter}'s insert answered no hosted id`);
      this.#ids.set(record.key, id);
    }
  }

  #key(): string {
    this.#keys += 1;
    return `k${this.#keys}`;
  }

  #local(table = App.TABLE): string {
    const bits = new Uint8Array(16);
    new DataView(bits.buffer).setUint32(0, 0xd1d1d1d1);
    new DataView(bits.buffer).setUint32(12, this.#counter + 1);
    return Minted.text(table, bits);
  }

  /** One record drawn over the device's views, or none where its draw has nothing to stand on. */
  async #draw(
    born: Map<string, Born>,
    removed: Set<string>,
    replaced: Set<string>,
    views: Map<string, Viewed>,
    written: Map<string, Value>,
  ): Promise<Sent | undefined> {
    const random = this.#random;
    const roll = random.next();
    const counter = this.#counter + 1;
    const standing = [
      ...[...this.#model.keys()].filter((key) => !removed.has(key)),
      ...[...born].flatMap(([key, { fails }]) => (fails || removed.has(key) ? [] : [key])),
    ];
    if (roll < 0.2 || standing.length === 0) {
      const key = this.#key();
      const local = this.#local();
      const fails = random.next() < 0.15;
      if (roll < 0.1 && !fails) {
        const field = random.of(HELDS);
        const value = this.#drawn(field, EMPTY[field]);
        born.set(key, { local, fails, values: { [field]: value } });
        this.#counter = counter;
        return this.#sent("born", { key, field, value }, counter, key, false, [], local, (rows) => {
          rows.set(key, { ...EMPTY, key, [field]: value });
        });
      }
      born.set(key, { local, fails, values: {} });
      this.#counter = counter;
      return this.#sent(
        "insert",
        { key, ...(fails ? { fail: true } : {}) },
        counter,
        key,
        fails,
        [],
        local,
        (rows) => {
          rows.set(key, { ...EMPTY, key });
        },
      );
    }
    const inCall = standing.filter((key) => born.has(key));
    const follow = this.#follow;
    this.#follow = undefined;
    const key =
      follow !== undefined && standing.includes(follow) && random.next() < 0.5
        ? follow
        : inCall.length > 0 && random.next() < 0.5
          ? random.of(inCall)
          : random.of(standing);
    if (roll < 0.3) {
      removed.add(key);
      this.#counter = counter;
      return this.#sent("remove", { key }, counter, key, false, [], undefined, (rows) => {
        rows.delete(key);
      });
    }
    if (roll >= 0.96) {
      this.#follow = key;
      this.#counter = counter;
      return this.#sent("glance", { key }, counter, key, false, [], undefined, (rows) => {
        const row = rows.get(key);
        if (row !== undefined) rows.set(key, { ...row, n: Number(row.n) + 7 });
      });
    }
    const unfolded = standing.find((each) => this.#unfolded.get(each)?.has("body") === true);
    const first = born.size === 0 && removed.size === 0 && views.size === 0 && written.size === 0;
    if (roll >= 0.92 || (roll >= 0.88 && first && unfolded !== undefined)) {
      const edited = standing.filter((each) => written.has(`${each}\u0000body`));
      const peeked = edited.length > 0 ? random.of(edited) : (unfolded ?? key);
      this.#follow = peeked;
      this.#counter = counter;
      return this.#sent("peek", { key: peeked }, counter, peeked, false, [], undefined, (rows) => {
        const row = rows.get(peeked);
        if (row !== undefined) rows.set(peeked, { ...row, n: stamped(Values.text(row.body)) + 1 });
      });
    }
    const nested = roll >= 0.75;
    const field = nested || random.next() < 0.8 ? random.of(HELDS) : "n";
    if (replaced.has(`${key}\u0000${field}`)) return undefined;
    if (field === "n") {
      const value = random.below(1000);
      const wants = random.next() < 0.2;
      if (wants) replaced.add(`${key}\u0000${field}`);
      this.#counter = counter;
      return this.#sent(
        "edit",
        { key, field, value, ...(wants ? { more: true } : {}) },
        counter,
        key,
        false,
        [],
        undefined,
        (rows) => {
          const row = rows.get(key);
          if (row !== undefined) rows.set(key, { ...row, n: wants ? more("n", value) : value });
        },
      );
    }
    const holds = HeldKind.decode(this.#kind(field)) !== undefined;
    const viewed = holds ? await this.#view(key, field, born, views) : undefined;
    const before =
      viewed === undefined
        ? await this.#unheld(key, field, born, written)
        : await viewed.field.render();
    if (!nested && field === "body" && viewed !== undefined && random.next() < 0.3) {
      const read = Values.text(before);
      const pos = random.below(read.length + 1);
      const text = String.fromCharCode(0x61 + random.below(26));
      this.#counter = counter;
      const value = typed(read, pos, text);
      const held = [await this.#held(viewed, field, value, counter, true)];
      written.set(`${key}\u0000${field}`, value);
      return this.#sent(
        "type",
        { key, pos, text },
        counter,
        key,
        false,
        held,
        undefined,
        (rows) => {
          const row = rows.get(key);
          if (row !== undefined)
            rows.set(key, { ...row, body: typed(Values.text(row.body), pos, text) });
        },
      );
    }
    const value = this.#drawn(field, before);
    this.#counter = counter;
    const held = viewed === undefined ? [] : [await this.#held(viewed, field, value, counter)];
    written.set(`${key}\u0000${field}`, value);
    if (nested)
      return this.#sent(
        "nested",
        { key, field, value },
        counter,
        key,
        false,
        held,
        undefined,
        (rows) => {
          const row = rows.get(key);
          if (row !== undefined) rows.set(key, { ...row, [field]: value, n: Number(row.n) + 111 });
        },
      );
    const query = random.next();
    const wants = random.next() < 0.15;
    if (wants) replaced.add(`${key}\u0000${field}`);
    return this.#sent(
      "edit",
      {
        key,
        field,
        value,
        ...(query < 0.2 ? { query: "before" } : query < 0.4 ? { query: "after" } : {}),
        ...(wants ? { more: true } : {}),
      },
      counter,
      key,
      false,
      held,
      undefined,
      (rows) => {
        const row = rows.get(key);
        if (row !== undefined)
          rows.set(key, { ...row, [field]: wants ? more(field, value) : value });
      },
    );
  }

  #sent(
    name: Sent["name"],
    args: Record<string, Value>,
    counter: number,
    key: string,
    fails: boolean,
    held: HeldSent[],
    local: string | undefined,
    apply: Sent["apply"],
  ): Sent {
    return {
      name,
      args,
      counter,
      key,
      fails,
      held,
      ...(local === undefined ? {} : { local }),
      apply,
    };
  }

  /** The device's view of `key`'s `field`: the one its call's earlier records left, else the
   * field as the deployment holds it, settled first where a chunk holds it, else seeded from its
   * row (a row a record of this call inserted, from the value that record wrote). */
  async #view(
    key: string,
    field: Viewable,
    born: Map<string, Born>,
    views: Map<string, Viewed>,
    replica = REPLICA,
  ): Promise<Viewed> {
    const writer = Hex.encode(Writer.replica(replica).bytes);
    const at = `${key}\u0000${field}`;
    const held = views.get(at);
    if (held !== undefined) return held;
    const kind = this.#kind(field);
    const local = born.get(key)?.local;
    const rowId = local ?? this.#ids.get(key);
    if (rowId === undefined) this.#fail("threw", `the device holds no id for ${key}`);
    const ref = Lineage.ref(App.TABLE, rowId, field);
    // A field holding a document (a head, or a logged row no fold took yet) is the deployment's
    // only once settled; one holding none is its row (docs/spec/fields/log.yaml, Born).
    const documented = async (): Promise<boolean> =>
      local === undefined &&
      ((await this.#store.read(
        this.#store.now,
        async (ctx) => await Field.open(queried(ctx), ref, kind),
      )) !== undefined ||
        this.#store.docs("chunkRows").some((row) => row.field === ref));
    if (!this.#settled && (await documented())) await this.#settle();
    // A row the device inserted holds the items its insert's commit named (docs/spec/fields/
    // merge.yaml, Assigned), which its records key on.
    const seed: Value =
      local !== undefined
        ? await Field.named(kind, born.get(key)?.values[field] ?? blank(field))
        : this.#rowValue(key, field);
    const viewed = await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored = local === undefined ? await Field.open(reads, ref, kind) : undefined;
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.TABLE, rowId, name: field }, kind, seed),
          kind,
          seed,
        );
      if (stored === undefined && (await opened.adopted(seed)).length > 0)
        await opened.finish(opened.control.version.counter + 1);
      await opened.all();
      const own = (await reads.name(ref, writer))?.index ?? PENDING;
      return {
        table: App.TABLE,
        field: opened,
        own,
        stored: stored !== undefined,
        seed,
        ref,
        rowId,
        writer,
      };
    });
    views.set(at, viewed);
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug view ${key}.${field} (${ref.slice(-12)}; rows ${JSON.stringify(this.#store.docs("chunkRows").map((row) => [String(row.field).slice(-12), row.rowId]))}): ${viewed.stored ? `stored at ${JSON.stringify(viewed.field.control.version)}` : `seeded ${JSON.stringify(seed, int64s)}`}, renders ${JSON.stringify(await viewed.field.render(), int64s)}`,
      );
    return viewed;
  }

  /** The device's view of a field of a kind it holds no chunk of: what its call's records wrote
   * of it, else what the record of the call that inserted its row wrote, else its row settled. */
  async #unheld(
    key: string,
    field: Held,
    born: Map<string, Born>,
    written: Map<string, Value>,
  ): Promise<Value> {
    const held = written.get(`${key}\u0000${field}`);
    if (held !== undefined) return held;
    const inserted = born.get(key);
    if (inserted !== undefined) return inserted.values[field] ?? EMPTY[field];
    if (!this.#settled) await this.#settle();
    return this.#rowValue(key, field);
  }

  #rowValue(key: string, field: Viewable): Value {
    const doc = this.#store.docs(App.TABLE).find((each) => each.key === key);
    if (doc === undefined) this.#fail("threw", `the deployment holds no row ${key}`);
    return Registry.value(doc[field] ?? blank(field));
  }

  #kind(field: Viewable): Kind {
    const kind = this.#app.kinds.get(field);
    if (kind === undefined) throw new EmbeddedInvariantError(`oracle replay: no kind ${field}`);
    return kind;
  }

  /**
   * A rich text is held by the sequenced log (fieldLog), apart from the text's chunks: the
   * device's patch of `key`'s by id, unread, deletes the first character of the first insert its
   * log holds, a row minting no id over the log's whole frontier, so its fold is deferred to the
   * settle the push scheduled (docs/spec/fields/log.yaml, Deferred). The text it leaves.
   */
  async #put(key: string, counter: number): Promise<string> {
    const rowId = this.#ids.get(key) ?? "";
    const field = Lineage.ref(App.TABLE, rowId, "rich");
    const rows = this.#store.docs("fieldLog").flatMap((each) => {
      const bytes = Registry.value(each.row);
      return each.field === field && bytes instanceof ArrayBuffer
        ? [LogRow.decode(new Uint8Array(bytes))]
        : [];
    });
    const inserted = rows.flatMap((each) => each.ops).find((op) => op.form.kind === "insert");
    if (inserted?.form.kind !== "insert")
      this.#fail("threw", `${key}'s rich text logged no insert`);
    const { first, text } = inserted.form;
    const value = { marks: [], text: text.slice(1) };
    const row = new LogRow(
      Writer.replica(REPLICA),
      counter + 1,
      0,
      new Frontier(rows.map((each) => [each.writer, each.counter] as const)),
      [{ path: inserted.path, form: { kind: "delete", first, last: first } }],
    );
    let sent: Sent[] = [
      {
        ...this.#sent(
          "put",
          { id: rowId, field: "rich", value },
          counter,
          key,
          false,
          [],
          undefined,
          () => undefined,
        ),
        logged: [
          {
            table: App.TABLE,
            rowId,
            field: "rich",
            row: buffer(row.encode()),
            argument: "value",
          },
        ],
      },
    ];
    for (let pushes = 0; sent.length > 0; pushes += 1) {
      if (pushes >= 8) this.#fail("threw", "the device's write never answered");
      const { answered, unstarted } = await this.#push(sent, REPLICA);
      sent = await this.#rekey(sent.slice(answered), unstarted);
    }
    if (
      !this.#store
        .docs("fieldLog")
        .some((each) => each.writer === WRITER && each.counter === counter + 1)
    )
      this.#fail("threw", `the device's write of ${key}'s rich text logged no row`);
    this.#say(`device put ${key}'s rich text: ${JSON.stringify(value.text)}, its fold deferred`);
    return value.text;
  }

  /** The held field a record writing `value` over `viewed` sends, its ops then applied to the view
   * as the device applies its own pending records. */
  async #held(
    viewed: Viewed,
    field: string,
    value: Value,
    counter: number,
    bare = false,
  ): Promise<HeldSent> {
    this.#origins.set(
      counter,
      `${field} ${viewed.stored ? "stored" : `seeded ${JSON.stringify(viewed.seed, int64s)}`}`,
    );
    const tie = writerTie(viewed.writer);
    const { field: opened, own } = viewed;
    const pair = viewed.stored
      ? { control: opened.control.version }
      : { seed: digest(viewed.seed) };
    const minted = Field.spell(opened.diff(value, Author.device(own), tie, this.#offs), own);
    const ops: Edited[] = Addressed.decode(Addressed.encode(minted, tie), tie);
    await this.#store.read(this.#store.now, async () => {
      await opened.apply(ops, own, await opened.judge(ops, own));
    });
    return {
      table: viewed.table,
      rowId: viewed.rowId,
      name: field,
      field: viewed.ref,
      counter,
      rows: ops.map((edited) => ({
        address: [...edited.address],
        row: buffer(new Chunk(edited.ops).encode(Chunk.OWN, tie)),
      })),
      ...(bare ? {} : { argument: "value" }),
      pair,
    };
  }

  /** A write of `field` drawn over `view`: one token inserted or one dropped, as an application
   * edits its value and writes it whole. */
  #drawn(field: Held, view: Value): Value {
    const random = this.#random;
    const token = `t${this.#counter + 1}`;
    const text = (held: string): string => {
      const chars = held.split("");
      if (chars.length > 0 && random.next() < 0.3) chars.splice(random.below(chars.length), 1);
      else
        chars.splice(
          random.below(chars.length + 1),
          0,
          String.fromCharCode(0x61 + random.below(26)),
        );
      return chars.join("");
    };
    switch (field) {
      case "body":
        return text(Values.text(view));
      case "rich": {
        const written = text(Values.text(Values.get(view, "text")));
        const chars = written.length;
        const marks = Values.items(Values.get(view, "marks")).filter(
          (mark) => Number(Values.get(mark, "to")) <= chars,
        );
        if (chars > 0 && random.next() < 0.4) {
          const from = random.below(chars);
          marks.push({
            from,
            key: random.next() < 0.5 ? "b" : "i",
            to: from + 1 + random.below(chars - from),
            value: random.below(3),
          });
        }
        return { marks, text: written };
      }
      case "items": {
        const items = [...Values.items(view)];
        if (items.length > 0 && random.next() < 0.3) items.splice(random.below(items.length), 1);
        else items.splice(random.below(items.length + 1), 0, { k: token });
        return items;
      }
      case "nodes": {
        const nodes = [...Values.items(view)];
        const ids = nodes.flatMap((node) => {
          const id = Values.get(node, "_id");
          return typeof id === "string" ? [id] : [];
        });
        const parents = new Set(nodes.map((node) => Values.get(node, "parent")));
        const leaves = ids.filter((id) => !parents.has(id));
        if (leaves.length > 0 && random.next() < 0.3) {
          const gone = random.of(leaves);
          return nodes.filter((node) => Values.get(node, "_id") !== gone);
        }
        const parent = ids.length > 0 && random.next() < 0.5 ? random.of(ids) : undefined;
        return [...nodes, { k: token, ...(parent === undefined ? {} : { parent }) }];
      }
      case "props": {
        const props: Record<string, Value | undefined> = { ...Values.object(view) };
        const key = random.next() < 0.5 ? "a" : "b";
        if (props[key] !== undefined && random.next() < 0.3) delete props[key];
        else props[key] = token;
        return props;
      }
      case "meta": {
        const meta: Record<string, Value | undefined> = { ...Values.object(view) };
        if (random.next() < 0.5) meta.m = token;
        else meta.title = text(Values.text(meta.title));
        return meta;
      }
    }
  }
}
