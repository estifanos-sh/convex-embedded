/**
 * The growth sweep's calls of the application's whole push path: each call is the application's
 * `embedded:push` (`server/push.ts`), whose `Call` prepares its records, runs them through the
 * module's real run (`Runs`, `Replays`, `Capture`, `Ledger`) over the {@link App}'s handlers and
 * logs, holds and answers them through the component's own functions, every one run by its
 * registered handler over a {@link Versions} store by the {@link Registry}; a settle is every job
 * the calls scheduled run until none is left. The device is the engine's TypeScript port
 * authoring each held write over its view of the field as the deployment holds it once settled.
 * {@link Replay.split} sends a call of records each inserting a block and placing it in a held
 * order, {@link Replay.labels} a `jot` then plain `label`s of its row, each counted by the
 * transport functions they cross (`Registry.crossings`) and held to plain Convex's rows.
 */
import { ConvexError, type Value } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field, PENDING, type Row as Opened } from "../../src/component/chunked/field";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Amends } from "../../src/component/sequenced/amends";
import { Admissions } from "../../src/component/sequenced/admissions";
import { Capabilities } from "../../src/component/sequenced/capabilities";
import { Secret } from "../../src/component/sequenced/secret";
import type { Frame } from "../../src/component/viewed";
import { writerTie } from "../../src/component/chunked/records";
import { digest } from "../../src/component/chunked/version";
import { Meter } from "../../src/component/meter";
import { Lineage } from "../../src/component/sequenced/lineage";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { Value as Values } from "../../src/client/value";
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { LIMITS } from "../../src/lib/limits";
import { Minted } from "../../src/lib/minted";
import { record } from "../../src/lib/record";
import { DocumentSize } from "../../src/lib/size";
import { Writer } from "../../src/sequence/writer";
import { Writer as Bytes } from "../../src/lib/writer";
import { Author } from "../../src/sequence/chunk/author";
import type { Edited } from "../../src/sequence/chunk/fold";
import { Row as Chunk } from "../../src/sequence/chunk/op";
import { emptyValue, type Kind } from "../../src/sequence/schema";
import {
  compareStrings,
  equalValues,
  valueField,
  valueItems,
  valueObject,
  valueText,
} from "../../src/sequence/values";
import { Push } from "../../src/component/chunked/push";
import { Packed } from "../../src/server/packed";
import { Installation } from "../../src/server/installation";
import { ValueHasher } from "../../src/lib/hash";
import { EMBEDDED, Embedded } from "../../src/schema/embedded";
import { Pairs } from "../../src/schema/pairs";
import { Paged } from "../../src/server/paged";
import { Transport } from "../../src/server/transport";
import { Nested } from "../walker/nested";
import {
  App,
  EMPTY,
  OUTLINE,
  REFS,
  HELD,
  HELDS,
  type Viewable,
  mirrored,
  GLOSSES,
  column,
  typed,
  TASKS,
  NOTE,
  TEXTS,
} from "./app";
import { Validator } from "./validator";
import type { RoomClaim } from "../../src/component/room";
import { Registry } from "./registry";
import type { Applies } from "./applies";
import { type Ctx, type Doc, Versions } from "./store";
import { Costs } from "./costs";
import type { Failure } from "./system";

const EPOCH = 1_700_000_000_000;
const REPLICA = "d1".repeat(16);

/** An item of what a value must leave: its text, the held item whose `_id` it keeps or none, and
 * the place in `gives` of the node it stands under. */
type Given = readonly [text: string, kept?: number | undefined, under?: number | undefined];
/** {@link LEFT}'s value no `_id` or parent of which is in doubt, only its order, a row of its own. */
const CHILD_FIRST = "a child written before its parent";
/** {@link Replay.unowned}: a value written over a list or a tree's two items, `a` then `b`, and the
 * items docs/spec/fields/kinds.yaml, Opaque leaves of it, in the order a read gives them. */
const LEFT: readonly {
  readonly name: string;
  readonly field: string;
  readonly value: (held: readonly Value[]) => Value[];
  readonly gives: readonly Given[];
}[] = [REFS, TASKS, OUTLINE].flatMap((field) => {
  const A: Given = ["a", 0];
  const B: Given = ["b", 1];
  const at = (held: readonly Value[], index: number): Value => held[index] ?? null;
  const under = (item: Value, parent: Value) => ({
    ...record(item),
    parent: valueField(parent, "_id") ?? null,
  });
  return [
    {
      name: "an item more",
      field,
      value: (held) => [...held, { t: "c" }],
      gives: [A, B, ["c"]],
    },
    {
      name: "an item copied with its _id",
      field,
      value: (held) => [...held, at(held, 0)],
      gives: [A, B, ["a"]],
    },
    {
      name: "an item copied before its place",
      field,
      value: (held) => [at(held, 1), ...held],
      gives: [B, A, ["b"]],
    },
    {
      name: "an unknown _id",
      field,
      value: (held) => [...held, { _id: "none", t: "c" }],
      gives: [A, B, ["c"]],
    },
    {
      name: "an unknown _id twice",
      field,
      value: (held) => [{ _id: "none", t: "c" }, ...held, { _id: "none", t: "d" }],
      gives: [["c"], A, B, ["d"]],
    },
    ...(field === OUTLINE
      ? [
          {
            name: CHILD_FIRST,
            field,
            value: (held: readonly Value[]) => [under({ t: "c" }, at(held, 0)), ...held],
            gives: [A, ["c", undefined, 0], B] as const,
          },
          {
            name: "a parent naming no node",
            field,
            value: (held: readonly Value[]) => [...held, { t: "c", parent: "none" }],
            gives: [A, B, ["c"]] as const,
          },
          {
            name: "a node its own parent",
            field,
            value: (held: readonly Value[]) => held.map((item) => under(item, item)),
            gives: [A, B] as const,
          },
          {
            name: "two nodes each the other's parent",
            field,
            value: (held: readonly Value[]) =>
              held.map((item, index) => under(item, at(held, 1 - index))),
            gives: [A, ["b", 1, 0]] as const,
          },
          {
            name: "a node under a cycle, written first",
            field,
            value: (held: readonly Value[]) => [
              under({ t: "c" }, at(held, 0)),
              under(at(held, 1), at(held, 0)),
              under(at(held, 0), at(held, 1)),
            ],
            gives: [B, ["a", 0, 0], ["c", undefined, 1]] as const,
          },
          {
            name: "a child of a node copied with its _id",
            field,
            value: (held: readonly Value[]) => [
              ...held,
              at(held, 0),
              under({ t: "c" }, at(held, 0)),
            ],
            gives: [A, ["c", undefined, 0], B, ["a"]] as const,
          },
          {
            name: "a child of a node of an unknown _id",
            field,
            value: (held: readonly Value[]) => [
              ...held,
              { _id: "none", t: "c" },
              { t: "d", parent: "none" },
            ],
            gives: [A, B, ["c"], ["d", undefined, 2]] as const,
          },
        ]
      : []),
  ];
});
const WRITER = Hex.encode(Writer.replica(REPLICA).bytes);
/** The `pair` shape's text once a hosted write grew it, and what the other device's record adds
 * over it: together past a document's 1 MiB, each alone within it. */
const GROWN = 600_000;
const MARGIN = 4096;
/** The most job runs one settle takes before it is no settle. */
const JOBS = 400;
/** {@link Replay.hosted}'s keystrokes. */
const HOSTED = 4;
/** {@link Replay.retired}: a seeded re-key map's bytes, the maps one setup write inserts, the bytes
 * the maps are set to outweigh the field by, the characters each edit appends, the edits it takes
 * before giving up on a map, and the edits after it that drain the maps' excess. */
const MAPPED = 32;
const SEEDED = 5000;
const OVER = 1024;
const APPENDED = 200;
const RETIRED = 200;
const DRAINED = 20;
/** {@link Replay.widened}: the forwarded calls kept, whose values pass what one collection step
 * reads, the characters each answers, and those of every id past the first's one. */
const FORWARDED = 12;
const ANSWERED = 1_000_000;
const NAMED = 300;
/** {@link Replay.crowded}: the pushes that each write every text. */
const CROWDED = 4;
/** {@link Replay.trailing}: the re-key maps kept, more than any push there may retire, and the ids its
 * record mints, past the rows its inserts take. */
const TRAILING = 12;
/** The minted rows a `paired` run names, each a pair its row's patch keeps. */
const PAIRED = 1000;
export type Trailed =
  | "held"
  | "unheld"
  | "beside"
  | "before"
  | "over"
  | "nested"
  | "hosted"
  | "logged"
  | "same"
  | "later"
  | "paired"
  | "kept";
/** What an `over` or `nested` run writes over the short text its record holds. */
const OVERWRITTEN = "seedy";
const TRAILING_ROWS = 32;
/** The inserts of each record {@link Replay.minting} pushes. */
const MINTING = 20;
/** The rows one `fill` call of {@link Replay.absorbed} inserts. */
const ABSORBED = 500;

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
    | "mend"
    | "capped"
    | "strict"
    | "doubled"
    | "barred"
    | "denied"
    | "memoing"
    | "filing"
    | "weighty"
    | "span"
    | "twain"
    | "press"
    | "beside"
    | "trim"
    | "pin"
    | "lay"
    | "block"
    | "tag"
    | "drained"
    | "sessioned"
    | "label"
    | "relabel"
    | "forge"
    | "forgeNested"
    | "opened"
    | "echo"
    | "restore"
    | "keep"
    | "heavy"
    | "fill"
    | "tally"
    | "lodge"
    | "thenned"
    | "told"
    | "retally"
    | "recount"
    | "drew"
    | "drewLate"
    | "staled"
    | "deferring"
    | "strewing"
    | "relayed"
    | "oversending";
  readonly args: Record<string, Value>;
  readonly counter: number;
  readonly key: string;
  /** Drawn to throw: answered `rejected`. */
  readonly fails: boolean;
  readonly local?: string;
  readonly held: HeldSent[];
  /** Its writes of fields the sequenced log holds (`w`, fields/log.yaml, Faithful). */
  readonly logged?: readonly LoggedSent[];
  /** The ids it mints past its inserts' (`m`): a written text's characters. */
  readonly minted?: number;
  /** Its clock (`k`) where it is not its counter: past every id its device minted before. */
  readonly clock?: number;
  /** What plain Convex's run of it does to the model's rows. */
  readonly apply: (rows: Map<string, Row>) => void;
  /** Its answer is its shape's to judge: recorded, never failed on. */
  readonly asked?: true;
  /** The foreign room records' cells it claims (`z`, sync/peers.yaml, Superseded). */
  readonly claims?: readonly RoomClaim[];
  /** The files its run stored, by the hosted id each upload bound (`f`). */
  readonly files?: readonly { ordinal: number; storageId: string; frame: Frame }[];
  /** Sent again prepared first, once answered `stale` (`v`, fields/log.yaml, Hold). */
  readonly prepared?: true;
}

interface LoggedSent {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly row: ArrayBuffer;
  /** docs/spec/fields/log.yaml, Second */
  readonly delta?: ArrayBuffer;
  readonly argument?: string;
  /** docs/spec/fields/disclosure.yaml, Capability: what its field's open granted. */
  readonly cap?: string;
  readonly upTo?: bigint;
}

interface HeldSent {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly field: string;
  readonly counter: number;
  readonly rows: { address: string[]; row: ArrayBuffer }[];
  readonly argument?: string;
  /** docs/spec/fields/log.yaml, Entrusted */
  readonly cap?: string;
  readonly upTo?: bigint;
  readonly pair: Record<string, unknown>;
  /** docs/spec/fields/log.yaml, Removed */
  readonly emptied?: true;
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
const RICHES: ReadonlySet<Viewable> = new Set(["gloss", ...GLOSSES]);
const blank = (field: Viewable): Value =>
  EMPTIES.get(field) ?? (RICHES.has(field) ? mirrored("") : field === TASKS ? [] : "");
const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
const queried = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
const message = (error: unknown): string =>
  error instanceof Error ? `${error.name}: ${error.message}` : JSON.stringify(error);

/** `value` as it must read back: each rich text painted, each tree outlined, every `_id` aside,
 * keys in order. */
const shown = (kind: string, value: Value | undefined): string => {
  const strip = (held: Value | undefined): Value | undefined => {
    if (Array.isArray(held)) return held.map((item) => strip(item) ?? null);
    const fields = valueObject(held);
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
    const fields = valueObject(value) ?? {};
    return JSON.stringify(
      strip({ ...fields, ...(fields.title === "" ? { title: undefined } : {}) }),
    );
  }
  return JSON.stringify(strip(value));
};

/** A rich text's marks painted per char, the latest over an earlier, as maximal runs. */
const painted = (value: Value | undefined): Value => {
  const text = valueText(valueField(value, "text"));
  const chars = text.length;
  const keyed = new Map<string, (Value | undefined)[]>();
  for (const mark of valueItems(valueField(value, "marks"))) {
    const key = valueText(valueField(mark, "key"));
    let held = keyed.get(key);
    if (held === undefined) keyed.set(key, (held = Array.from({ length: chars }, () => undefined)));
    const to = Math.min(Number(valueField(mark, "to")), chars);
    for (let at = Number(valueField(mark, "from")); at < to; at++)
      held[at] = valueField(mark, "value") ?? null;
  }
  const marks: Value[] = [];
  for (const [key, held] of [...keyed].sort(([a], [b]) => compareStrings(a, b))) {
    let at = 0;
    while (at < chars) {
      const mark = held[at];
      let end = at + 1;
      while (end < chars && equalValues(held[end], mark)) end += 1;
      if (mark !== undefined) marks.push({ from: at, key, to: end, value: mark });
      at = end;
    }
  }
  return { marks, text };
};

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

/** What {@link Replay.jotted} counts. */
export type Jotted = "admission" | "ranges";

export class Replay {
  readonly #app = new App();
  readonly #store = new Versions(
    () => undefined,
    new Map([
      [App.TABLE, App.NUMBER],
      [App.BLOCKS, App.BLOCKS_NUMBER],
      [App.PARENTS, App.PARENTS_NUMBER],
      [App.ROOMS, App.ROOMS_NUMBER],
      [App.SEATS, App.SEATS_NUMBER],
      [App.TALLIES, App.TALLIES_NUMBER],
    ]),
    this.#app.indexes,
    new Map(),
    (owner) => Validator.tables(App.SCHEMA, owner),
  );
  readonly #registry = new Registry(this.#store);
  /** The rows plain Convex's run of every applied record leaves, by key. */
  readonly #model = new Map<string, Row>();
  /** Each row's hosted id, as its insert's answer named it, by key. */
  readonly #ids = new Map<string, string>();
  /** The held fields of each row the device holds an applied record of that no fold folded yet,
   * which a settle folds: `Field::pending` in `crates/storage`. */
  readonly #unfolded = new Map<string, Set<string>>();
  readonly #offs = { next: 0 };
  readonly #outcomes: Record<string, number> = {};
  /** The records plain Convex's run applied, by counter. */
  readonly #applied = new Set<number>();
  readonly #origins = new Map<number, string>();
  /** Each answered record's held verdicts, by counter: none where every one applied. */
  readonly #verdicts = new Map<number, string[]>();
  /** Each answered record's outcome, code and refusal, by counter. */
  readonly #answers = new Map<number, string>();
  /** The last counter the device spent: a replica's first record is its push 0. */
  #counter = -1;
  #acked = -1;
  #keys = 0;
  /** Whether every job a call scheduled ran since the last call. */
  #settled = true;
  #step = 0;
  /** The epoch the device's store replicates, which its pushes name: none until a reset's
   * (docs/spec/sync/reset.md, Pushed). */
  #epoch: string | undefined;
  readonly #log: string[] = [];
  readonly #costs = new Costs(this.#store);

  constructor(private readonly seed: number) {
    this.#app.register(this.#registry);
  }

  /** {@link Costs}: the operations committed since the last look judged, `records` the push's
   * where the last is one. */
  #cost(records?: readonly Sent[]): void {
    for (const op of this.#registry.costs()) {
      const push = op.name === App.PUSH || op.name === App.RUN;
      for (const line of this.#costs.judge(
        op,
        this.#step,
        push,
        push ? (records?.length ?? 0) : op.units,
      ))
        this.#say(`cost: ${line}`);
    }
    for (const line of this.#costs.conflicts(this.#step)) this.#say(`cost: ${line}`);
  }

  #say(line: string): void {
    this.#log.push(`  [${this.#step}] ${line}`);
  }

  #fail(check: Failure["check"], text: string): never {
    throw new Stop({ step: this.#step, check, message: text });
  }

  /**
   * An editor's Enter (`demos/notes/convex/blocks.ts`, `split`) over the whole push path: a block
   * whose order a hosted run's two splits filled, settled, then `splits` records, one a call
   * (docs/spec/sync/push.yaml, Batch), the first inserting a block after the order's first and
   * each later one after the block the record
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
          this.#store.docs(this.#store.scoped(App.BLOCKS)).find((each) => each.key === key)
            ?.order ?? null,
        );
      const hosted = (named: string): string => {
        const doc = this.#store
          .docs(this.#store.scoped(App.BLOCKS))
          .find((each) => each.key === named);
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
            const value = [...valueItems(await viewed.field.render())];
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
              this.#blockRow(rowId, "order"),
            );
            return field === undefined ? undefined : await field.render();
          });
          for (const [what, held] of [
            ["row", order()],
            ["field", render ?? order()],
          ] as const)
            if (!equalValues(held, want))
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

  /** The block `rowId`'s `name` as its row holds it. */
  #blockRow(rowId: string, name: "order" | "cells"): Opened {
    const doc = this.#store
      .docs(this.#store.scoped(App.BLOCKS))
      .find((each) => String(each._id) === rowId);
    return { kind: "value", value: Registry.value(doc?.[name] ?? []) };
  }

  /** The device's view of the block `rowId`'s `name`: settled, the field as the deployment holds
   * it, else seeded from its row. */
  async #block(rowId: string, name: "order" | "cells" = "order"): Promise<Viewed> {
    const kind = name === "order" ? this.#app.order : this.#app.cells;
    const ref = Lineage.ref(App.BLOCKS, rowId, name);
    const doc = this.#store
      .docs(this.#store.scoped(App.BLOCKS))
      .find((each) => String(each._id) === rowId);
    const seed = Registry.value(doc?.[name] ?? []);
    return await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored = await Field.open(reads, ref, kind, { kind: "value", value: seed });
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.BLOCKS, rowId, name }, kind, seed),
          kind,
          seed,
        );
      await opened.adopted(seed);
      await opened.lay();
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
   * docs/spec/fields/log.yaml, Hold: a `jot` setting a row's held `body`, which defers its fold,
   * then `n` `label`s of the same row, one record a call, each a plain write that fits beside it, as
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
          const label = valueText(Registry.value(this.#row(key).label ?? ""));
          const body = valueText(Registry.value(this.#row(key).body ?? ""));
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

  /** docs/spec/fields/log.yaml, Hold; docs/spec/principles.yaml, Cost: `n` pure `jot`s of `held`
   * texts of one row, each pushed and settled, then one more naming the first of them or all: the
   * dead index entries its push walked in its writer's admission, and the ranges it began. */
  async jotted(
    n: number,
    held: number,
    naming: "one" | "all",
  ): Promise<{ failure?: Failure; walked: Record<Jotted, number> }> {
    const walked = { admission: 0, ranges: 0 };
    const texts = ["body", NOTE, ...TEXTS].slice(0, held);
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const key = this.#key();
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
          this.#store.tombs = new Map();
          for (let at = 0; at < n; at += 1) {
            await this.#push([await this.#jot(key, texts, "x")]);
            await this.#settle();
          }
          const { deadIn, counted } = this.#store;
          const dead = deadIn.get("admissions") ?? 0;
          const began = counted.ranges;
          await this.#push([await this.#jot(key, naming === "one" ? ["body"] : texts, "x")]);
          walked.admission = (deadIn.get("admissions") ?? 0) - dead;
          walked.ranges = counted.ranges - began;
          await this.#settle();
          for (const text of naming === "one" ? ["body"] : texts) {
            const value = valueText(Registry.value(this.#row(key)[text] ?? ""));
            if (!value.endsWith("x".repeat(n + 1)))
              this.#fail(
                "lost",
                `${n + 1} jots of x left ${text} ending ${JSON.stringify(value.slice(-8))}, plain Convex appends each`,
              );
          }
        });
        return { walked };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, walked };
        throw error;
      }
    });
  }

  /** docs/spec/fields/hosted.yaml, Write; docs/spec/storage/component/tables.md, Crossed;
   * principles.Cost: `pages:editTitle`'s shape, a run no device made patching two collaborative
   * texts of one row by its id, each a keystroke past the last, over a stamped store. Each edit
   * past the first crosses into the component once and reads each document it writes at most
   * twice, its own read and the one Convex's rewrite of it makes, as plain Convex's `editTitle`
   * reads its row, and nothing it does not write but the stamp (docs/spec/sync/reset.md, Hosted)
   * and its author's name in each text it writes (docs/spec/sync/peers.yaml, Indexed). */
  async hosted(): Promise<{ failure?: Failure; counted: string[] }> {
    return await this.#quiet(async () => {
      const counted: string[] = [];
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const key = this.#key();
          await this.#registry.mutation("notes:insert", { key });
          await this.#registry.drain(JOBS);
          const id = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key)?._id;
          if (id === undefined) return this.#fail("threw", "the hosted insert left no row");
          let title = "Untitled";
          for (let at = 0; at < HOSTED; at += 1) {
            title = `${title}${at}`;
            this.#registry.costs();
            await this.#registry.mutation("notes:jot", { id, body: title, t1: title });
            const [op, ...more] = this.#registry.costs();
            await this.#registry.drain(JOBS);
            if (op === undefined || more.length > 0)
              return this.#fail("threw", `edit ${at} committed ${1 + more.length} operations`);
            const { read, rows = {} } = op.tabled;
            const listed = (counts: Record<string, number>): string =>
              Object.entries(counts)
                .map(([table, docs]) => `${table} ${docs}`)
                .join(", ");
            counted.push(
              `edit ${at}: crossed ${op.crossed.join(", ")}; read ${listed(read)}; wrote ${listed(rows)}`,
            );
            if (at === 0) continue;
            if (op.crossed.length > 1)
              this.#fail("crossed", `edit ${at} crossed ${op.crossed.join(", ")}`);
            const over = Object.entries(read).flatMap(([table, docs]) => {
              const named = table === "chunkNames" ? (rows["chunkHeads"] ?? 0) : 0;
              const allowed = table === "contracts" ? 1 : 2 * (rows[table] ?? 0) + named;
              return docs > allowed ? [`${table} ${docs} of ${allowed}`] : [];
            });
            if (over.length > 0)
              this.#fail("crossed", `edit ${at} read past what it writes: ${over.join(", ")}`);
          }
        });
        return { counted };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, counted };
        throw error;
      }
    });
  }

  /** docs/spec/fields/merge.yaml, Floor; docs/spec/principles.yaml, Cost: a hosted text of `chars`
   * characters keeping `n` re-key maps of {@link MAPPED} bytes each below every map its folds
   * write, then hosted edits each appending {@link APPENDED} characters until one's fold writes a
   * map, the kept maps' running total set before each to {@link OVER} bytes past the field's
   * stored bytes where the `n` maps leave room, else to theirs: that fold's map documents read and
   * deleted, whether the edit applied, the edits after it until the maps no longer outweigh the
   * field ({@link DRAINED} at most), and whether each of them lowered the maps' running total. */
  async retired(
    n: number,
    chars: number,
  ): Promise<{
    failure?: Failure;
    read: number;
    deleted: number;
    refused: boolean;
    drained: number | undefined;
    shrinking: boolean;
  }> {
    const out = {
      read: 0,
      deleted: 0,
      refused: false,
      drained: undefined as number | undefined,
      shrinking: false,
    };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const key = this.#key();
          await this.#registry.mutation("notes:insert", { key });
          await this.#registry.drain(JOBS);
          const id = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key)?._id;
          if (typeof id !== "string") return this.#fail("threw", "the hosted insert left no row");
          const field = Lineage.ref(App.TABLE, id, "body");
          const letters = "abcdefghijklmnopqrstuvwxyz";
          let body = Array.from({ length: chars }, (_, at) => letters[at % 26]).join("");
          await this.#registry.mutation("notes:jot", { id, body });
          await this.#registry.drain(JOBS);
          const control = () => {
            const doc = this.#store.docs("chunkHeads").find((each) => each.field === field);
            const mapped = record(doc?.mapped);
            if (doc === undefined || typeof doc.weight !== "number")
              return this.#fail("threw", `the hosted text ${field} has no control`);
            return {
              id: doc._id,
              weight: doc.weight,
              mapped: typeof mapped?.weight === "number" ? mapped.weight : 0,
              least: typeof mapped?.least === "number" ? mapped.least : 0,
              collected: typeof mapped?.collected === "number" ? mapped.collected : undefined,
            };
          };
          const seeded = () =>
            this.#store
              .docs("chunkMaps")
              .filter((doc) => doc.field === field && typeof doc.inc === "number" && doc.inc < 0);
          const map = (inc: number, bytes: number) => ({
            field,
            inc,
            version: 1,
            map: new Uint8Array(bytes).buffer,
          });
          for (let from = 0; from < n; from += SEEDED)
            await this.#store.write(async (ctx) => {
              for (let at = from; at < Math.min(n, from + SEEDED); at += 1)
                await ctx.db.insert("chunkMaps", map(-2 - at, MAPPED));
            });
          const before = control();
          await this.#store.write(async (ctx) => {
            await ctx.db.patch("chunkHeads", before.id, {
              mapped: {
                weight: before.mapped + n * MAPPED,
                least: Math.min(before.least, -1 - n),
                ...(before.collected === undefined ? {} : { collected: before.collected }),
              },
            });
          });
          const pad = async () => {
            const now = control();
            const padded = seeded().find((doc) => doc.inc === -1);
            const old = padded?.map instanceof ArrayBuffer ? padded.map.byteLength : 0;
            const size = Math.max(0, now.weight + OVER - (now.mapped - old));
            await this.#store.write(async (ctx) => {
              if (padded !== undefined) await ctx.db.delete("chunkMaps", padded._id);
              if (size > 0) await ctx.db.insert("chunkMaps", map(-1, size));
              await ctx.db.patch("chunkHeads", now.id, {
                mapped: {
                  weight: now.mapped - old + size,
                  least: now.least,
                  ...(now.collected === undefined ? {} : { collected: now.collected }),
                },
              });
            });
          };
          const edit = async (): Promise<{ wrote: boolean; refused: boolean; read: number }> => {
            const held = this.#store.count("chunkMaps") - seeded().length;
            body = `${body}${letters.repeat(Math.ceil(APPENDED / 26)).slice(0, APPENDED)}`;
            this.#registry.costs();
            const refused = await this.#registry.mutation("notes:jot", { id, body }).then(
              () => false,
              () => true,
            );
            const [op] = this.#registry.costs();
            await this.#registry.drain(JOBS);
            const wrote = this.#store.count("chunkMaps") - seeded().length > held;
            return { wrote, refused, read: op?.tabled.read["chunkMaps"] ?? 0 };
          };
          for (let attempt = 0; ; attempt += 1) {
            if (attempt === RETIRED)
              return this.#fail("threw", `${RETIRED} appends of ${APPENDED} wrote no map`);
            await pad();
            const kept = seeded().length;
            const ran = await edit();
            if (ran.refused) {
              out.refused = true;
              return;
            }
            if (!ran.wrote) continue;
            out.read = ran.read;
            out.deleted = kept - seeded().length;
            break;
          }
          out.shrinking = true;
          for (let after = 0; after < DRAINED; after += 1) {
            const now = control();
            if (now.mapped <= now.weight) {
              out.drained = after;
              break;
            }
            const ran = await edit();
            if (ran.refused) {
              out.refused = true;
              return;
            }
            if (control().mapped >= now.mapped) out.shrinking = false;
          }
          const value = valueText(Registry.value(this.#row(key).body ?? ""));
          if (value !== body)
            this.#fail(
              "lost",
              `${field} holds ${value.length} characters after its edits, plain Convex holds ${body.length}`,
            );
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/fields/merge.yaml, Floor; docs/spec/runtime/limits/transactions.yaml, Ranged:
   * {@link CROWDED} pushes, each folding its record in its own transaction, for it writes a plain
   * column too, and each appending a character to `texts` held texts of one row, the last of which keeps re-key maps {@link OVER} bytes past its stored bytes: the maps' bytes past the
   * field's after each push, before any job runs. */
  async crowded(texts: number): Promise<{ failure?: Failure; excess: number[] }> {
    const excess: number[] = [];
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const named = ["body", NOTE, ...TEXTS].slice(0, texts);
          const { key, id } = await this.#inserted();
          await this.#push([await this.#jot(key, named, "seed")]);
          await this.#settle();
          const field = Lineage.ref(App.TABLE, id, named.at(-1) ?? "body");
          await this.#outweigh(field, 2);
          for (let at = 0; at < CROWDED; at += 1) {
            await this.#push([await this.#jot(key, named, "x", `label ${at}`)]);
            const now = this.#control(field);
            excess.push(now.mapped - now.weight);
            await this.#settle();
          }
        });
        return { excess };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, excess };
        throw error;
      }
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged: a run writing a text of {@link GROWN}
   * characters, then a short one of the same row whose {@link TRAILING} re-key maps outweigh it,
   * leaving `room` bytes to write: the maps its fold read and retired, and the bytes the commit wrote. The
   * run is a push that holds both texts (`held`), one that holds neither (`unheld`), one that
   * holds the first alone, then a short one, and writes another row's label of {@link GROWN}
   * characters (`beside`), one that holds both, the short one first (`before`), one that holds both
   * and writes the short one again, a value its record does not hold, itself (`over`) or in a
   * nested call (`nested`), the application's
   * own call (`hosted`), or its own call writing a list too: another row's logged one as long
   * (`logged`), half as long beside the short text (`same`), another row's held one as long
   * (`later`), or another row's naming {@link PAIRED} rows devices minted (`paired`).
   * In `kept` both texts are short and outweighed and hold no kept fold, and the second, its maps
   * written at the version this fold takes, retires none and keeps its first. */
  async trailing(
    room: number,
    run: Trailed,
  ): Promise<{
    failure?: Failure;
    read: number;
    retired: number;
    written: number;
  }> {
    const out = { read: 0, retired: 0, written: 0 };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key, id } =
            run === "beside" || run === "kept" ? await this.#inserted() : await this.#grown();
          await this.#push([await this.#jot(key, ["body", NOTE], "seed")]);
          await this.#settle();
          const body = Lineage.ref(App.TABLE, id, "body");
          const field = run === "kept" ? body : Lineage.ref(App.TABLE, id, NOTE);
          const maps = () =>
            this.#store.docs("chunkMaps").filter((doc) => doc.field === field).length;
          await this.#outweigh(field, TRAILING);
          if (run === "kept") {
            const note = Lineage.ref(App.TABLE, id, NOTE);
            await this.#outweigh(note, 1, this.#control(note).version + 1);
            for (const each of [field, note]) await this.#unkept(each);
          }
          const before = maps();
          const beside = ["beside", "logged", "later", "paired"].includes(run)
            ? await this.#inserted()
            : undefined;
          const refs = run === "paired" ? await this.#paired(PAIRED) : undefined;
          const jot = await this.#jot(
            key,
            run === "same" ? [NOTE] : run === "before" ? [NOTE, "body"] : ["body", NOTE],
            "x",
          );
          const args = {
            ...jot.args,
            key: this.#key(),
            room,
            value: 0,
            ...(beside === undefined ? {} : { beside: beside.id }),
            ...(run === "beside" ? { label: "l".repeat(GROWN) } : {}),
            ...(run === "logged" ? { blocks: [{ t: "b".repeat(GROWN) }] } : {}),
            ...(run === "later" ? { items: [{ k: "i".repeat(GROWN) }] } : {}),
            ...(refs === undefined ? {} : { refs: refs.map((ref) => ({ t: "", ref })) }),
            ...(run === "over" || run === "nested"
              ? { over: { note: OVERWRITTEN, nested: run === "nested" } }
              : {}),
            ...(run === "same" ? { beside: id, blocks: [{ t: "b".repeat(GROWN / 2) }] } : {}),
          };
          const holds = ["held", "before", "over", "nested"].includes(run);
          const pushed = holds || run === "unheld" || run === "beside";
          if (!pushed) await this.#registry.mutation("notes:heavy", args);
          else
            await this.#push([
              {
                ...jot,
                name: "heavy",
                args,
                minted: TRAILING_ROWS,
                held: jot.held.filter(({ name }) => holds || (run === "beside" && name !== NOTE)),
                ...(run === "held" || run === "before" ? {} : { apply: () => {} }),
              },
            ]);
          if (run === "over" || run === "nested") {
            const note = valueText(Registry.value(this.#row(key)[NOTE] ?? ""));
            if (note !== OVERWRITTEN)
              this.#fail("lost", `${field} holds ${note}, plain Convex holds ${OVERWRITTEN}`);
          }
          const kept = this.#store
            .docs("chunkMaps")
            .flatMap((doc) =>
              doc.field === field && doc.map instanceof ArrayBuffer ? [doc.map.byteLength] : [],
            )
            .reduce((sum, bytes) => sum + bytes, 0);
          if (this.#control(field).mapped !== kept)
            this.#fail(
              "invariant",
              `${field} counts ${this.#control(field).mapped} B of maps and keeps ${kept} B`,
            );
          out.retired = before - maps();
          out.read = this.#store.tabled.read["chunkMaps"] ?? 0;
          out.written = this.#store.spent?.bytesWritten ?? 0;
          if (run === "kept") {
            const note = Lineage.ref(App.TABLE, id, NOTE);
            const head = this.#store.docs("chunkHeads").find((doc) => doc.field === note);
            if (head?.folds === undefined)
              this.#fail("threw", "the text folded beside kept no fold");
          }
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** `n` blocks filed under lineages a device minted, so a row naming one keeps its pair. */
  async #paired(n: number): Promise<string[]> {
    return await this.#store.write(async (ctx) => {
      const ids: string[] = [];
      for (let ordinal = 0; ordinal < n; ordinal += 1) {
        const lineage = Replay.#minted(App.BLOCKS, REPLICA, ordinal, 1);
        const rowId = await ctx.app.insert(App.BLOCKS, {
          key: this.#key(),
          order: [],
          [EMBEDDED]: Embedded.decode({}).filed(lineage, Pairs.NONE).value,
        });
        await ctx.db.insert("insertions", {
          table: App.BLOCKS,
          rowId,
          owner: "",
          counter: 0,
          ordinal,
          lineage,
        });
        ids.push(rowId);
      }
      return ids;
    });
  }

  /** docs/spec/mutations/admission.yaml, Slot, Retired; docs/spec/storage/outbox.md, Twice: a push
   * refused with `data` characters, whose acknowledgement covers {@link FORWARDED} forwarded calls'
   * kept values, the first's id one character and every later one's {@link NAMED}: the bytes its
   * settle left the admission row, the most the row took while the pass it started ran to its end,
   * the forwarded receipts and the collection left, and whether the refusal's resend is answered
   * from its receipt. */
  async widened(data: number): Promise<{
    failure?: Failure;
    fitted: number;
    most: number;
    left: number;
    collection: string;
    resent: string;
  }> {
    const out = { fitted: 0, most: 0, left: 0, collection: "", resent: "" };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          for (let at = 0; at < FORWARDED; at += 1)
            await this.#registry.mutation(App.PUSH, {
              request: {
                kind: "forward",
                epoch: this.#epoch ?? null,
                replicaId: REPLICA,
                mutationId:
                  at === 0 ? "a" : `${"b".repeat(NAMED - 2)}${String(at).padStart(2, "0")}`,
                partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                contract: CURRENT_WIRE_CONTRACT_ID,
                crossed: false,
                functionName: "notes:heavy",
                args: { key, room: LIMITS.bytesWritten, value: ANSWERED },
              },
            });
          // docs/spec/storage/outbox.md, Twice: the calls' receipts go once a record after them is
          // acknowledged, which the next push does.
          await this.#denied(key, 1);
          const before = this.#acked;
          const denied = await this.#denied(key, data);
          out.fitted = this.#admission().bytes;
          out.most = out.fitted;
          while (this.#registry.pending) {
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
            out.most = Math.max(out.most, this.#admission().bytes);
          }
          out.left = this.#store.docs("receipts").filter((doc) => "forwarded" in doc).length;
          out.collection = String(this.#admission().row.collection);
          this.#acked = before;
          this.#answers.delete(denied.counter);
          await this.#push([denied]);
          out.resent = this.#answers.get(denied.counter) ?? "none";
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/storage/outbox.md, Twice: two calls forwarded under ids of `bytes` characters, each
   * inserting a row, then a record after them, a push acknowledging it and the pass that starts run to
   * its end: what each call answered, the rows and receipts they wrote, the most bytes the admission
   * row took and the calls' receipts left. */
  async forwarded(bytes: number): Promise<{
    failure?: Failure;
    answers: string[];
    wrote: number;
    most: number;
    left: number;
  }> {
    const out = { answers: new Array<string>(), wrote: 0, most: 0, left: 0 };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const count = () =>
            this.#store.count("receipts") + this.#store.count(this.#store.scoped(App.PARENTS));
          const before = count();
          for (const each of ["a", "b"])
            out.answers.push(
              await this.#registry
                .mutation(App.PUSH, {
                  request: {
                    kind: "forward",
                    epoch: this.#epoch ?? null,
                    replicaId: REPLICA,
                    mutationId: each.repeat(bytes),
                    partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                    contract: CURRENT_WIRE_CONTRACT_ID,
                    crossed: false,
                    functionName: "notes:heavy",
                    args: { key, room: LIMITS.bytesWritten - MARGIN, value: 1 },
                  },
                })
                .then(
                  () => "answered",
                  (error: unknown) => {
                    const data = error instanceof ConvexError ? record(error.data) : undefined;
                    return data === undefined
                      ? `untyped ${message(error)}`
                      : `${String(data.code)} ${String(data.refusal ?? data.message)}`;
                  },
                ),
            );
          out.wrote = count() - before;
          for (let at = 0; at < 2; at += 1) await this.#denied(key, 1);
          out.most = this.#admission().bytes;
          while (this.#registry.pending) {
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
            out.most = Math.max(out.most, this.#admission().bytes);
          }
          out.left = this.#store.docs("receipts").filter((doc) => "forwarded" in doc).length;
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/sync/pages.yaml, Unreturned; docs/spec/principles.yaml, Cost: a hosted page of
   * `rows` notes read through `notes:listed`, which returns them, and `notes:summed`, which reads
   * them and returns none: the capability digests and refs each read derives, a read. */
  async derived(
    rows: number,
  ): Promise<{ query: string; returned: number; digests: number; refs: number }[]> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const key = this.#key();
      for (let at = 0; at < rows; at += ABSORBED)
        await this.#registry.mutation("notes:fill", { key, count: Math.min(ABSORBED, rows - at) });
      await this.#registry.drain(JOBS);
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const digest = ValueHasher.prototype.digest;
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const refs = Installation.prototype.refs;
      const counted: { query: string; returned: number; digests: number; refs: number }[] = [];
      for (const query of ["listed", "summed"]) {
        let [digests, walked] = [0, 0];
        ValueHasher.prototype.digest = function (this: ValueHasher, value: unknown) {
          digests += 1;
          return Reflect.apply(digest, this, [value]);
        };
        Installation.prototype.refs = function (this: Installation, ...args) {
          walked += 1;
          return Reflect.apply(refs, this, args);
        };
        let page: Value;
        try {
          page = await this.#landed(`${Transport.READS}/notes:${query}`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: {
              paginationOpts: { numItems: rows, cursor: null },
              ...(query === "listed" ? { fail: false } : {}),
            },
          });
        } finally {
          ValueHasher.prototype.digest = digest;
          Installation.prototype.refs = refs;
        }
        const returned = valueItems(valueField(page, "changes") ?? []).length;
        counted.push({ query, returned, digests, refs: walked });
      }
      return counted;
    });
  }

  /** docs/spec/fields/disclosure.yaml, Capability; principles.Cost: the texts a hosted read of a
   * page of `rows` notes absorbs into its capability seals past the ones each answered row needs,
   * its table and id and each tag's name and digest. */
  async identified(rows: number): Promise<{ rows: number; capped: number; extra: number }> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const key = this.#key();
      for (let at = 0; at < rows; at += ABSORBED)
        await this.#registry.mutation("notes:fill", { key, count: Math.min(ABSORBED, rows - at) });
      await this.#registry.drain(JOBS);
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const text = Hasher.prototype.text;
      let texts = 0;
      Hasher.prototype.text = function (this: Hasher, part: string) {
        if (new Error().stack?.includes("/src/lib/seal.ts") === true) texts += 1;
        return Reflect.apply(text, this, [part]);
      };
      let page: Value;
      try {
        page = await this.#landed(`${Transport.READS}/notes:listed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { paginationOpts: { numItems: rows, cursor: null }, fail: false },
        });
      } finally {
        Hasher.prototype.text = text;
      }
      let [capped, needed] = [0, 0];
      for (const change of valueItems(valueField(page, "changes") ?? [])) {
        const caps = valueItems(valueField(change, "caps") ?? []).length;
        if (caps === 0) continue;
        capped += 1;
        needed += 2 + 2 * caps;
      }
      return { rows, capped, extra: texts - needed };
    });
  }

  /** docs/spec/sync/peers.yaml, Housed; principles.Cost: a hosted read of `rows` tallies of one
   * room: the times it decodes a row's stored units and encodes units, the rows it answers with
   * units, and those whose units are not the bytes their row stores. */
  async unitised(
    rows: number,
  ): Promise<{ rows: number; decoded: number; encoded: number; held: number; other: number }> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const room = await this.#registry.mutation("notes:seated", { count: rows });
      await this.#registry.drain(JOBS);
      const units = Object.getOwnPropertyDescriptor(Embedded.prototype, "units");
      // oxlint-disable-next-line typescript/unbound-method -- called on its row below
      const read = units?.get;
      if (units === undefined || read === undefined) throw new TypeError("Embedded.units is gone");
      const encode = Embedded.encode;
      let [decoded, encoded] = [0, 0];
      Object.defineProperty(Embedded.prototype, "units", {
        ...units,
        get(this: Embedded) {
          if (this.held !== undefined) decoded += 1;
          return Reflect.apply(read, this, []);
        },
      });
      Embedded.encode = (held) => {
        encoded += 1;
        return encode(held);
      };
      let page: Value;
      try {
        page = await this.#landed(`${Transport.READS}/notes:housed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { room },
        });
      } finally {
        Object.defineProperty(Embedded.prototype, "units", units);
        Embedded.encode = encode;
      }
      const stored = await this.#store.read(this.#store.now, async (ctx) => {
        const kept = new Map<string, string>();
        for (const tally of await ctx.app.query(App.TALLIES).collect()) {
          const { held } = Embedded.decode(tally);
          if (held !== undefined) kept.set(String(tally._id), Hex.encode(new Uint8Array(held)));
        }
        return kept;
      });
      let [held, other] = [0, 0];
      for (const change of valueItems(valueField(page, "changes") ?? [])) {
        const bytes = valueField(change, "units");
        if (bytes instanceof ArrayBuffer) held += 1;
        const want = stored.get(valueText(valueField(change, "rowId")));
        const got = bytes instanceof ArrayBuffer ? Hex.encode(new Uint8Array(bytes)) : undefined;
        if (got !== want) other += 1;
      }
      return { rows, decoded, encoded, held, other };
    });
  }

  /** docs/spec/mutations/admission.yaml, Marked: what each skipped read would have found is found.
   * `reads`: the `mints` and `amends` ranges the second insert of a writer reads, its first
   * acknowledged. Then a minted id filed by a writer's first push, by another writer of its root,
   * by one a second move away, or beside a lower counter of another table, claimed again by the
   * writer that minted it, is refused; and the amend of a record a writer's first push logged goes
   * once `acked` covers it, across a reset too. Each red names its case. */
  async marked(): Promise<{ failed: string[]; reads: { mints: number; amends: number } }> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      let epoch: string | undefined;
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const pushed = async (
        replicaId: string,
        counter: number,
        sent: {
          readonly name?: string;
          readonly args?: Record<string, Value>;
          readonly ids?: readonly string[];
          readonly root?: string;
          readonly acked?: number;
          readonly moved?: { readonly from: number; readonly succeeds: string };
        },
      ): Promise<string> => {
        const answer = await this.#pushed({
          kind: "push",
          contract: CURRENT_WIRE_CONTRACT_ID,
          replicaId,
          replicaRoot: sent.root ?? replicaId,
          partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
          ...(sent.acked === undefined ? {} : { acked: sent.acked }),
          ...(epoch === undefined ? {} : { epoch }),
          ...sent.moved,
          records: [
            {
              n: `notes:${sent.name ?? "insert"}`,
              a: sent.args ?? { key: this.#key() },
              c: counter,
              k: counter * MINTING * MINTING,
              s: "0".repeat(32),
              t: EPOCH + counter,
              p: new ArrayBuffer(8),
              ...(sent.ids === undefined ? {} : { i: sent.ids.join(","), m: MINTING }),
            },
          ],
        }).then(
          (value) => valueItems(valueField(Registry.value(value), "answers"))[0] ?? null,
          (error: unknown) => {
            if (!(error instanceof ConvexError)) throw error;
            return { outcome: "rejected", error: error.data } satisfies Value;
          },
        );
        return ["outcome", "code"]
          .map((name) =>
            valueText(
              valueField(name === "code" ? (valueField(answer, "error") ?? null) : answer, name),
            ),
          )
          .join(" ")
          .trim();
      };
      const applied = async (what: string, answer: Promise<string>): Promise<void> => {
        const said = await answer;
        if (!/^(?:merge|head|none)$/u.test(said)) failed.push(`${what} answered ${said}`);
      };
      const again = async (what: string, replica: string, counter: number, id: string) => {
        const said = await pushed(replica, counter, { ids: [id] });
        if (!said.startsWith("rejected"))
          failed.push(`${what}, claimed again by the writer that minted it, answered ${said}`);
      };
      const hex = (replica: string): string => Hex.encode(Writer.replica(replica).bytes);
      const id = (replica: string, low: number, table: string = App.TABLE): string =>
        Replay.#minted(table, replica, low);
      const [plain, first, left, moved, far, wide, taker] = [
        "a1",
        "a2",
        "a3",
        "a4",
        "a5",
        "a6",
        "a7",
      ].map((each) => each.repeat(16));

      await applied("a first insert", pushed(plain, 0, { ids: [id(plain, 1)] }));
      await applied("a second insert", pushed(plain, 1, { ids: [id(plain, 401)], acked: 0 }));
      const reads = {
        mints: this.#store.tabled.ranged["mints"] ?? 0,
        amends: this.#store.tabled.ranged["amends"] ?? 0,
      };

      await applied("a writer's first push", pushed(first, 0, { ids: [id(first, 7)] }));
      await again("an id a writer's first push filed", first, 1, id(first, 7));

      await applied("a writer's insert", pushed(left, 0, { ids: [id(left, 1)] }));
      await applied(
        "a moved record",
        pushed(moved, 0, {
          root: left,
          ids: [id(left, 9)],
          moved: { from: 0, succeeds: hex(left) },
        }),
      );
      await again("an id a record moved off a writer filed", left, 1, id(left, 9));
      await applied(
        "a record moved twice",
        pushed(far, 0, {
          root: left,
          ids: [id(left, 11)],
          moved: { from: 0, succeeds: hex(moved) },
        }),
      );
      await again("an id a record moved twice filed", left, 2, id(left, 11));

      await applied("a writer's insert", pushed(wide, 0, { ids: [id(wide, 1)] }));
      await applied(
        "a moved record of two tables",
        pushed(taker, 0, {
          root: wide,
          name: "coupled",
          ids: [id(wide, 40), id(wide, 20, App.PARENTS)],
          moved: { from: 0, succeeds: hex(wide) },
        }),
      );
      await again("an id a moved record filed beside a lower one", wide, 1, id(wide, 40));

      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      await this.#registry.drain(JOBS);
      const rowId = this.#row(key)._id;
      for (const [at, reset] of [false, true].entries()) {
        const replica = `b${at + 1}`.repeat(16);
        const writer = hex(replica);
        await applied(
          "a first push of a list",
          pushed(replica, 0, {
            name: "lay",
            args: { id: rowId, field: REFS, value: [{ t: `r${at}` }] },
          }),
        );
        if (!this.#store.docs("fieldLog").some((logged) => logged.writer === writer))
          failed.push("a first push of a list logged no row");
        await this.#store.write(async (ctx) => {
          const amends: Amends = Reflect.construct(Amends, [ctx.db]);
          await amends.file({ writer, counter: 0, kind: "flipped", code: "EMBEDDED_REJECTED" });
        });
        if (reset) {
          await this.#store.write(async (ctx) => {
            const stamp = await ctx.db.query("contracts").first();
            if (stamp !== null)
              await ctx.db.patch("contracts", stamp._id, { wire: "another contract" });
          });
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const [stamp] = this.#store.docs("contracts");
          const begun = valueField(Registry.value(stamp?.status ?? null), "epoch");
          if (typeof begun !== "string") throw new TypeError("a reset began no epoch");
          epoch = begun;
        }
        await applied("a push acknowledging it", pushed(replica, 1, { acked: 0 }));
        const kept = this.#store.docs("amends").filter((amend) => amend.writer === writer).length;
        if (kept > 0)
          failed.push(
            `an amend of a writer's first push${reset ? ", a reset between," : ""} stood once acked covered it`,
          );
      }
      await again("an id filed before a reset", first, 2, id(first, 7));
      return { failed, reads };
    });
  }

  /** docs/spec/sync/push.yaml, Batch: a call of two records is refused
   * `EMBEDDED_INVALID_ARGUMENT` and files neither, and each record's own call then files it. Each
   * red names its case. */
  async several(): Promise<string[]> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      const replicaId = "c1".repeat(16);
      const record = (counter: number) => ({
        n: "notes:insert",
        a: { key: this.#key() },
        c: counter,
        k: counter * MINTING * MINTING,
        s: "0".repeat(32),
        t: EPOCH + counter,
        p: new ArrayBuffer(8),
      });
      const call = async (records: readonly ReturnType<typeof record>[]): Promise<string> =>
        await this.#pushed({
          kind: "push",
          contract: CURRENT_WIRE_CONTRACT_ID,
          replicaId,
          replicaRoot: replicaId,
          partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
          records: [...records],
        }).then(
          (value) =>
            valueItems(valueField(Registry.value(value), "answers"))
              .map((answer) => valueText(valueField(answer, "outcome")))
              .join(" "),
          (error: unknown) => {
            if (!(error instanceof ConvexError)) throw error;
            return `refused ${valueText(valueField(error.data, "code"))}`;
          },
        );
      const rows = async (): Promise<number> =>
        await this.#store.read(
          this.#store.now,
          async (ctx) => (await ctx.app.query(App.TABLE).collect()).length,
        );
      const [first, second] = [record(0), record(1)];
      const before = await rows();
      const both = await call([first, second]);
      if (both !== "refused EMBEDDED_INVALID_ARGUMENT")
        failed.push(`a call of two records answered ${both}`);
      const refused = (await rows()) - before;
      if (refused !== 0) failed.push(`a call of two records inserted ${refused} row(s)`);
      for (const [what, sent] of [
        ["the first record's own call", first],
        ["the second record's own call", second],
      ] as const) {
        const said = await call([sent]);
        if (!/^(?:merge|head|none)$/u.test(said)) failed.push(`${what} answered ${said}`);
      }
      const filed = (await rows()) - before;
      if (filed !== 2) failed.push(`two records, each in its own call, inserted ${filed} row(s)`);
      return failed;
    });
  }

  /** docs/spec/mutations/replay.yaml, Admitted: a record whose handler runs clean and whose
   * replica's admission row answers it, minting below the replica's clock or past the next counter,
   * is answered from that row (`clock`, `out-of-order`) and files nothing.
   * docs/spec/mutations/admission.yaml, Gap, Resend: a retired writer's records admitted across
   * gaps in its counters each answer a resend as they first answered. Each red names its case. */
  async gapped(): Promise<string[]> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      const replicaId = "c3".repeat(16);
      const record = (counter: number, clock = (counter + 1) * MINTING * MINTING) => ({
        n: "notes:insert",
        a: { key: this.#key() },
        c: counter,
        k: clock,
        s: counter.toString(16).padStart(32, "0"),
        t: EPOCH + counter,
        p: new ArrayBuffer(8),
      });
      type Sent = ReturnType<typeof record>;
      const call = async (sent: Sent, replayed: boolean): Promise<string> =>
        await this.#pushed({
          kind: "push",
          contract: CURRENT_WIRE_CONTRACT_ID,
          replicaId,
          replicaRoot: replicaId,
          partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
          ...(replayed ? { replayed: true as const } : {}),
          records: [sent],
        }).then(
          (value) =>
            valueItems(valueField(Registry.value(value), "answers"))
              .map((answer) => valueText(valueField(answer, "outcome")))
              .join(" "),
          (error: unknown) => {
            if (!(error instanceof ConvexError)) throw error;
            return `refused ${valueText(valueField(error.data, "code"))}`;
          },
        );
      const rows = async (): Promise<number> =>
        await this.#store.read(
          this.#store.now,
          async (ctx) => (await ctx.app.query(App.TABLE).collect()).length,
        );
      const before = await rows();
      const first = new Map<number, { sent: Sent; said: string }>();
      const resent = async (when: string): Promise<void> => {
        for (const [counter, { sent, said }] of first) {
          const again = await call(sent, counter > 0);
          if (again !== said)
            failed.push(`counter ${counter} resent ${when} answered ${again}, and first ${said}`);
        }
      };
      for (const counter of [0, 2, 5]) {
        const sent = record(counter);
        const said = await call(sent, counter > 0);
        first.set(counter, { sent, said });
        if (!/^(?:merge|head|none)$/u.test(said))
          failed.push(`counter ${counter}, admitted at its own counter, answered ${said}`);
        await resent(`after counter ${counter}`);
        if (counter > 0) continue;
        const behind = await call(record(1, 0), false);
        if (behind !== "clock")
          failed.push(`a clean record minting below its replica's clock answered ${behind}`);
        const ahead = await call(record(3), false);
        if (ahead !== "out-of-order")
          failed.push(`a clean record past its writer's next counter answered ${ahead}`);
      }
      const filed = (await rows()) - before;
      if (filed !== 3) failed.push(`counters 0, 2 and 5 and their resends left ${filed} row(s)`);
      return failed;
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: the bytes a run of `calls` nested
   * calls over two modules hands each of them. */
  async fanned(calls: number): Promise<number> {
    const names = [`${Transport.MODULE}/notes:inner`, `${Transport.MODULE}/other:touch`];
    const bytes = () =>
      names.reduce((sum, name) => sum + (this.#registry.handed.get(name)?.bytes ?? 0), 0);
    const before = bytes();
    await this.#registry.mutation("notes:fan", { calls });
    return (bytes() - before) / calls;
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: the reserve sums a run's guard adds a
   * call, `calls` calls started together. */
  async swarmed(calls: number): Promise<number> {
    const plus = Meter.plus;
    let added = 0;
    Meter.plus = (a, b) => {
      added += 1;
      return plus(a, b);
    };
    try {
      await this.#registry.query("notes:swarm", { calls });
    } finally {
      Meter.plus = plus;
    }
    return added / calls;
  }

  /** docs/spec/sync/pages.yaml, Nested: the bytes a nested query of a plain `null` crosses, its
   * arguments and its answer. */
  async queried(): Promise<number> {
    const crossings = new Map<string, { calls: number; args: number; result: number }>();
    this.#registry.crossings = crossings;
    await this.#registry.mutation("notes:fan", { calls: 10, query: true });
    this.#registry.crossings = undefined;
    const held = crossings.get(`${Transport.MODULE}/notes:still`);
    return held === undefined ? 0 : (held.args + held.result) / held.calls;
  }

  /** docs/spec/sync/pages.yaml, Chunked: the chunks of an open of `padded` over `rows` rows, padded
   * so its value sits just within Convex's return limit, or why it did not land whole. */
  async chunked(rows: number): Promise<number | Failure> {
    return await this.#quiet(async () => {
      let chunks = 0;
      try {
        await this.#guard(async () => {
          for (let at = 0; at < rows; at += 1)
            await this.#registry.mutation("notes:insert", { key: this.#key() });
          const paginationOpts = { numItems: rows, cursor: null };
          const bare = DocumentSize.value(
            Registry.value(await this.#registry.query("notes:padded", { paginationOpts, pad: 0 })),
          );
          const pad = Math.floor((LIMITS.functionResultBytes - 1024 - bare) / rows);
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const path = `${Transport.READS}/notes:padded`;
          const args = {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { paginationOpts, pad },
          };
          const counted = Replay.#chunks(Registry.value(await this.#registry.query(path, args)));
          const whole = await this.#landed(path, args);
          const page = valueItems(valueField(valueField(whole, "result") ?? null, "page"));
          if (page.length !== rows)
            this.#fail(
              "refused",
              `padded's ${rows} rows answered ${counted} chunks of ${page.length} rows, not their rows whole`,
            );
          chunks = counted;
        });
        return chunks;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** What `name` answers `args`, or the text of its refusal. */
  /** docs/spec/sync/pages.yaml, Chunked: how many chunks an answer spans, one naming no part. */
  static #chunks(this: void, answer: Value): number {
    const part = valueField(answer, "part");
    if (part === undefined) return 1;
    const chunks = valueField(part, "chunks");
    return typeof chunks === "number" ? chunks : 0;
  }

  static #digest(this: void, answer: Value): Value | undefined {
    return valueField(valueField(answer, "part") ?? null, "digest");
  }

  static #drawn(this: void, answer: Value): Value | undefined {
    return valueField(valueField(answer, "part") ?? null, "drawn");
  }

  /** docs/spec/sync/pages.yaml, Chunked: a read's answer as the device lands it, each later chunk
   * read at its index, every chunk naming one digest and the text they spell digesting to it. */
  async #landed(name: string, args: Record<string, unknown>): Promise<Value> {
    const request = record(args[Transport.READ]) ?? {};
    const first = Registry.value(await this.#registry.query(name, args));
    const drawn = Replay.#drawn(first);
    const chunk = async (at: number) =>
      Registry.value(
        await this.#registry.query(name, {
          ...args,
          [Transport.READ]: { ...request, chunk: at, drawn },
        }),
      );
    if (DocumentSize.value(first) > LIMITS.functionResultBytes)
      this.#fail("refused", `${name}'s chunk 0 is past Convex's return limit`);
    const digest = Replay.#digest(first);
    const chunks = Replay.#chunks(first);
    let text = valueText(valueField(first, "text") ?? null);
    for (let at = 1; at < chunks; at += 1) {
      const later = await chunk(at);
      if (
        Replay.#digest(later) !== digest ||
        Replay.#chunks(later) !== chunks ||
        DocumentSize.value(later) > LIMITS.functionResultBytes
      )
        this.#fail(
          "refused",
          `${name}'s chunk ${at} named another answer than its chunk 0, or was past the return limit`,
        );
      text += valueText(valueField(later, "text") ?? null);
    }
    if (
      chunks > 1 &&
      Hex.encode(new Hasher(Domain.CHUNK).fixed(Bytes.utf8(text)).finish()) !== digest
    )
      this.#fail("refused", `${name}'s chunks spell a text their digest does not name`);
    const answer = Values.decodeJson(JSON.parse(text));
    if (answer !== null && typeof answer === "object" && !Array.isArray(answer)) {
      const { result } = answer;
      if (typeof result === "string") answer.result = Values.decodeJson(JSON.parse(result));
    }
    return Values.convex(answer);
  }

  /** The deployment's `notes` row of `key`. */
  #row(key: string): Doc {
    const [doc] = this.#rows("key", [key]);
    if (doc === undefined) this.#fail("lost", `the row ${key} is gone`);
    return doc;
  }

  /** The deployment's `notes` rows whose `field` is each of `values`, in their order, from one scan
   * of the table. */
  #rows(field: "key" | "_id", values: readonly string[]): Doc[] {
    const docs = new Map(
      this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc[field], doc]),
    );
    return values.map((value) => {
      const doc = docs.get(value);
      if (doc === undefined) this.#fail("lost", `the row ${value} is gone`);
      return doc;
    });
  }

  /** docs/spec/mutations/admission.yaml, Slot: a push refused with `data` characters, then a push's
   * mark of the writer's newest deployment counter, which its admission row
   * held none of: the row's bytes after each, and what a resend of the refusal answers. */
  async logged(
    data: number,
  ): Promise<{ failure?: Failure; fitted: number; most: number; resent: string }> {
    const out = { fitted: 0, most: 0, resent: "" };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const before = this.#acked;
          const denied = await this.#denied(key, data);
          out.fitted = this.#admission().bytes;
          await this.#store.write(async (ctx) => {
            const admissions: Admissions = Reflect.construct(Admissions, [ctx, undefined]);
            await (await admissions.receipts(WRITER)).hold([]);
            await new Log(admissions).mark({ writer: WRITER, deployed: denied.counter });
            await admissions.file();
            await admissions.close();
          });
          const { row, bytes } = this.#admission();
          if (row.deployed !== denied.counter) this.#fail("threw", "the call marked no counter");
          out.most = bytes;
          this.#acked = before;
          this.#answers.delete(denied.counter);
          await this.#push([denied]);
          out.resent = this.#answers.get(denied.counter) ?? "none";
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** The control of the held text `field`: its stored bytes and its re-key maps'. */
  #control(field: string): { id: string; weight: number; mapped: number; version: number } {
    const doc = this.#store.docs("chunkHeads").find((each) => each.field === field);
    if (doc === undefined || typeof doc.weight !== "number")
      return this.#fail("threw", `the held text ${field} has no control`);
    const mapped = record(doc.mapped)?.weight;
    return {
      id: doc._id,
      weight: doc.weight,
      mapped: typeof mapped === "number" ? mapped : 0,
      version: Number(record(doc.version)?.counter),
    };
  }

  /** `count` re-key maps kept for the held text `field`, each {@link OVER} bytes past its stored
   * bytes. */
  async #outweigh(field: string, count: number, version = 1): Promise<void> {
    const { id, weight, mapped } = this.#control(field);
    await this.#store.write(async (ctx) => {
      for (let inc = -1; inc >= -count; inc -= 1)
        await ctx.db.insert("chunkMaps", {
          field,
          inc,
          version,
          map: new Uint8Array(weight + OVER).buffer,
        });
      await ctx.db.patch("chunkHeads", id, {
        mapped: { weight: mapped + count * (weight + OVER), least: -count },
      });
    });
  }

  /** The held text `field` left with no kept fold, as a re-key leaves a field none followed. */
  async #unkept(field: string): Promise<void> {
    const { id } = this.#control(field);
    await this.#store.write(async (ctx) => {
      await ctx.db.patch("chunkHeads", id, { folds: undefined });
    });
  }

  /** The device's admission row and its bytes as a document. */
  #admission(): { row: Doc; bytes: number } {
    const row = this.#store.docs("admissions").find((each) => each.writer === WRITER);
    if (row === undefined) return this.#fail("threw", "the writer has no admission row");
    const { _id, _creationTime, ...held } = row;
    return { row, bytes: DocumentSize.measure(held, LIMITS.longestId) };
  }

  /** A `denied` record pushed, its receipt holding `data` characters. */
  async #denied(key: string, data: number): Promise<Sent> {
    this.#counter += 1;
    const args = { data: "d".repeat(data) };
    const sent = this.#sent(
      "denied",
      args,
      this.#counter,
      key,
      true,
      [],
      undefined,
      () => undefined,
    );
    await this.#push([sent]);
    return sent;
  }

  /** A row the device inserted, settled: its key and its hosted id. */
  async #inserted(): Promise<{ key: string; id: string }> {
    const key = this.#key();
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
    return { key, id };
  }

  /** {@link #inserted}, its held `body` grown to {@link GROWN} characters, settled: its key, its
   * hosted id and the body a view of it renders. */
  async #grown(): Promise<{ key: string; id: string; viewed: string }> {
    const { key, id } = await this.#inserted();
    await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
    await this.#settle();
    const viewed = await this.#view(key, "body", new Map(), new Map());
    return { key, id, viewed: valueText(await viewed.field.render()) };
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
   * viewed as the deployment settled it, and setting its plain `label` where one is given. */
  async #jot(
    key: string,
    written: readonly string[],
    typing: string,
    label?: string,
    name: "jot" | "relayed" = "jot",
  ): Promise<Sent> {
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", `the device holds no id for ${key}`);
    this.#counter += 1;
    const counter = this.#counter;
    const values: Record<string, string> = {};
    const held: HeldSent[] = [];
    for (const field of written) {
      const kind = [...this.#app.kinds.keys()].find((each) => each === field);
      if (kind === undefined) this.#fail("threw", `jot names no held text ${field}`);
      const viewed = await this.#view(key, kind, new Map(), new Map());
      const value = `${valueText(await viewed.field.render())}${typing}`;
      values[field] = value;
      held.push({ ...(await this.#held(viewed, kind, value, counter)), argument: field });
    }
    const args = { id, ...values, ...(label === undefined ? {} : { label }) };
    return this.#sent(name, args, counter, key, false, held, undefined, (model) => {
      const row = model.get(key);
      if (row !== undefined) model.set(key, { ...row, ...values });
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
        `debug before settle: ids ${JSON.stringify([...this.#ids])}; ${["chunkHeads", "chunkBodies", "_scheduled_functions"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; rows ${JSON.stringify(this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc.key, doc.body]))}; jobs ${JSON.stringify([...this.#store.docs("_scheduled_functions")].filter((job) => Reflect.get(Object(job.state), "kind") === "pending").map((job) => job.name))}`,
      );
    const { runs, failed } = await this.#registry.drain(most);
    this.#cost();
    if (runs > 0) this.#say(`settled in ${runs} job(s)`);
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug after settle: ${["chunkHeads", "chunkBodies"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; ran ${JSON.stringify([...this.#registry.ran])}; rows ${JSON.stringify(this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc.key, doc.items, doc.nodes, doc.embedded]))}`,
      );
    if (failed.length > 0) this.#fail("threw", `a scheduled job failed: ${failed.join("; ")}`);
    this.#settled = true;
    this.#unfolded.clear();
    this.#hold();
    return runs;
  }

  /** {@link principles.NoLoss}: every row as plain Convex's run of the applied records leaves it. */
  #hold(): void {
    const stored = new Map<string, Record<string, unknown>>();
    for (const doc of this.#store.docs(this.#store.scoped(App.TABLE)))
      stored.set(String(doc.key), doc);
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

  /** docs/spec/fields/log.yaml, Unstarted: a push answering a field unstarted with the digest of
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
            valueText(await viewed.field.render()),
            Number(record.args.pos),
            valueText(record.args.text ?? ""),
          );
        held.push(await this.#held(viewed, field, retyped, record.counter, value === undefined));
      }
      out.push({ ...record, held });
    }
    return out;
  }

  /** A push of `records`, one record a call (docs/spec/sync/push.yaml, Batch) in order, as the
   * device sends them: the records
   * after one whose answer named a field unstarted keyed again onto its row's value. How many their
   * answers cover, and each field answered unstarted, with the digest of what its row holds. */
  async #push(
    queued: readonly Sent[],
    replica = REPLICA,
    at?: number,
  ): Promise<{ answered: number; unstarted: Map<string, string> }> {
    const unstarted = new Map<string, string>();
    let left = [...queued];
    let when = at;
    for (let record = left[0]; record !== undefined; record = left[0]) {
      const one = await this.#send(record, replica, when);
      when = undefined;
      for (const [field, row] of one) unstarted.set(field, row);
      left = await this.#rekey(left.slice(1), one);
    }
    return { answered: queued.length, unstarted };
  }

  /** docs/spec/mutations/replay.yaml, Transport: `request` as the device sends it, its record to
   * the module's transport, answered as the device hears it: a failed call's answer
   * (sync/push.yaml, Answered), a refused record's from its stub (Resent) and a filed one's from
   * its ask (mutations/admission.yaml, Asked). */
  async #pushed(
    request: {
      readonly records: readonly Readonly<Record<string, unknown>>[];
      readonly held?: unknown;
      readonly [field: string]: unknown;
    },
    at?: number,
  ): Promise<unknown> {
    const [sent] = request.records;
    if (sent === undefined) return await this.#registry.mutation(App.PUSH, { request }, at);
    try {
      return await this.#registry.mutation(App.RUN, { request }, at);
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const { embeddedAnswered, embeddedFailed } = record(error.data) ?? {};
      const { n, c, k, m, s, t, z } = sent;
      if (embeddedFailed !== undefined) {
        const stub = { a: {}, n, c, k, m, s, t, z, x: { error: Registry.value(embeddedFailed) } };
        return await this.#registry.mutation(
          App.PUSH,
          { request: { ...request, records: [stub] } },
          at,
        );
      }
      if (embeddedAnswered === undefined) throw error;
      const [answer] = valueItems(valueField(Registry.value(embeddedAnswered), "answers"));
      if (valueText(valueField(answer ?? null, "outcome")) !== "filed") return embeddedAnswered;
      const { held: _held, records: _records, ...rest } = request;
      return await this.#registry.mutation(
        App.PUSH,
        { request: { ...rest, records: [], asked: [{ counter: c, seed: s }] } },
        at,
      );
    }
  }

  /** One push call carrying `record`: each field its answer named unstarted, with the digest of what its row holds. */
  async #send(
    record: Sent,
    replica: string,
    at: number | undefined,
    whole = false,
  ): Promise<Map<string, string>> {
    const read = this.#read(record);
    const held = record.held.length > 0 || read.unfolded;
    const writer = Hex.encode(Writer.replica(replica).bytes);
    const inserts = record.local === undefined ? [] : [record.local];
    const request = {
      kind: "push",
      contract: CURRENT_WIRE_CONTRACT_ID,
      replicaId: replica,
      partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      ...(this.#acked >= 0 && replica === REPLICA ? { acked: this.#acked } : {}),
      ...(this.#epoch === undefined ? {} : { epoch: this.#epoch }),
      ...(held ? { held: { writer, members: [], whole } } : {}),
      records: [
        {
          n: `notes:${record.name}`,
          a: record.args,
          c: record.counter,
          k: record.clock ?? record.counter,
          s: "0".repeat(32),
          t: EPOCH + record.counter,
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
          ...(record.claims === undefined ? {} : { z: record.claims }),
          ...(record.files === undefined ? {} : { f: record.files }),
          ...(record.prepared === undefined ? {} : { v: true }),
          ...(read.q === undefined ? {} : { q: read.q }),
        },
      ],
    };
    const pushed = await this.#pushed(request, at).then(
      (answer) => ({ answer }),
      (error: unknown) => {
        if (!whole && Push.unread(error)) return { unread: true as const };
        throw error;
      },
    );
    if ("unread" in pushed) return await this.#send(record, replica, at, true);
    const { answer } = pushed;
    this.#cost([record]);
    const answers = valueItems(valueField(Registry.value(answer), "answers"));
    const [each] = answers;
    if (each === undefined || answers.length !== 1)
      this.#fail("threw", `a push of one record answered ${answers.length}`);
    this.#judge(record, each, replica);
    const unstarted = new Map<string, string>();
    for (const landed of Paged.decode(
      valueItems(valueField(Registry.value(answer), "chunks") ?? []).map((page) =>
        valueItems(page),
      ),
    )) {
      const chunks = valueField(landed, "chunks");
      if (valueField(chunks, "kind") === "unstarted")
        unstarted.set(
          valueText(valueField(landed, "field")),
          valueText(valueField(valueField(chunks, "row") ?? null, "digest")),
        );
    }
    return unstarted;
  }

  /** docs/spec/fields/log.yaml, Reads: the rows of `notes` its device's run read, past the row it
   * inserts, by hosted id, as `crates/remote` sends them (`q`): its own row, and every row a `count`
   * query before or after its write reads. A row a record of the call inserted, which no answer
   * named yet, goes unsent, a superset elsewhere: a row sent it did not read is handed unread.
   * `unfolded`: one of those rows holds a held field the record does not write that the device
   * holds a record of no fold folded, so its call carries `held` as the device's does
   * (`crates/remote`, `Member::Empty`). */
  #read(record: Sent): { readonly q?: string; readonly unfolded: boolean } {
    if (
      record.name === "insert" ||
      record.name === "born" ||
      record.name === "put" ||
      record.name === "twin" ||
      record.name === "jot" ||
      record.name === "strict" ||
      record.name === "doubled" ||
      record.name === "barred" ||
      record.name === "memoing" ||
      record.name === "span" ||
      record.name === "tag" ||
      record.name === "drained" ||
      record.name === "label" ||
      record.name === "relabel" ||
      record.name === "parent" ||
      record.name === "pin" ||
      record.name === "lay"
    )
      return { unfolded: false };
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
    const unfolded = rows.some(({ key, rowId }) =>
      [...(this.#unfolded.get(key) ?? [])].some(
        (name) => !record.held.some((each) => each.rowId === rowId && each.name === name),
      ),
    );
    return { ...(rows.length === 0 ? {} : { q: Packed.encode(rows) }), unfolded };
  }

  /** A record's answer: the outcome its draw expects, the model moved where it applied. */
  #judge(record: Sent, answer: Value, replica = REPLICA): void {
    const outcome = valueText(valueField(answer, "outcome"));
    const code = valueText(valueField(valueField(answer, "error") ?? null, "code"));
    this.#outcomes[outcome] = (this.#outcomes[outcome] ?? 0) + 1;
    const refusal = valueText(valueField(valueField(answer, "error") ?? null, "refusal"));
    this.#answers.set(
      record.counter,
      [outcome, code, refusal].filter((each) => each !== "").join(" "),
    );
    if (outcome !== "stale") this.#acked = Math.max(this.#acked, record.counter);
    this.#say(
      `#${record.counter} ${record.name} ${record.key} ${JSON.stringify(record.args, int64s).slice(0, 80)}: ${outcome}${code === "" ? "" : ` ${code}`}`,
    );
    if (code.includes("INVARIANT"))
      this.#fail("invariant", `record #${record.counter} answered ${code}`);
    if (record.asked === true) return;
    this.#verdicts.set(
      record.counter,
      Paged.decode(
        valueItems(valueField(answer, "held") ?? []).map((page) => valueItems(page)),
      ).map((held) => valueText(valueField(held, "verdict"))),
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
        `record #${record.counter} (${record.name} ${record.key}) answered ${outcome} ${code}: ${JSON.stringify(valueField(answer, "error") ?? null).slice(0, 300)}`,
      );
    record.apply(this.#model);
    this.#applied.add(record.counter);
    for (const each of replica === REPLICA ? record.held : []) {
      const fields = this.#unfolded.get(record.key) ?? new Set<string>();
      fields.add(each.name);
      this.#unfolded.set(record.key, fields);
    }
    if (record.local !== undefined) {
      const inserts = valueField(valueField(answer, "effects") ?? null, "inserts");
      const id = Paged.decode(valueItems(inserts).map((page) => valueItems(page)))[0];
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
    return Replay.#minted(table, REPLICA, this.#counter + 1);
  }

  /** docs/spec/fields/ids.yaml, Prefix: an id `replica` mints, under its writer's prefix. */
  static #minted(table: string, replica: string, low: number, high = 0): string {
    const bits = new Uint8Array(16);
    bits.set(Hex.decode(Writer.replica(replica).prefix) ?? []);
    new DataView(bits.buffer).setUint32(8, high);
    new DataView(bits.buffer).setUint32(12, low);
    return Minted.text(table, bits);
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
    // A field holding a head is the deployment's only once settled; one holding none is its row
    // (docs/spec/fields/log.yaml, Born).
    const documented = async (): Promise<boolean> =>
      local === undefined &&
      (await this.#store.read(
        this.#store.now,
        async (ctx) =>
          await Field.open(queried(ctx), ref, kind, {
            kind: "value",
            value: this.#rowValue(key, field),
          }),
      )) !== undefined;
    if (!this.#settled && (await documented())) await this.#settle();
    // A row the device inserted holds the items its insert's commit named (docs/spec/fields/
    // merge.yaml, Assigned), which its records key on.
    const seed: Value =
      local !== undefined
        ? await Field.named(kind, born.get(key)?.values[field] ?? blank(field))
        : this.#rowValue(key, field);
    const viewed = await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored =
        local === undefined
          ? await Field.open(reads, ref, kind, { kind: "value", value: seed })
          : undefined;
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.TABLE, rowId, name: field }, kind, seed),
          kind,
          seed,
        );
      await opened.adopted(seed);
      await opened.lay();
      await opened.all();
      const last = (await reads.head(ref))?.last;
      const own =
        (last?.writer === writer ? last : await reads.name(ref, writer))?.index ?? PENDING;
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
        `debug view ${key}.${field} (${ref.slice(-12)}): ${viewed.stored ? `stored at ${JSON.stringify(viewed.field.control.version)}` : `seeded ${JSON.stringify(seed, int64s)}`}, renders ${JSON.stringify(await viewed.field.render(), int64s)}`,
      );
    return viewed;
  }

  #rowValue(key: string, field: Viewable): Value {
    const doc = this.#store.docs(this.#store.scoped(App.TABLE)).find((each) => each.key === key);
    if (doc === undefined) this.#fail("threw", `the deployment holds no row ${key}`);
    return Registry.value(doc[field] ?? blank(field));
  }

  #kind(field: Viewable): Kind {
    const kind = this.#app.kinds.get(field);
    if (kind === undefined) throw new EmbeddedInvariantError(`oracle replay: no kind ${field}`);
    return kind;
  }

  /** The grant the deployment's page of `viewed`'s row would have handed the pushing device
   * (docs/spec/fields/log.yaml, Entrusted; fields/disclosure.yaml, Capability). */
  async #granted(viewed: Viewed, name: string): Promise<{ cap: string; upTo: bigint }> {
    const seen = await viewed.field.render();
    return await this.#store.read(this.#store.now, async (ctx) => {
      const secret: Secret | undefined = await Reflect.apply(Secret.find, undefined, [ctx.db]);
      if (secret === undefined) this.#fail("threw", "the deployment holds no secret to grant by");
      const upTo = BigInt(this.#store.now);
      const row = { table: viewed.table, rowId: viewed.rowId, name };
      return { cap: new Capabilities(secret).cap(undefined, row, upTo, digest(seen)), upTo };
    });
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
    const granted = bare ? {} : await this.#granted(viewed, field);
    const pair = viewed.stored
      ? { control: opened.control.version }
      : { seed: digest(viewed.seed) };
    const minted = Field.spell(opened.diff(value, Author.device(own), tie, this.#offs), own);
    const ops: Edited[] = Addressed.decode(Addressed.encode(minted, tie), tie);
    await this.#store.read(this.#store.now, async () => {
      await opened.write([{ edits: ops, own, judge: "bytes" }]);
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
      ...granted,
      pair,
      ...(equalValues(value, emptyValue(opened.kind) ?? null) ? { emptied: true as const } : {}),
    };
  }
}
