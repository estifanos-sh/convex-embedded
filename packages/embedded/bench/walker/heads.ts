/**
 * `walker heads`: what a holding push reads and writes of `chunkHeads` ({@link Holding}), each
 * push one call of one record from a writer of its own, over the component's `Check`, `Log` and
 * `hold` on the in-memory store: the documents of `chunkHeads` its stale check reads, and those
 * its transaction reads and writes, per push and over the run.
 */
import type { Value } from "convex/values";

import type { Holding } from "../../../../docs/spec/fields/log.yaml";
import { Addressed } from "../../src/component/chunked/addressed";
import { Check } from "../../src/component/chunked/check";
import { Field, PENDING } from "../../src/component/chunked/field";
import { Folding } from "../../src/component/chunked/fold";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Records, writerTie } from "../../src/component/chunked/records";
import { ConvexStore } from "../../src/component/chunked/store";
import { digest } from "../../src/component/chunked/version";
import { hold } from "../../src/component/chunks";
import { Capabilities } from "../../src/component/sequenced/capabilities";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Author } from "../../src/sequence/chunk/key";
import type { Kind } from "../../src/sequence/schema";
import { Store } from "./store";

const SEEDER = "5e".repeat(16);
const PLACE = { table: "kinds", rowId: "kinds:1", name: "field" };
const PUSHES = 6;
const UP_TO = 1n << 40n;
const HEADS = "chunkHeads";

interface Case {
  readonly name: string;
  readonly kind: Kind;
  readonly seed: Value;
  /** Push `at`'s record's value from the one before it. */
  readonly edit: (value: Value, at: number) => Value;
}

const list = (value: Value): Value[] => (Array.isArray(value) ? value : []);
const text = (value: Value): string => (typeof value === "string" ? value : "");

const CASES: readonly Case[] = [
  { name: "text", kind: { kind: "text" }, seed: "", edit: (value, at) => `${text(value)}${at}` },
  {
    name: "list",
    kind: { kind: "list", item: { kind: "value" } },
    seed: [],
    edit: (value, at) => [...list(value), `item ${at}`],
  },
  {
    name: "set",
    kind: { kind: "set" },
    seed: [],
    edit: (value, at) => [...list(value), `tag ${at}`],
  },
];

const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;

interface Counts {
  read: number;
  written: number;
}

/** A walker store's transaction as a component mutation's context: its one nested query a fold's
 * stale lows, none past 0, and each insert, patch and delete of `chunkHeads` counted. */
const context = (ctx: { db: Store["db"]; meta: unknown }, counts: Counts): unknown => {
  const db = {
    ...ctx.db,
    insert: async (table: string, value: Record<string, unknown>) => {
      if (table === HEADS) counts.written += 1;
      return await ctx.db.insert(table, value);
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      if (table === HEADS) counts.written += 1;
      await ctx.db.patch(table, id, value);
    },
    delete: async (table: string, id: string) => {
      if (table === HEADS) counts.written += 1;
      await ctx.db.delete(table, id);
    },
  };
  return {
    ...ctx,
    db,
    runQuery: async (_: unknown, args: { writers: string[] }) => args.writers.map(() => 0),
  };
};

/** Runs `body` as one transaction, counting the `chunkHeads` documents it reads and writes. */
const counted = async <T>(
  store: Store,
  body: (ctx: unknown) => Promise<T>,
): Promise<{ out: T; counts: Counts }> => {
  const counts = { read: 0, written: 0 };
  const before = store.counted.read.get(HEADS) ?? 0;
  const out = await store.run(async (ctx) => await body(context(ctx, counts)));
  counts.read = (store.counted.read.get(HEADS) ?? 0) - before;
  return { out, counts };
};

const reads = (ctx: unknown): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
const writes = (ctx: unknown): ConvexStore => Reflect.construct(ConvexStore, [ctx]);

const handle = async (ctx: unknown, args: unknown): Promise<unknown> =>
  await Reflect.apply(Reflect.get(Object(hold), "_handler"), hold, [ctx, args]);

const run = async (each: Case): Promise<string> => {
  const store = new Store();
  const field = `heads:${each.name}`;
  const secret = new Uint8Array(32).fill(7);
  await store.run(async (ctx) => {
    await ctx.db.insert("contracts", { wire: CURRENT_WIRE_CONTRACT_ID, resetting: false });
    await ctx.db.insert("keys", { secret: buffer(secret) });
  });
  const cap = new Capabilities(secret).cap(undefined, field, UP_TO);
  await counted(store, async (ctx) => {
    await new Log(writes(ctx)).write({
      writer: SEEDER,
      rows: [
        {
          field,
          rowId: PLACE.rowId,
          records: buffer(new Records([{ counter: 1, ops: [] }]).encode(SEEDER)),
          last: 1,
          wake: "w",
        },
      ],
      forget: [],
    });
  });
  const started = await counted(
    store,
    async (ctx) =>
      await new Folding(writes(ctx)).run({
        field,
        ...PLACE,
        kind: each.kind,
        value: each.seed,
        rest: 0,
      }),
  );
  let value = started.out.kind === "folded" ? started.out.value : each.seed;
  const total = { check: 0, read: 0, written: 0, shown: 0 };
  const per: string[] = [];
  for (let at = 0; at < PUSHES; at++) {
    const writer = (at + 16).toString(16).repeat(32).slice(0, 32);
    const tie = writerTie(writer);
    const next = each.edit(value, at);
    const edits = await store.run(async (ctx) => {
      const opened = await Field.open(
        reads(context(ctx, { read: 0, written: 0 })),
        field,
        each.kind,
      );
      if (opened === undefined) throw new TypeError("heads: an unstarted field");
      await opened.adopted(value);
      await opened.all();
      const minted = Field.spell(
        opened.diff(next, Author.device(PENDING), tie, { next: 0 }),
        PENDING,
      );
      return Addressed.decode(Addressed.encode(minted, tie), tie);
    });
    const ops = buffer(Addressed.encode(edits, tie));
    const check = await counted(
      store,
      async (ctx) =>
        await new Check(reads(ctx)).read({
          field,
          kind: each.kind,
          writer,
          digest: digest(value),
          ops: [ops],
        }),
    );
    const push = await counted(store, async (ctx) => {
      const [own] = await new Log(writes(ctx)).write({
        writer,
        rows: [
          {
            field,
            rowId: PLACE.rowId,
            records: buffer(new Records([{ counter: 1, ops: edits }]).encode(writer)),
            last: 1,
            wake: "w",
          },
        ],
        forget: [],
      });
      return await handle(ctx, {
        fields: [
          {
            field,
            ...PLACE,
            kind: each.kind,
            // The row as the control renders it: the hold folds the call's own row onto it.
            value,
            rest: 0,
            own: [own],
            answer: { writer, members: [], upTo: UP_TO, cap },
          },
        ],
      });
    });
    const answered = Array.isArray(push.out) ? push.out[0] : undefined;
    const shown = Reflect.get(Object(answered), "chunks") !== undefined;
    total.check += check.counts.read;
    total.read += push.counts.read;
    total.written += push.counts.written;
    if (shown) total.shown += 1;
    per.push(`${check.counts.read}/${push.counts.read}/${push.counts.written}`);
    value = next;
  }
  return `heads ${each.name}: ${PUSHES} pushes, chunkHeads per push check/read/written ${per.join(" ")}; total check ${total.check}, read ${total.read}, written ${total.written}, answered ${total.shown}`;
};

/** {@link Holding}'s `chunkHeads` reads and writes, a line a kind. */
export class HeadsCost {
  static async run(this: void): Promise<boolean> {
    let threw = false;
    for (const each of CASES) {
      const line = await run(each).catch(
        (error: unknown) =>
          `heads ${each.name}: threw ${error instanceof Error ? error.message : JSON.stringify(error)}`,
      );
      process.stdout.write(`${line}\n`);
      if (line.includes("threw")) threw = true;
    }
    return !threw;
  }
}
