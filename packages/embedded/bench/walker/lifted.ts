/**
 * {@link Seated}: a shared run (`Runs.run`) of one record of a replicated mutation over a held
 * text whose head the push read past what its row holds (`read`, as an earlier record of the call
 * left it), over a counted model of the run's transaction. The handler reads the row, calls a
 * nested mutation, then reads it again: `stamp` reads the text and writes what it read to a plain
 * column, `write` writes the text. A nested call reads what its caller read, the caller reads after
 * it what the call wrote, and the record's answer names a field the call wrote as written, for
 * every one of `n` and `10n` rows.
 */
import { componentsGeneric, makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { digest } from "../../src/component/chunked/version";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Meter } from "../../src/component/meter";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Declared } from "../../src/server/declared";
import { Mutation } from "../../src/server/mutation";
import { Replays } from "../../src/server/replays";
import { Runs } from "../../src/server/runs";
import type { RunRequest } from "../../src/server/batch";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

const NUMBER = 10_002;
const NAME = "notes:peek";

type Row = Record<string, unknown>;

export class LiftedCheck {
  static async run(
    rows: number,
    nested: "stamp" | "write",
  ): Promise<{ read: number; after: number; written: number; patches: number }> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({ notes: replicatedTable({ body: e.text(), spent: v.any() }) }),
      ),
      manifest: {
        notes: {
          [nested]: { kind: "mutation", placement: "replicated", visibility: "internal" },
        },
      },
    });
    const ids = Array.from({ length: rows }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(0, at + 1);
      return TableNumber.encode(NUMBER, bits);
    });
    const stored = new Map<string, Row>(
      ids.map((id) => [id, { _id: id, _creationTime: 1, body: "a", spent: null }]),
    );
    const row = (id: string): Row => {
      const held = stored.get(id);
      if (held === undefined) throw new EmbeddedInvariantError("lifted: a row no note's");
      return held;
    };
    const after: unknown[] = [];
    const caller = new Mutation(
      installation,
      async (ctx) => {
        for (const id of ids) {
          const held = ctx.db.normalizeId("notes", id);
          if (held === null) throw new EmbeddedInvariantError("lifted: an id no note's");
          await ctx.db.get("notes", held);
          await ctx.runMutation(makeFunctionReference<"mutation">(`notes:${nested}`), { id: held });
          after.push((await ctx.db.get("notes", held))?.body);
        }
        return null;
      },
      new Declared({}, undefined),
    );
    const callee = new Mutation(
      installation,
      async (ctx, { id }) => {
        const note = typeof id === "string" ? ctx.db.normalizeId("notes", id) : null;
        const held = note === null ? null : await ctx.db.get("notes", note);
        if (note === null || held === null) return null;
        if (nested === "stamp") await ctx.db.patch("notes", note, { spent: held.body });
        else await ctx.db.patch("notes", note, { body: "c" });
        return null;
      },
      new Declared({}, undefined),
    );
    const transport: unknown = Reflect.get(
      Object(new Replays(callee, false).registered()),
      "_handler",
    );
    if (typeof transport !== "function")
      throw new EmbeddedInvariantError("lifted: a transport without its handler");
    let patches = 0;
    const ctx = {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async (...args: string[]) => ({ ...row(args[args.length - 1] ?? "") }),
        patch: async (...args: unknown[]) => {
          const id = args.length === 3 ? args[1] : args[0];
          const fields = args[args.length - 1];
          if (typeof id !== "string" || typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("lifted: a patch of no row");
          patches += 1;
          stored.set(id, { ...row(id), ...fields });
        },
        query: () => {
          throw new EmbeddedInvariantError("lifted: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "lifted", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        throw new EmbeddedInvariantError("lifted: a run's record queries nothing");
      },
      runMutation: async (reference: object, args: { records?: unknown[] }): Promise<unknown> => {
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")) ?? "");
        const path = String(Reflect.get(reference, Symbol.for("functionName")) ?? name);
        if (path.endsWith(`notes:${nested}`))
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
    const request: RunRequest = {
      replicaId: "1".repeat(32),
      replicaRoot: "1".repeat(32),
      contractId: CURRENT_WIRE_CONTRACT_ID,
      epoch: null,
      acked: 0,
      written: [],
      tails: [],
      woken: [],
      named: [],
      numbers: [{ table: "notes", number: NUMBER }],
      unmetered: Meter.UNREAD,
      admission: null,
      room: 64,
      bytes: Limit.OF.bytesRead,
      rows: [],
      records: [
        {
          functionName: NAME,
          args: {},
          seq: 1,
          pushed: {
            functionName: NAME,
            counter: 1,
            clock: 1,
            minted: 0,
            fields: [],
            logicalFingerprint: "",
            mutationTime: 1,
            randomSeed: "0".repeat(32),
            inserts: "",
            schedules: [],
            uploads: [],
            files: [],
            revisionCheckpoints: [],
          },
          need: {},
          rows: {},
          seen: [],
          judged: true,
          heads: ids.map((id) => ({
            table: "notes",
            rowId: id,
            name: "body",
            read: "b",
            digest: digest("b"),
          })),
        },
      ],
    };
    const stubs: object = { ctx };
    const ran = await new Runs(
      Reflect.get(stubs, "ctx"),
      new Map([[NAME, new Replays(caller, true)]]),
    ).run(request);
    if (ran.answers.length !== 1 || ran.refused !== undefined || ran.ended !== undefined)
      throw new EmbeddedInvariantError(
        `lifted: ${ran.answers.length} of 1 answered, ${JSON.stringify(ran.refused ?? ran.ended)}`,
      );
    const answered: unknown = Reflect.get(Object(ran.answers[0]), "heads");
    const heads = Array.isArray(answered) ? answered : [];
    const wanted = nested === "stamp" ? "b" : "c";
    return {
      read: [...stored.values()].filter(({ spent }) => spent === "b").length,
      after: after.filter((body) => body === wanted).length,
      written: heads.filter((head) => Reflect.get(Object(head), "written") === "c").length,
      patches,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 4;
    const lines: string[] = [];
    let flat = true;
    for (const nested of ["stamp", "write"] as const) {
      const [at, atM] = [await LiftedCheck.run(n, nested), await LiftedCheck.run(10 * n, nested)];
      const every = (count: { read: number; after: number; written: number }, rows: number) =>
        count.after === rows && (nested === "stamp" ? count.read === rows : count.written === rows);
      const pass = every(at, n) && every(atM, 10 * n);
      flat &&= pass;
      lines.push(
        `lifted ${nested}: of ${n} rows ${JSON.stringify(at)}; of ${10 * n}, ${JSON.stringify(atM)}`,
        `gate ${JSON.stringify({ item: "S14", gate: `nested call over a held head (${nested})`, unit: "rows a nested call and its caller read as Convex's subtransaction does", n, m: 10 * n, at: at.after, atM: atM.after, counted: [at, atM], bound: "every row", pass })}`,
      );
    }
    return { lines, flat };
  }
}
