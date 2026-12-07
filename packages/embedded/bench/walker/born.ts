/**
 * {@link Born}, {@link Inserted}: a shared run (`Runs.run`) of one record of a replicated mutation
 * naming the held text of `n` and `10n` rows an earlier record of its call inserted, over a counted
 * model of the run's transaction: the handler types a character into each text it reads, as the
 * `unread` product check's `owned` stage types into a note it inserted offline. The fields are
 * bare, so no hold folds them and their rows are the fields' values: counts the rows that end
 * holding what the handler wrote, and the patches the run made; both are every row, as Convex's
 * run of the same handler leaves them. A handler that reads an application query before or after
 * its writes joins its run, which then renders and stores back what each seat held of a row it did
 * not insert: a born field is no such row's, the row being its value, so it keeps the write too.
 */
import { componentsGeneric, makeFunctionReference } from "convex/server";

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
import type { Born, Inserted } from "../../../../docs/spec/fields/log.yaml";

const NUMBER = 10_003;
const NAME = "notes:edit";
const COUNT = makeFunctionReference<"query">("notes:count");

/** Where the handler reads an application query: nowhere, before its writes or after them. */
type Query = "none" | "before" | "after";

export class BornCheck {
  static async run(rows: number, query: Query): Promise<{ kept: number; patches: number }> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(defineEmbeddedSchema({ notes: replicatedTable({ body: e.text() }) })),
      manifest: {
        notes: { count: { kind: "query", placement: "replicated", visibility: "public" } },
      },
    });
    const ids = Array.from({ length: rows }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(0, at + 1);
      return TableNumber.encode(NUMBER, bits);
    });
    const stored = new Map<string, Record<string, unknown>>(
      ids.map((id) => [id, { _id: id, _creationTime: 1, body: "" }]),
    );
    const row = (id: string): Record<string, unknown> => {
      const held = stored.get(id);
      if (held === undefined) throw new EmbeddedInvariantError("born: a row no note's");
      return held;
    };
    const mutation = new Mutation(
      installation,
      async (ctx) => {
        if (query === "before") await ctx.runQuery(COUNT, {});
        for (const id of ids) {
          const held = ctx.db.normalizeId("notes", id);
          const note = held === null ? null : await ctx.db.get("notes", held);
          if (held === null || typeof note?.body !== "string")
            throw new EmbeddedInvariantError("born: no note");
          await ctx.db.patch("notes", held, { body: `x${note.body}` });
        }
        if (query === "after") await ctx.runQuery(COUNT, {});
        return null;
      },
      new Declared({}, undefined),
    );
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
            throw new EmbeddedInvariantError("born: a patch of no row");
          patches += 1;
          stored.set(id, { ...row(id), ...fields });
        },
        query: () => {
          throw new EmbeddedInvariantError("born: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "born", ip: null, userAgent: null }),
      },
      runQuery: async (reference: object) => {
        if (Reflect.get(reference, Symbol.for("functionName")) === "notes:count") return 0;
        throw new EmbeddedInvariantError("born: a run's record queries nothing");
      },
      runMutation: async (reference: object, args: { records?: unknown[] }) => {
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")));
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
            read: "",
            digest: digest("x"),
            moved: true as const,
            born: true as const,
          })),
        },
      ],
    };
    const stubs: object = { ctx };
    const ran = await new Runs(
      Reflect.get(stubs, "ctx"),
      new Map([[NAME, new Replays(mutation, true)]]),
    ).run(request);
    if (ran.answers.length !== 1 || ran.refused !== undefined || ran.ended !== undefined)
      throw new EmbeddedInvariantError(
        `born: ${ran.answers.length} of 1 answered, ${JSON.stringify(ran.refused ?? ran.ended)}`,
      );
    const kept = [...stored.values()].filter(({ body }) => body === "x").length;
    return { kept, patches };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 4;
    const lines: string[] = [];
    let flat = true;
    for (const query of ["none", "before", "after"] as const) {
      const [at, atM] = [await BornCheck.run(n, query), await BornCheck.run(10 * n, query)];
      const pass =
        at.kept === n && atM.kept === 10 * n && at.patches === n && atM.patches === 10 * n;
      flat &&= pass;
      const read = query === "none" ? "" : `, a query read ${query} the writes`;
      lines.push(
        `born${read}: of ${n} rows ${at.kept} hold the run's write over ${at.patches} patches; of ${10 * n}, ${atM.kept} over ${atM.patches}`,
        `gate ${JSON.stringify({ item: "S16", gate: `held writes to rows the call inserted stored${read} (TS)`, unit: "rows holding the run's write", n, m: 10 * n, at: at.kept, atM: atM.kept, bound: "every row", pass })}`,
      );
    }
    return { lines, flat };
  }
}
