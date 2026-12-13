/**
 * {@link Seated}: a shared run (`Runs.run`) of `records` records of a replicated mutation over `F`
 * rows whose held text an earlier record of the call wrote (`b`) past what each row holds (`a`),
 * over a counted model of the run's transaction. Each record calls a nested mutation, `stamp`,
 * which reads one row's text and writes what it read to a plain column. A nested call reads what
 * its caller would, every row holds its own text again once the run ends, and the run seats each
 * row and stores it back once however many of its records call: the patches of the text are
 * counted at `n` and `10n` records, `F` fixed.
 */
import { componentsGeneric, makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Declared } from "../../src/server/declared";
import { Mutation } from "../../src/server/mutation";
import { Replays } from "../../src/server/replays";
import { Runs } from "../../src/server/runs";
import type { Step, Stepped } from "../../src/server/batch";
import { carried, stepOf } from "./steps";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

const NUMBER = 10_003;
const NAME = "notes:peek";
const ROWS = 2;

type Row = Record<string, unknown>;

export class StoodCost {
  static async run(records: number): Promise<{
    read: number;
    held: number;
    patches: number;
    seats: number;
  }> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({ notes: replicatedTable({ body: e.text(), spent: v.any() }) }),
      ),
      manifest: {
        notes: { stamp: { kind: "mutation", placement: "replicated", visibility: "internal" } },
      },
    });
    const ids = Array.from({ length: ROWS }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(0, at + 1);
      return TableNumber.encode(NUMBER, bits);
    });
    const stored = new Map<string, Row>(
      ids.map((id) => [id, { _id: id, _creationTime: 1, body: "a", spent: null }]),
    );
    const row = (id: string): Row => {
      const held = stored.get(id);
      if (held === undefined) throw new EmbeddedInvariantError("stood: a row no note's");
      return held;
    };
    const reads: unknown[] = [];
    const caller = new Mutation(
      installation,
      async (ctx, { at }) => {
        const id = ids[typeof at === "number" ? at % ROWS : 0] ?? "";
        const held = ctx.db.normalizeId("notes", id);
        if (held === null) throw new EmbeddedInvariantError("stood: an id no note's");
        await ctx.runMutation(makeFunctionReference<"mutation">("notes:stamp"), { id: held });
        return null;
      },
      new Declared({ at: v.number() }, undefined),
    );
    const callee = new Mutation(
      installation,
      async (ctx, { id }) => {
        const note = typeof id === "string" ? ctx.db.normalizeId("notes", id) : null;
        const held = note === null ? null : await ctx.db.get("notes", note);
        if (note === null || held === null) return null;
        reads.push(held.body);
        await ctx.db.patch("notes", note, { spent: held.body });
        return null;
      },
      new Declared({}, undefined),
    );
    const transport: unknown = Reflect.get(
      Object(new Replays(callee, false).registered()),
      "_handler",
    );
    if (typeof transport !== "function")
      throw new EmbeddedInvariantError("stood: a transport without its handler");
    let patches = 0;
    let seats = 0;
    const ctx = {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async (...args: string[]) => ({ ...row(args[args.length - 1] ?? "") }),
        patch: async (...args: unknown[]) => {
          const id = args.length === 3 ? args[1] : args[0];
          const fields = args[args.length - 1];
          if (typeof id !== "string" || typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("stood: a patch of no row");
          patches += 1;
          if (Object.hasOwn(fields, "body")) seats += 1;
          stored.set(id, { ...row(id), ...fields });
        },
        query: () => {
          throw new EmbeddedInvariantError("stood: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "stood", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        throw new EmbeddedInvariantError("stood: a run's record queries nothing");
      },
      runMutation: async (reference: object, args: { records?: unknown[] }): Promise<unknown> => {
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")) ?? "");
        const path = String(Reflect.get(reference, Symbol.for("functionName")) ?? name);
        if (path.endsWith("notes:stamp"))
          return await Promise.resolve(Reflect.apply(transport, undefined, [ctx, args]));
        if (name.endsWith("/chunks/hosted") || name.endsWith("/fields/rendered")) return null;
        return {
          records: (args.records ?? []).map((_record, at) => ({
            outcome: "merge",
            readyThrough: at,
            rendered: [],
            tails: [],
            born: [],
            admission: null,
          })),
        };
      },
      scheduler: { runAfter: async () => "job" },
    };
    const numbers = [{ table: "notes", number: NUMBER }];
    const stubs: object = { ctx };
    const runs = new Runs(Reflect.get(stubs, "ctx"), new Map([[NAME, new Replays(caller, true)]]));
    let before: { step: Step; stepped: Stepped } | undefined;
    for (let at = 0; at < records; at += 1) {
      const own: Step = { ...stepOf(NAME, { at }, at + 1), numbers };
      const step = before === undefined ? own : carried(own, before.step, before.stepped);
      before = { step, stepped: await runs.run(step) };
    }
    return {
      read: reads.filter((body) => body === "b").length,
      held: [...stored.values()].filter(({ body }) => body === "a").length,
      patches,
      seats,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 4;
    const [at, atM] = [await StoodCost.run(n), await StoodCost.run(10 * n)];
    const read = at.read === n && atM.read === 10 * n && at.held === ROWS && atM.held === ROWS;
    const pass = read && atM.seats <= 2 * at.seats;
    return {
      lines: [
        `stood: ${ROWS} rows, of ${n} records ${JSON.stringify(at)}; of ${10 * n}, ${JSON.stringify(atM)}`,
        `gate ${JSON.stringify({ item: "S15", gate: "a run's seats of the held fields its records read past their rows", unit: "patches of the held text a run makes", n, m: 10 * n, at: at.seats, atM: atM.seats, bound: "one seat and one store-back a row a run", pass })}`,
      ],
      flat: pass,
    };
  }
}
