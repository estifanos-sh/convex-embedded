/**
 * {@link Convex}: one push call of one record of `nests:large` over `ROWS` held texts of `text`
 * characters each, over a counted model of the call's transaction: the call's check
 * (`Folds.check`) of the fields the record names, their rows read on the stale snapshot, which
 * Convex charges no transaction for, and their `S` in the transaction, as a call sent whole reads
 * it, the shared run (`Runs.run`), whose handler
 * reads every row, writes `WRITTEN` of them whole, then calls a nested mutation writing the first,
 * and the call's hold (`Folds.hold`) of each field the record wrote, as `Heads.log` hands it. Counts
 * the documents and bytes each reads, by the line of `src/server` that read them, against the
 * reads plain Convex makes of the same handler: each `get`, and each `patch` reading its row
 * ({@link Replay}).
 */
import { componentsGeneric, makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { digest } from "../../src/component/chunked/version";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { DocumentSize } from "../../src/lib/size";
import { TableNumber } from "../../src/lib/table";
import { Meter } from "../../src/component/meter";
import { Lineage } from "../../src/component/sequenced/lineage";
import { Folds } from "../../src/server/folds";
import { Paged } from "../../src/server/paged";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Declared } from "../../src/server/declared";
import { Mutation } from "../../src/server/mutation";
import { Replays } from "../../src/server/replays";
import { Runs } from "../../src/server/runs";
import type { RunRequest } from "../../src/server/batch";
import type { Convex, Replay } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const NUMBER = 10_002;
const NAME = "notes:large";
const ROWS = 10;
const WRITTEN = 6;
/** The common case beside the large one: a short text a row. */
const SMALL = 1_000;
/** Every cost at most this times its floor: here plain Convex's reads of the same handler. */
const BOUND = 1.6;

type Row = Record<string, unknown>;
type Read = { documents: number; bytes: number; sites: Record<string, number> };
type Cost = {
  plain: Read;
  check: Read;
  run: Read;
  hold: Read;
  reserve: { held: number; before: number };
  landed: number;
};

export class LargeCost {
  static #site(this: void): string {
    return (new Error().stack ?? "")
      .split("\n")
      .slice(3)
      .map((frame) => /at (?:async )?([^ (]+)/.exec(frame)?.[1] ?? "-")
      .filter((name) => !name.startsWith("Object.") && !name.startsWith("file:") && name !== "-")
      .slice(0, 4)
      .join("<");
  }

  static #read(this: void): Read {
    return { documents: 0, bytes: 0, sites: {} };
  }

  static async #call(
    this: void,
    registered: unknown,
    ctx: unknown,
    args: unknown,
  ): Promise<unknown> {
    const handler: unknown = Reflect.get(Object(registered), "_handler");
    if (typeof handler !== "function")
      throw new EmbeddedInvariantError("large: a function without its handler");
    return await Promise.resolve(Reflect.apply(handler, undefined, [ctx, args]));
  }

  static async run(text: number): Promise<Cost> {
    const installation = new Installation({
      component: componentsGeneric().embedded as never,
      schema: new Computed(
        defineEmbeddedSchema({ notes: replicatedTable({ body: e.text(), spent: v.any() }) }),
      ),
      manifest: {
        notes: { write: { kind: "mutation", placement: "replicated", visibility: "internal" } },
      },
    });
    const ids = Array.from({ length: ROWS }, (_, at) => {
      const bits = new Uint8Array(16);
      new DataView(bits.buffer).setUint32(0, at + 1);
      return TableNumber.encode(NUMBER, bits);
    });
    const body = (at: number) => String.fromCharCode(97 + at).repeat(text);
    const stored = new Map<string, Row>(
      ids.map((id, at) => [id, { _id: id, _creationTime: 1, body: body(at), spent: null }]),
    );
    const row = (id: string): Row => {
      const held = stored.get(id);
      if (held === undefined) throw new EmbeddedInvariantError("large: a row no note's");
      return held;
    };
    const plain = LargeCost.#read();
    const check = LargeCost.#read();
    const run = LargeCost.#read();
    const hold = LargeCost.#read();
    let spent = check;
    const count = (read: Read, size: number, site: string) => {
      read.documents += 1;
      read.bytes += size;
      read.sites[site] = (read.sites[site] ?? 0) + size;
    };
    const caller = new Mutation(
      installation,
      async (ctx) => {
        const rows = [];
        for (const id of ids) {
          const held = ctx.db.normalizeId("notes", id);
          if (held === null) throw new EmbeddedInvariantError("large: an id no note's");
          const read = await ctx.db.get("notes", held);
          if (read === null) continue;
          count(plain, DocumentSize.value(read), "get");
          rows.push({ id: held, body: typeof read.body === "string" ? read.body : "", read });
        }
        for (const { id, body: text, read } of rows.slice(0, WRITTEN)) {
          count(plain, DocumentSize.value(read), "patch");
          await ctx.db.patch("notes", id, { body: `${text}!` });
        }
        const first = rows[0];
        if (first === undefined) return null;
        await ctx.runMutation(makeFunctionReference<"mutation">("notes:write"), {
          id: first.id,
          body: `${first.body}!?`,
        });
        const last = await ctx.db.get("notes", first.id);
        if (last !== null) count(plain, DocumentSize.value(last), "patch");
        await ctx.db.patch("notes", first.id, { spent: 1 });
        return null;
      },
      new Declared({}, undefined),
    );
    const callee = new Mutation(
      installation,
      async (ctx, args) => {
        const id = Reflect.get(Object(args), "id");
        const written = Reflect.get(Object(args), "body");
        const note = typeof id === "string" ? ctx.db.normalizeId("notes", id) : null;
        if (note === null || typeof written !== "string") return null;
        const held = await ctx.db.get("notes", note);
        if (held !== null) count(plain, DocumentSize.value(held), "patch");
        await ctx.db.patch("notes", note, { body: written });
        return null;
      },
      new Declared({}, undefined),
    );
    const transport = new Replays(callee, false).registered();
    const { checking } = new Folds(installation);
    const wrote = new Map<string, string>();
    const ctx = {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async (...args: string[]) => {
          const held = { ...row(args[args.length - 1] ?? "") };
          count(spent, DocumentSize.value(held), LargeCost.#site());
          return held;
        },
        patch: async (...args: unknown[]) => {
          const id = args.length === 3 ? args[1] : args[0];
          const fields = args[args.length - 1];
          if (typeof id !== "string" || typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("large: a patch of no row");
          count(spent, DocumentSize.value(row(id)), `patch ${LargeCost.#site()}`);
          stored.set(id, { ...row(id), ...fields });
        },
        query: () => {
          throw new EmbeddedInvariantError("large: a run's record queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(
            Limit.METRICS.map((metric) => [
              metric,
              metric === "bytesRead"
                ? { used: spent.bytes, remaining: Limit.OF.bytesRead - spent.bytes }
                : metric === "documentsRead"
                  ? { used: spent.documents, remaining: Limit.OF.documentsRead - spent.documents }
                  : { used: 0, remaining: 1e12 },
            ]),
          ),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: NAME, visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "large", ip: null, userAgent: null }),
      },
      runQuery: async (reference: object, args: unknown, options?: object): Promise<unknown> => {
        const name = String(Reflect.get(reference, Symbol.for("functionName")) ?? "");
        if (name.endsWith(":checking")) return await LargeCost.#call(checking, ctx, args);
        if (name.endsWith(":rows")) {
          if (Reflect.get(Object(options), "useStaleSnapshot") !== true)
            throw new EmbeddedInvariantError("large: rows read in the transaction");
          const asked: unknown = Reflect.get(Object(args), "rows");
          return {
            rows: (Array.isArray(asked) ? asked : []).map((each) =>
              row(String(Reflect.get(Object(each), "id"))),
            ),
            at: 1n,
          };
        }
        return {
          snaps: Paged.encode(
            Paged.decode(Reflect.get(Object(args), "fields") ?? []).map(() => ({})),
          ),
          writer: {},
          stamp: "",
        };
      },
      runMutation: async (reference: object, args: { records?: unknown[] }): Promise<unknown> => {
        const name = String(Reflect.get(reference, Symbol.for("toReferencePath")) ?? "");
        const path = String(Reflect.get(reference, Symbol.for("functionName")) ?? name);
        if (path.endsWith("notes:write")) return await LargeCost.#call(transport, ctx, args);
        if (name.endsWith("/chunks/hosted") || name.endsWith("/fields/rendered")) return null;
        if (name.endsWith("/chunks/hold"))
          return Paged.encode(
            Paged.decode(Reflect.get(Object(args), "fields") ?? []).map((asked) => ({
              folded: {
                kind: "folded",
                value: wrote.get(String(Reflect.get(Object(asked), "rowId"))) ?? "",
                version: { counter: 1, nonce: "0".repeat(16) },
                shown: true,
                records: 1,
                flipped: [],
                more: false,
              },
              held: true,
            })),
          );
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
          heads: ids.map((id, at) => ({
            table: "notes",
            rowId: id,
            name: "body",
            read: body(at),
            digest: digest(body(at)),
            row: digest(body(at)),
          })),
        },
      ],
    };
    const named = ids.slice(0, WRITTEN).map((id) => ({
      field: Lineage.ref("notes", id, "body"),
      table: "notes",
      rowId: id,
      name: "body",
    }));
    for (const [at, id] of ids.slice(0, WRITTEN).entries())
      wrote.set(id, at === 0 ? `${body(at)}!?` : `${body(at)}!`);
    const stubs: object = { ctx };
    const called = Reflect.get(stubs, "ctx");
    const checked = await Folds.check(
      called,
      installation,
      {
        writer: "1".repeat(32),
        whole: true,
        fields: named.map((place) => ({ ...place, ops: [] })),
      },
      false,
      await Folds.stored(called, installation, named),
    );
    spent = run;
    const ran = await new Runs(
      Reflect.get(stubs, "ctx"),
      new Map([[NAME, new Replays(caller, true)]]),
    ).run(request);
    if (ran.refused !== undefined || ran.ended !== undefined)
      throw new EmbeddedInvariantError(`large: ${JSON.stringify(ran.refused ?? ran.ended)}`);
    spent = hold;
    const kind = installation.kinds.get("notes")?.get("body");
    if (kind === undefined) throw new EmbeddedInvariantError("large: a body unheld");
    const seats = new Map(
      (ran.answers[0]?.heads ?? []).flatMap(({ rowId, seat }) =>
        seat === undefined ? [] : [[rowId, seat] as const],
      ),
    );
    const holding = named.map((place, at) => {
      const seat = seats.get(place.rowId);
      return {
        place,
        ...(seat === undefined ? {} : { seat: { row: { bytes: seat.bytes } } }),
        bytes: checked.fields[at]?.bytes ?? 0,
      };
    });
    const reserve = {
      held: Folds.reads(holding),
      before: Folds.reads(holding.map(({ place, bytes }) => ({ place, bytes }))),
    };
    await Folds.hold(
      called,
      installation,
      named.map((place, at) => {
        const seat = seats.get(place.rowId);
        return {
          place,
          kind,
          own: { writer: "1".repeat(32), records: new ArrayBuffer(0) },
          read: body(at),
          digest: digest(body(at)),
          ...(seat === undefined
            ? {}
            : {
                seat: {
                  base: body(at),
                  digest: seat.digest,
                  row: { rest: seat.rest, entries: seat.entries, bytes: seat.bytes },
                },
              }),
          logged: 0,
        };
      }),
      { writer: "1".repeat(32), rows: [], forget: [], verdicts: [] },
      { bytes: 0, documents: 0 },
    );
    return { plain, check, run, hold, reserve, landed: ran.answers.length };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const sizes = [Number(process.env["EMBEDDED_LARGE_TEXT"] ?? 500_000), SMALL];
    const lines: string[] = [];
    let flat = true;
    for (const text of sizes) {
      const { plain, check, run, hold, reserve, landed } = await LargeCost.run(text);
      const call = {
        documents: check.documents + run.documents + hold.documents,
        bytes: check.bytes + run.bytes + hold.bytes,
      };
      const ratio = call.bytes / plain.bytes;
      const spent = check.bytes + run.bytes;
      const held = reserve.held >= hold.bytes && spent + reserve.held <= Limit.OF.bytesRead;
      const pass = landed === 1 && ratio <= BOUND && held;
      flat &&= pass;
      lines.push(
        `large ${text}: plain ${JSON.stringify(plain)}`,
        `large ${text}: check ${JSON.stringify(check)}`,
        `large ${text}: run ${JSON.stringify(run)}`,
        `large ${text}: hold ${JSON.stringify(hold)}`,
        `gate ${JSON.stringify({ item: "large", gate: `a held record's call reads beside plain Convex's, ${text} characters`, unit: "bytes read, plain Convex's then the call's", n: text, m: text, at: plain.bytes, atM: call.bytes, text, plain: plain.bytes, check: check.bytes, run: run.bytes, hold: hold.bytes, call: call.bytes, documents: call.documents, ratio: Number(ratio.toFixed(2)), bound: `<= ${BOUND}x`, landed, pass: landed === 1 && ratio <= BOUND })}`,
        `gate ${JSON.stringify({ item: "large reserve", gate: `the call's hold reserve once its record ran: at least the hold's reads, and within Convex's bytes read past the check and run, ${text} characters`, unit: "bytes read, the hold's then the reserve's", n: text, m: text, at: hold.bytes, atM: reserve.held, bound: "hold <= reserve <= bytes read left", text, spent, reserve: reserve.held, unseated: reserve.before, hold: hold.bytes, limit: Limit.OF.bytesRead, pass: held })}`,
      );
    }
    return { lines, flat };
  }
}
