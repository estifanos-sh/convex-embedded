/**
 * {@link Convex}: a shared run (`Runs.run`) of one record of `ceilings:fill` inserting `n` and
 * `10n` empty rows, each under the id its device minted, over a counted model of the run's
 * transaction, beside the same handler run plainly over the same model, as `controls:fill` runs on
 * Convex. The model's insert costs next to nothing, so what the run spends past the plain handler
 * is the replay's own work an insert: counted (the model's calls, the bytes the run answers) and
 * timed in one process, plain and run interleaved. The parity check's live run spent ~105 us an
 * insert where plain Convex spends at most ~62 us (16,000 under its 1 s); the replay's work an
 * insert is bounded by {@link BOUND} times plain Convex's insert less that insert itself.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { getTimerTime } from "../../src/lib/time";
import { Limit } from "../../src/lib/limit";
import { Minted } from "../../src/lib/minted";
import { DocumentSize } from "../../src/lib/size";
import { TableNumber } from "../../src/lib/table";
import { Meter } from "../../src/component/meter";
import { Computed } from "../../src/server/computed";
import { Digests } from "../../src/server/digests";
import { Installation } from "../../src/server/installation";
import { Declared } from "../../src/server/declared";
import { Mutation } from "../../src/server/mutation";
import { Replays } from "../../src/server/replays";
import { Runs } from "../../src/server/runs";
import { Same } from "../../src/server/same";
import { type RunRequest, ranValidator, runValidator } from "../../src/server/batch";
import { Crossed } from "../../src/server/crossed";
import type { Convex } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const NUMBER = 10_004;
const NAME = "ceilings:fill";
const TABLE = "ceilings";
/** Plain Convex's insert, live: 16,000 under its 1 s (`bench/ceiling.ts`, parity). */
const CONVEX_US = 62;
/** Every cost at most this times its floor: the replay's insert beside plain Convex's. */
const BOUND = 1.6;
const ROUNDS = 5;
const SEED = "0".repeat(32);

type Calls = {
  inserts: number;
  reads: number;
  normalized: number;
  component: number;
  pushed: number;
};
/** Bytes, as Convex sizes a value: the run's request, its push of the record, and its answer. */
type Crossing = { request: number; pushed: number; answered: number };
type Measured = { plainUs: number; runUs: number; calls: Calls; crossing: Crossing; at: number };

export class InsertCost {
  static #installation(this: void): Installation {
    return new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({
          ceilings: replicatedTable({ run: v.string(), n: v.number(), body: v.string() }),
        }),
      ),
    });
  }

  static #ctx(this: void, calls: Calls) {
    let next = 0;
    return {
      db: {
        normalizeId: (table: string, id: string) => {
          calls.normalized += 1;
          return table === TABLE && TableNumber.decode(id) === NUMBER ? id : null;
        },
        insert: async (_table: string, _value: unknown) => {
          calls.inserts += 1;
          const bits = new Uint8Array(16);
          new DataView(bits.buffer).setUint32(0, ++next);
          return TableNumber.encode(NUMBER, bits);
        },
        get: async () => {
          calls.reads += 1;
          return null;
        },
        query: () => {
          throw new EmbeddedInvariantError("inserted: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "inserted", ip: null, userAgent: null }),
      },
      runQuery: async () => {
        calls.component += 1;
        return [];
      },
      runMutation: async (reference: object, args: { records?: unknown[] }) => {
        calls.component += 1;
        calls.pushed += DocumentSize.value(args);
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")));
        if (name.endsWith("/chunks/hosted") || name.endsWith("/fields/rendered")) return null;
        return {
          records: (args.records ?? []).map((record, at) => ({
            outcome: "none",
            readyThrough: at,
            effects: {
              inserts: Reflect.get(Object(Reflect.get(Object(record), "effects")), "inserts"),
            },
            rendered: [],
            tails: [],
            born: [],
            admission: null,
          })),
        };
      },
      scheduler: { runAfter: async () => "job" },
    };
  }

  static #request(this: void, rows: number): RunRequest {
    const ids = Array.from({ length: rows }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(12, at + 1);
      return Minted.text(TABLE, bits);
    });
    const digests = new Digests(
      undefined,
      new Map(ids.map((id) => [id, id])),
      SEED,
      new Map(ids.map((id, place) => [id, place])),
    );
    const prints = new Uint8Array(rows * 8);
    ids.forEach((id, n) =>
      prints.set(digests.digest(id, { run: "r", n, body: "", _id: id }, []), n * 8),
    );
    return {
      replicaId: "1".repeat(32),
      replicaRoot: "1".repeat(32),
      contractId: CURRENT_WIRE_CONTRACT_ID,
      epoch: null,
      acked: 0,
      written: [],
      tails: [],
      woken: [],
      named: [],
      numbers: [{ table: TABLE, number: NUMBER }],
      unmetered: Meter.UNREAD,
      admission: null,
      room: 64,
      bytes: Limit.OF.bytesRead,
      rows: [],
      records: [
        {
          functionName: NAME,
          args: { run: "r", rows },
          seq: 1,
          pushed: {
            functionName: NAME,
            counter: 1,
            clock: 1,
            minted: rows,
            fields: [],
            logicalFingerprint: "",
            mutationTime: 1,
            randomSeed: SEED,
            rows: prints.buffer,
            inserts: ids.join(","),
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
  }

  static async #fill(
    this: void,
    ctx: { db: { insert(table: string, value: Record<string, unknown>): Promise<unknown> } },
    args: unknown,
  ): Promise<null> {
    const run = String(Reflect.get(Object(args), "run"));
    const rows = Number(Reflect.get(Object(args), "rows"));
    for (let n = 0; n < rows; n++) await ctx.db.insert(TABLE, { run, n, body: "" });
    return null;
  }

  static async run(rows: number): Promise<Measured> {
    const installation = InsertCost.#installation();
    const mutation = new Mutation(
      installation,
      InsertCost.#fill,
      new Declared({ run: v.string(), rows: v.number() }, undefined),
    );
    const replays = new Map([[NAME, new Replays(mutation, true)]]);
    const plain: number[] = [];
    const ran: number[] = [];
    let measured: Pick<Measured, "calls" | "crossing" | "at"> | undefined;
    for (let round = 0; round < ROUNDS; round++) {
      const plainCalls: Calls = { inserts: 0, reads: 0, normalized: 0, component: 0, pushed: 0 };
      const plainCtx = InsertCost.#ctx(plainCalls);
      let began = getTimerTime();
      await InsertCost.#fill(plainCtx, { run: "r", rows });
      plain.push(getTimerTime() - began);
      const calls: Calls = { inserts: 0, reads: 0, normalized: 0, component: 0, pushed: 0 };
      const stubs: object = { ctx: InsertCost.#ctx(calls) };
      const request = InsertCost.#request(rows);
      began = getTimerTime();
      const answer = await new Runs(Reflect.get(stubs, "ctx"), replays).run(request);
      ran.push(getTimerTime() - began);
      if (answer.answers.length !== 1 || answer.refused !== undefined || answer.ended !== undefined)
        throw new EmbeddedInvariantError(
          `inserted: ${answer.answers.length} of 1 answered, ${JSON.stringify(answer.refused ?? answer.ended)}`,
        );
      const rowsAnswered = answer.answers[0]?.rows ?? [];
      measured = {
        calls,
        crossing: {
          request: DocumentSize.value(Crossed.encode(runValidator(), request)),
          pushed: calls.pushed,
          answered: DocumentSize.value(Crossed.encode(ranValidator(), answer)),
        },
        at:
          rowsAnswered.filter((change) => "at" in change).length +
          Same.decode(answer.answers[0]?.same ?? []).length,
      };
    }
    if (measured === undefined) throw new EmbeddedInvariantError("inserted: no round ran");
    const median = (times: number[]) => [...times].sort((a, b) => a - b)[times.length >> 1] ?? 0;
    return {
      plainUs: (median(plain) * 1000) / rows,
      runUs: (median(ran) * 1000) / rows,
      ...measured,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = Number(process.env["EMBEDDED_INSERTS"] ?? 1600);
    const [at, atM] = [await InsertCost.run(n), await InsertCost.run(10 * n)];
    const lines: string[] = [];
    for (const [rows, measured] of [
      [n, at],
      [10 * n, atM],
    ] as const) {
      const { request, pushed, answered } = measured.crossing;
      lines.push(
        `inserted ${rows}: plain ${measured.plainUs.toFixed(2)} us/insert, run ${measured.runUs.toFixed(2)} us/insert (+${(measured.runUs - measured.plainUs).toFixed(2)}); crossing B/insert request ${(request / rows).toFixed(1)}, push ${(pushed / rows).toFixed(1)}, answer ${(answered / rows).toFixed(1)}; calls ${JSON.stringify(measured.calls)}; ${measured.at} rows by digest`,
      );
    }
    const added = (measured: Measured) => measured.runUs - measured.plainUs;
    const crossed = (measured: Measured, rows: number) =>
      (measured.crossing.request + measured.crossing.pushed + measured.crossing.answered) / rows;
    const growth = added(atM) / added(at);
    const live = CONVEX_US + added(atM);
    const pass =
      growth <= 2 &&
      crossed(atM, 10 * n) <= 2 * crossed(at, n) &&
      live / CONVEX_US <= BOUND &&
      at.calls.inserts === n &&
      atM.calls.inserts === 10 * n &&
      at.at === n &&
      atM.at === 10 * n;
    lines.push(
      `gate ${JSON.stringify({ item: "inserted", gate: "a replayed insert's own work beside plain Convex's insert (TS)", unit: "us/insert", n, m: 10 * n, at: Number(added(at).toFixed(2)), atM: Number(added(atM).toFixed(2)), growth: Number(growth.toFixed(2)), crossed: Number(crossed(atM, 10 * n).toFixed(1)), plain: CONVEX_US, ratio: Number((live / CONVEX_US).toFixed(2)), bound: BOUND, pass })}`,
    );
    return { lines, flat: pass };
  }
}
