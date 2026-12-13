/**
 * {@link Unnamed}: a shared run (`Runs.run`) of one record of a replicated mutation whose device held
 * none of the rows it writes, so the record names no field, over a counted model of the run's
 * transaction: the handler sets a held text field of `n` and `10n` rows. Counts the rows that keep
 * what the handler wrote, each logged as a hosted chunk write whose row's settle the run woke, which
 * renders it ({@link Lag}), or rendered in the run, and the hosted chunk writes the run made for
 * them; both are every row, as Convex's run of the same handler leaves them.
 */
import { componentsGeneric } from "convex/server";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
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
import type { Unnamed } from "../../../../docs/spec/fields/hosted.yaml";
import type { Lag } from "../../../../docs/spec/fields/sequencer.yaml";

const NUMBER = 10_001;
const NAME = "notes:edit";

export class UnheldCheck {
  static async run(rows: number): Promise<{ kept: number; hosted: number }> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(defineEmbeddedSchema({ notes: replicatedTable({ body: e.text() }) })),
    });
    const ids = Array.from({ length: rows }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(0, at + 1);
      return TableNumber.encode(NUMBER, bits);
    });
    const stored = new Map<string, Record<string, unknown>>(
      ids.map((id) => [id, { _id: id, _creationTime: 1, body: "a" }]),
    );
    const mutation = new Mutation(
      installation,
      async (ctx) => {
        for (const id of ids) {
          const held = ctx.db.normalizeId("notes", id);
          if (held === null) throw new EmbeddedInvariantError("unheld: an id no note's");
          await ctx.db.patch("notes", held, { body: "a!" });
        }
        return null;
      },
      new Declared({}, undefined),
    );
    let hosted = 0;
    const logged = new Set<string>();
    const woken = new Set<string>();
    const row = (id: string): Record<string, unknown> => {
      const held = stored.get(id);
      if (held === undefined) throw new EmbeddedInvariantError("unheld: a row no note's");
      return held;
    };
    const ctx = {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async (...args: string[]) => ({ ...row(args[args.length - 1] ?? "") }),
        patch: async (...args: unknown[]) => {
          const id = args.length === 3 ? args[1] : args[0];
          const fields = args[args.length - 1];
          if (typeof id !== "string" || typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("unheld: a patch of no row");
          stored.set(id, { ...row(id), ...fields });
        },
        query: () => {
          throw new EmbeddedInvariantError("unheld: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "unheld", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        throw new EmbeddedInvariantError("unheld: a run's record queries nothing");
      },
      runMutation: async (reference: object, args: { records?: unknown[]; rowId?: string }) => {
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")));
        if (name.endsWith("/chunks/hosted")) {
          hosted += 1;
          if (args.rowId !== undefined) logged.add(args.rowId);
          return `row${hosted}`;
        }
        if (name.endsWith("/fields/rendered")) return null;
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
      scheduler: {
        runAfter: async (
          _delay: number,
          _reference: unknown,
          job: { rowId?: string; rest?: { rowId: string }[] },
        ) => {
          for (const { rowId } of [job, ...(job.rest ?? [])])
            if (rowId !== undefined) woken.add(rowId);
          return "job";
        },
      },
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
        `unheld: ${ran.answers.length} of 1 answered, ${JSON.stringify(ran.refused ?? ran.ended)}`,
      );
    const kept = [...stored.entries()].filter(
      ([id, { body }]) => body === "a!" || (logged.has(id) && woken.has(id)),
    ).length;
    return { kept, hosted };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 4;
    const [at, atM] = [await UnheldCheck.run(n), await UnheldCheck.run(10 * n)];
    const pass = at.kept === n && atM.kept === 10 * n && at.hosted === n && atM.hosted === 10 * n;
    return {
      lines: [
        `unheld: of ${n} rows ${at.kept} kept the run's write over ${at.hosted} hosted chunk writes; of ${10 * n}, ${atM.kept} over ${atM.hosted}`,
        `gate ${JSON.stringify({ item: "S13", gate: "unnamed held writes kept (TS)", unit: "rows holding the run's write", n, m: 10 * n, at: at.kept, atM: atM.kept, bound: "every row", pass })}`,
      ],
      flat: pass,
    };
  }
}
