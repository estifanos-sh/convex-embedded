/**
 * `walker checkread`: a push's `S` read on its check's stale snapshot ({@link Snapshot}, the
 * component's `Check`, `Head` and `Hosting` over the in-memory store), each case a call whose
 * write reaches a document the check never read: a correction the handler's write moves into a
 * chunk the record's ops do not reach, and a record after it whose ops reach that chunk. Each
 * prints its verdicts, or the error its read threw; `S` must read past the check's snapshot at
 * its control's version, or roll the call back unread, never answer a document it never read as
 * absent.
 */
import type { Value } from "convex/values";

import type { Behind, Snapshot } from "../../../../docs/spec/fields/log.yaml";
import { Addressed } from "../../src/component/chunked/addressed";
import { Check } from "../../src/component/chunked/check";
import { Field, PENDING } from "../../src/component/chunked/field";
import { Folding } from "../../src/component/chunked/fold";
import { type Further, FurtherReads } from "../../src/component/chunked/further";
import { Head } from "../../src/component/chunked/head";
import { Hosting } from "../../src/component/chunked/hosted";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Records, writerTie } from "../../src/component/chunked/records";
import { ConvexStore } from "../../src/component/chunked/store";
import { digest } from "../../src/component/chunked/version";
import { Author } from "../../src/sequence/chunk/key";
import { Values } from "../../src/sequence/values";
import type { Edited } from "../../src/sequence/chunk/fold";
import type { Kind } from "../../src/sequence/schema";
import { Store } from "./store";

const DEVICE = "d0".repeat(16);
const SEEDER = "5e".repeat(16);
const PLACE = { table: "notes", rowId: "notes:1", name: "body" };

interface Case {
  readonly name: string;
  readonly kind: Kind;
  /** The row's value the field starts from. */
  readonly seed: Value;
  /** The device's two records' values, each from the one before. */
  readonly edits: readonly ((value: Value) => Value)[];
  /** What the handler of each record writes from `render(S + ops)`. */
  readonly written: readonly ((value: Value) => Value)[];
}

const items = (n: number): Value[] => Array.from({ length: n }, (_, at) => `item ${at}`);

const list = (value: Value): Value[] => (Array.isArray(value) ? value : []);

const object = (value: Value): Record<string, Value> => {
  const out: Record<string, Value> = {};
  for (const [key, held] of Object.entries(Values.object(value) ?? {}))
    if (held !== undefined) out[key] = held;
  return out;
};

/** `value`'s item at `at` (from the end when negative) with `n` set. */
const numbered = (value: Value, at: number, n: number): Value[] => {
  const held = list(value);
  const index = at < 0 ? held.length + at : at;
  return held.map((item, i) => (i === index ? { ...object(item), n } : item));
};

const text = (value: Value | undefined): string => (typeof value === "string" ? value : "");

const tags = (value: Value): Value[] => list(object(value).tags ?? []);

const CASES: readonly Case[] = [
  {
    name: "values",
    kind: { kind: "list", item: { kind: "value" } },
    seed: items(3000),
    edits: [(value) => ["first", ...list(value)], (value) => [...list(value).slice(0, -2), "end"]],
    written: [(value) => [...list(value).slice(0, -1), "last"], (value) => value],
  },
  {
    name: "text",
    kind: { kind: "text" },
    seed: "abcdefghij".repeat(6000),
    edits: [(value) => `x${text(value)}`, (value) => `${text(value).slice(0, -3)}yz`],
    written: [(value) => `${text(value).slice(0, -1)}!`, (value) => value],
  },
  {
    name: "rich",
    kind: { kind: "rich" },
    seed: { marks: [], text: "abcdefghij".repeat(6000) },
    edits: [
      (value) => ({ ...object(value), text: `x${text(object(value).text)}` }),
      (value) => ({ ...object(value), text: `${text(object(value).text).slice(0, -3)}yz` }),
    ],
    written: [
      (value) => {
        const held = text(object(value).text);
        return {
          marks: [{ from: held.length - 4, key: "bold", to: held.length, value: true }],
          text: held,
        };
      },
      (value) => value,
    ],
  },
  {
    name: "objects",
    kind: { kind: "list", item: { kind: "map", fields: [] } },
    seed: Array.from({ length: 3000 }, (_, at) => ({ n: at })),
    edits: [(value) => numbered(value, 0, -1), (value) => numbered(value, -2, -2)],
    written: [(value) => numbered(value, -1, -3), (value) => value],
  },
  {
    name: "tree",
    kind: { kind: "tree", item: { kind: "map", fields: [] } },
    seed: Array.from({ length: 3000 }, (_, at) => ({ n: at })),
    edits: [(value) => numbered(value, 0, -1), (value) => numbered(value, -2, -2)],
    written: [(value) => numbered(value, -1, -3), (value) => value],
  },
  {
    name: "keyed",
    kind: {
      kind: "map",
      fields: [
        ["tags", { kind: "set" }],
        ["title", { kind: "text" }],
      ],
    },
    seed: { tags: items(3000), title: "t" },
    edits: [
      (value) => ({ ...object(value), tags: [...tags(value), "aaa"] }),
      (value) => ({ ...object(value), tags: tags(value).filter((tag) => tag !== "item 2998") }),
    ],
    written: [
      (value) => ({ ...object(value), tags: tags(value).filter((tag) => tag !== "item 2999") }),
      (value) => value,
    ],
  },
];

const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

/** A walker store's transaction as the context the component's readers take, its one nested
 * query a fold's stale lows, none past 0. */
const queried = (ctx: { db: unknown; meta: unknown }): unknown => ({
  ...ctx,
  runQuery: async (_: unknown, args: { writers: string[] }) => args.writers.map(() => 0),
});

const reads = (ctx: { db: unknown; meta: unknown }): ConvexReads =>
  Reflect.construct(ConvexReads, [queried(ctx)]);

const writes = (ctx: { db: unknown; meta: unknown }): ConvexStore =>
  Reflect.construct(ConvexStore, [queried(ctx)]);

/** The field started from `seed` by a fold, and its value as the fold rendered it. */
const started = async (store: Store, field: string, kind: Kind, seed: Value): Promise<Value> => {
  await store.run(async (ctx) => {
    await new Log(writes(ctx)).write({
      writer: SEEDER,
      rows: [
        {
          field,
          rowId: PLACE.rowId,
          records: buffer(new Records([]).encode(SEEDER)),
          last: 0,
          wake: "w",
        },
      ],
      forget: [],
    });
  });
  const folded = await store.run(
    async (ctx) =>
      await new Folding(writes(ctx)).run({
        field,
        ...PLACE,
        kind,
        value: seed,
        rest: 0,
      }),
  );
  return folded.kind === "folded" ? folded.value : seed;
};

/** The device's record taking `S` to `next`, minted over every document, as its row spells it. */
const record = async (
  store: Store,
  field: string,
  kind: Kind,
  value: Value,
  ops: readonly Edited[][],
  next: Value,
): Promise<Edited[]> =>
  await store.run(async (ctx) => {
    const opened = await Field.open(reads(ctx), field, kind);
    if (opened === undefined) throw new TypeError("checkread: an unstarted field");
    await opened.adopted(value);
    for (const each of ops) await opened.apply(each, PENDING, await opened.judge(each, PENDING));
    await opened.all();
    const tie = writerTie(DEVICE);
    const minted = Field.spell(
      opened.diff(next, Author.device(PENDING), tie, { next: 0 }),
      PENDING,
    );
    return Addressed.decode(Addressed.encode(minted, tie), tie);
  });

const run = async (each: Case): Promise<string> => {
  const store = new Store();
  const field = `checkread:${each.name}`;
  const start = await started(store, field, each.kind, each.seed);
  const ops: Edited[][] = [];
  let value = start;
  for (const edit of each.edits) {
    const next = edit(value);
    ops.push(await record(store, field, each.kind, start, ops, next));
    value = next;
  }
  const tie = writerTie(DEVICE);
  const asked = {
    field,
    kind: each.kind,
    writer: DEVICE,
    digest: digest(start),
    ops: ops.map((edits) => buffer(Addressed.encode(edits, tie))),
  };
  const snap = await store.run(async (ctx) => await new Check(reads(ctx)).read(asked));
  const past = { calls: 0, documents: 0 };
  const further: Further = {
    bodies: async (named, incs, version) => {
      past.calls += 1;
      past.documents += incs.length;
      return await store.run(
        async (ctx) => await new FurtherReads(reads(ctx)).bodies(named, incs, version),
      );
    },
  };
  const verdicts: string[] = [];
  try {
    const head = await Head.open(snap, asked, each.kind, start, further);
    for (const [at, edits] of ops.entries()) {
      const write = each.written[at] ?? ((held: Value) => held);
      const verdict = await head.verdict(at + 1, edits, write);
      verdicts.push(verdict.kind === "refused" ? `refused ${verdict.code}` : verdict.kind);
    }
  } catch (error) {
    verdicts.push(`threw ${error instanceof Error ? error.message : JSON.stringify(error)}`);
  }
  const stored = store.table("chunkBodies").size;
  return `checkread ${each.name}: ${verdicts.join(", ")}; the check read ${snap.bodies.length} of ${stored} documents, ${snap.asked.length} reads by key (${snap.asked.join("").length} chars); further ${past.documents} in ${past.calls} calls`;
};

/** {@link Snapshot}: a hosted run's `S` over its stale read, the row's value moved by a plain
 * write, then a hosted write at its end. */
const hosted = async (): Promise<string> => {
  const store = new Store();
  const field = "checkread:hosted";
  const kind: Kind = { kind: "list", item: { kind: "value" } };
  const seed = items(3000);
  const value = ["outside", ...list(await started(store, field, kind, seed))];
  const written = [...value.slice(0, -1), "hosted"];
  try {
    const snap = await store.run(async (ctx) => await Hosting.read(reads(ctx), field, kind, value));
    const row = await store.run(
      async (ctx) =>
        await new Hosting(writes(ctx)).write({ field, ...PLACE, kind, value, written }, snap),
    );
    return `checkread hosted: ${row === null ? "no row" : "row"}`;
  } catch (error) {
    return `checkread hosted: threw ${error instanceof Error ? error.message : JSON.stringify(error)}`;
  }
};

/** {@link Behind}: a call keyed against the field a fold started from a value a plain write left,
 * checked on a snapshot from before both, where the field is unstarted at the value before: its
 * ops name the start's adoption at an index the seed of that value gives its own adoption, which
 * the push's `Head` refuses `EMBEDDED_INVARIANT` there, so the check answers `behind` for a call
 * naming a started field's control, and the push reads `S` again in its transaction. */
const unstarted = async (): Promise<string> => {
  const field = "checkread:unstarted";
  const kind: Kind = { kind: "list", item: { kind: "value" } };
  const seed = items(5);
  const before = new Store();
  const after = new Store();
  const start = await started(after, field, kind, ["outside", ...seed]);
  const next = [...list(start).slice(0, 2), "device", ...list(start).slice(2)];
  const ops = await record(after, field, kind, start, [], next);
  const tie = writerTie(DEVICE);
  const asked = {
    field,
    kind,
    writer: DEVICE,
    digest: digest(seed),
    ops: [buffer(Addressed.encode(ops, tie))],
    started: true,
  };
  try {
    const snap = await before.run(async (ctx) => await new Check(reads(ctx)).read(asked));
    if (snap.behind === true) return "checkread unstarted: behind";
    const head = await Head.open(snap, asked, kind, seed);
    let shown: Value = null;
    const verdict = await head.verdict(1, ops, (held) => {
      shown = held;
      return held;
    });
    return `checkread unstarted: trusted, ${verdict.kind === "refused" ? `refused ${verdict.code}` : `${verdict.kind}, render(S + ops) ${JSON.stringify(shown)} for ${JSON.stringify(next)}`}`;
  } catch (error) {
    return `checkread unstarted: threw ${error instanceof Error ? error.message : JSON.stringify(error)}`;
  }
};

export class CheckRead {
  static async run(this: void): Promise<boolean> {
    let threw = false;
    for (const line of [
      ...(await Promise.all(CASES.map(run))),
      await hosted(),
      await unstarted(),
    ]) {
      process.stdout.write(`${line}\n`);
      if (line.includes("threw") || line.includes("trusted")) threw = true;
    }
    return !threw;
  }
}
