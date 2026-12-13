/**
 * {@link RunsLaw}: one shared run (`Runs.run`) of `r` and `10r` records of one replicated mutation,
 * each patching the same row plainly, over a counted model of the run's transaction: the
 * component's field push answers each record logged. Counts the map and set elements the run
 * touches a record, the rows its earlier records wrote and the fields they woke among them.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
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
import { Touches } from "./touches";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";

const NUMBER = 10_001;
const NAME = "notes:edit";

export class WrittenCost {
  static async run(records: number): Promise<number> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(defineEmbeddedSchema({ notes: replicatedTable({ n: v.number() }) })),
    });
    const id = TableNumber.encode(NUMBER, new Uint8Array(16).fill(1));
    let row: Record<string, unknown> = { _id: id, _creationTime: 1, n: 0 };
    const mutation = new Mutation(
      installation,
      async (ctx, { n }) => {
        if (typeof n !== "number") throw new EmbeddedInvariantError("written: an n no number");
        const held = ctx.db.normalizeId("notes", id);
        if (held === null) throw new EmbeddedInvariantError("written: the row's id is no note's");
        await ctx.db.patch("notes", held, { n });
        return null;
      },
      new Declared({ n: v.number() }, undefined),
    );
    const ctx = {
      db: {
        normalizeId: (table: string, held: string) =>
          table === "notes" && TableNumber.decode(held) === NUMBER ? held : null,
        get: async () => row,
        patch: async (_: string, __: string, fields: Record<string, unknown>) => {
          row = { ...row, ...fields };
        },
        query: () => {
          throw new EmbeddedInvariantError("written: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "written", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        throw new EmbeddedInvariantError("written: a run's record queries nothing");
      },
      runMutation: async (_: unknown, { records: pushed }: { records: unknown[] }) => ({
        records: pushed.map((_record, at) => ({
          outcome: "merge",
          readyThrough: at,
          rendered: [],
          tails: [],
          born: [],
          admission: null,
        })),
      }),
      scheduler: {},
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
      records: Array.from({ length: records }, (_, at) => ({
        functionName: NAME,
        args: { n: at },
        seq: at + 1,
        pushed: {
          functionName: NAME,
          counter: at + 1,
          clock: at + 1,
          minted: 0,
          fields: [],
          logicalFingerprint: "",
          mutationTime: at + 1,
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
      })),
    };
    const touches = new Touches();
    const stubs: object = { ctx };
    const ran = await new Runs(
      Reflect.get(stubs, "ctx"),
      new Map([[NAME, new Replays(mutation, true)]]),
    ).run(request);
    touches.close();
    if (ran.answers.length !== records || ran.refused !== undefined || ran.ended !== undefined)
      throw new EmbeddedInvariantError(
        `written: ${ran.answers.length} of ${records} answered, ${JSON.stringify(ran.refused ?? ran.ended)}`,
      );
    if (row.n !== records - 1) throw new EmbeddedInvariantError("written: the row holds another n");
    return touches.count / records;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const r = 64;
    const [at, atM] = [await WrittenCost.run(r), await WrittenCost.run(10 * r)];
    const pass = atM <= 2 * Math.max(at, 1);
    return {
      lines: [
        `gate ${JSON.stringify({ item: "S3", gate: "run written (TS)", unit: "map and set elements a shared run touches a record, r records patching one row", n: r, m: 10 * r, at, atM, ratio: atM / Math.max(at, 1), bound: "<= 2x", pass })}`,
      ],
      flat: pass,
    };
  }
}
