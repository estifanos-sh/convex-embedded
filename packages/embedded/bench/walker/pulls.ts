/**
 * {@link Reduced}, {@link Unreturned}: an open of a query collecting `n` and `10n` rows and
 * returning their count, as the `parity` stage's `ceilings:all` does, run through `embedded:pull`'s
 * own handler, its transport and the capture over a stand-in database; and the same handler run
 * plain, as Convex runs `controls:all`. Counts what each pull does a row beside the plain run's one
 * read: the values it copies, the digests it computes, the bytes its calls carry across Convex's
 * crossings, and the CPU time of both in one process, interleaved.
 */
import {
  componentsGeneric,
  getFunctionName,
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
} from "convex/server";
import { convexToJson, jsonToConvex, v, type Value as ConvexValue } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { Value } from "../../src/client/value";
import { Hasher } from "../../src/lib/digest";
import { Limit } from "../../src/lib/limit";
import { Prints } from "../../src/lib/prints";
import { record } from "../../src/lib/record";
import { TableNumber } from "../../src/lib/table";
import { Computed } from "../../src/server/computed";
import type { EmbeddedComponent } from "../../src/server/define";
import { componentPath } from "../../src/server/hosted";
import { Installation } from "../../src/server/installation";
import { Pull } from "../../src/server/pull";
import { Queried } from "../../src/server/queried";
import { replicatedQuery, type QueryRun } from "../../src/server/query";
import { Transport } from "../../src/server/transport";
import { WithheldRow } from "../../src/server/withheld";
import type { Reduced, Unreturned } from "../../../../docs/spec/sync/pages.yaml";

const TABLE = "ceilings";
const QUERY = "ceilings:all";
const ROUNDS = 7;
/** The rows the reads check's `heavy` stage writes and takes (`bench/reads.ts`). */
const HEAVY = 2_100;

type Handler = (ctx: unknown, args: Record<string, unknown>) => Promise<unknown>;

type Counted = {
  /** Documents the stand-in database decoded. */
  read: number;
  /** Digests the run computed, and the bytes they absorbed. */
  hashes: number;
  hashed: number;
  /** Values the capture copied for a handler. */
  clones: number;
  /** Bytes of JSON crossing Convex's function boundaries: the transport's return and the pull's. */
  crossed: number;
  /** CPU microseconds of the median round. */
  cpu: number;
  /** CPU microseconds of that round's crossings. */
  crossing: number;
};

/** A Convex call's crossing: its value to JSON text and back, as the caller receives it. */
class Crossing {
  bytes = 0;
  /** CPU microseconds the crossings took. */
  cpu = 0;
  /** CPU microseconds the client took decoding the return, which no deployment spends. */
  client = 0;

  carry(value: unknown): unknown {
    const from = process.cpuUsage();
    const text = JSON.stringify(convexToJson((value ?? null) as ConvexValue));
    this.bytes += text.length;
    const carried = jsonToConvex(JSON.parse(text));
    const spent = process.cpuUsage(from);
    this.cpu += spent.user + spent.system;
    return carried;
  }

  /** A function's return to its client: the deployment encodes it, the client decodes it apart. */
  returned(value: unknown): unknown {
    const from = process.cpuUsage();
    const text = JSON.stringify(convexToJson((value ?? null) as ConvexValue));
    this.bytes += text.length;
    const spent = process.cpuUsage(from);
    this.cpu += spent.user + spent.system;
    const decoding = process.cpuUsage();
    const decoded = jsonToConvex(JSON.parse(text));
    const client = process.cpuUsage(decoding);
    this.client += client.user + client.system;
    return decoded;
  }
}

export class PullCost {
  readonly #installation: Installation;
  readonly #component: EmbeddedComponent;
  readonly #transport: Handler;
  readonly #plain: Handler;
  readonly #pull: Handler;
  /** Each row as Convex stores it: JSON text, which every read decodes afresh. */
  readonly #stored: string[];
  #read = 0;

  constructor(
    rows: number,
    private readonly tally: Tally,
    taken?: number,
  ) {
    this.#component = componentsGeneric().embedded as never;
    this.#installation = new Installation({
      component: this.#component,
      schema: new Computed(
        defineEmbeddedSchema({
          [TABLE]: replicatedTable({ run: v.string(), n: v.number(), body: v.string() }).index(
            "by_run",
            ["run", "n"],
          ),
        }),
      ),
    });
    const handler = async (ctx: GenericQueryCtx<GenericDataModel>, { run }: { run: string }) => {
      const ranged = ctx.db.query(TABLE).withIndex("by_run", (q) => q.eq("run", run));
      return (taken === undefined ? await ranged.collect() : await ranged.take(taken)).length;
    };
    const registered = replicatedQuery(queryGeneric, this.#installation, {
      args: { run: v.string() },
      handler,
    });
    const run: QueryRun = Reflect.get(registered, Transport.KEY);
    this.#transport = Reflect.get(new Queried(run, "public").registered(), "_handler");
    this.#plain = Reflect.get(queryGeneric({ args: { run: v.string() }, handler }), "_handler");
    this.#pull = Reflect.get(new Pull(this.#installation).query, "_handler");
    const internal = new Uint8Array(16);
    this.#stored = Array.from({ length: rows }, (_, n) => {
      new DataView(internal.buffer).setUint32(0, n);
      return JSON.stringify({
        _id: TableNumber.encode(10_001, internal),
        _creationTime: 1_700_000_000_000 + n,
        run: "parity",
        n,
        body: "",
      });
    });
  }

  #db() {
    const collect = async () =>
      this.#stored.map((text) => {
        this.#read += 1;
        return jsonToConvex(JSON.parse(text));
      });
    const query = () => {
      const built = {
        withIndex: () => built,
        order: () => built,
        filter: () => built,
        collect,
        take: async (n: number) => (await collect()).slice(0, n),
      };
      return built;
    };
    return {
      query,
      get: async () => null,
      normalizeId: (_table: string, id: string) => id,
      system: { normalizeId: () => null, get: async () => null },
    };
  }

  #ctx(crossing: Crossing, name: string): GenericQueryCtx<GenericDataModel> {
    const ring = {
      mac: new Uint8Array(32).fill(1).buffer,
      key: new Uint8Array(16).fill(2).buffer,
      caps: new Uint8Array(32).fill(3).buffer,
    };
    const metrics = () =>
      Object.fromEntries(
        Limit.METRICS.map((metric) => [metric, { used: 0, remaining: Limit.OF[metric] }]),
      );
    const fake = {
      db: this.#db(),
      auth: { getUserIdentity: async () => null },
      storage: { getUrl: async () => null },
      meta: {
        getTransactionMetrics: async () => metrics(),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name, visibility: "public" }),
        getDeploymentMetadata: async () => ({ name: "walker", region: null, class: "s16" }),
      },
      runQuery: async (reference: unknown, args: Record<string, unknown>) => {
        if (componentPath(reference) !== undefined) return ring;
        const path = getFunctionName(reference as never);
        if (!path.startsWith(Transport.MODULE))
          throw new TypeError(`the walker runs no query ${path}`);
        const called = this.#ctx(crossing, path);
        return crossing.carry(await this.#transport(called, crossing.carry(args) as never));
      },
    };
    return fake as never;
  }

  /** One pull of `request` through `embedded:pull`, its answer as the device receives it. */
  async #pulled(request: Record<string, unknown>): Promise<Pulled> {
    const crossing = new Crossing();
    const answer = crossing.returned(
      await this.#pull(this.#ctx(crossing, "embedded:pull"), { request }),
    );
    return { answer, crossed: crossing.bytes, crossing: crossing.cpu, client: crossing.client };
  }

  /** The open of the query, as a device subscribing to it sends it. */
  async opened(): Promise<Pulled> {
    return await this.#pulled({
      kind: "open",
      contract: CURRENT_WIRE_CONTRACT_ID,
      functionName: QUERY,
      args: { run: "parity" },
    });
  }

  /** The page's watch, its `rows` read naming every row the open answered, as the device holds them. */
  async watched(span: Record<string, unknown>): Promise<Pulled> {
    return await this.#pulled({ kind: "rows", contract: CURRENT_WIRE_CONTRACT_ID, ...span });
  }

  /** The plain run, its count as Convex's client receives it. */
  async plain(): Promise<Pulled> {
    const crossing = new Crossing();
    const answer = crossing.returned(
      await this.#plain(this.#ctx(crossing, QUERY), { run: "parity" }),
    );
    return { answer, crossed: crossing.bytes, crossing: crossing.cpu, client: crossing.client };
  }

  /** The span the open's answer holds its page at, with the fingerprints of the rows it names. */
  async span(): Promise<Record<string, unknown>> {
    const { answer } = await this.opened();
    const read = record(answer);
    const [page] = Array.isArray(read?.pages) ? read.pages : [];
    const [held] = Array.isArray(read?.spans) ? read.spans : [];
    const changes = record(page)?.changes;
    const { dirty: _dirty, ...span } = record(held) ?? {};
    const prints = new Prints();
    const rows = Array.isArray(changes) ? changes : [];
    const known = new Uint8Array(rows.length * 8);
    for (const [at, change] of rows.entries()) {
      const { table, rowId } = WithheldRow.decode(String(change));
      known.set(prints.withheld(table, rowId), at * 8);
    }
    return { ...span, known: known.buffer };
  }

  /** Each path's documents read, work counted, bytes crossed and median CPU, interleaved. */
  async measure(): Promise<Record<Side, Counted>> {
    const span = await this.span();
    const sides = ["open", "watch", "plain"] as const;
    const cpus: Record<Side, number[]> = { open: [], watch: [], plain: [] };
    const crossings: Record<Side, number[]> = { open: [], watch: [], plain: [] };
    const counts = {} as Record<Side, Omit<Counted, "cpu" | "crossing">>;
    for (let round = 0; round < ROUNDS; round += 1)
      for (const side of sides) {
        this.#read = 0;
        this.tally.reset();
        const from = process.cpuUsage();
        const { crossed, crossing, client } =
          side === "open"
            ? await this.opened()
            : side === "watch"
              ? await this.watched(span)
              : await this.plain();
        const spent = process.cpuUsage(from);
        cpus[side].push(spent.user + spent.system - client);
        crossings[side].push(crossing);
        counts[side] = { read: this.#read, crossed, ...this.tally.counted };
      }
    const median = (values: number[]) => [...values].sort((a, b) => a - b)[values.length >> 1] ?? 0;
    const out = {} as Record<Side, Counted>;
    for (const side of sides)
      out[side] = { ...counts[side], cpu: median(cpus[side]), crossing: median(crossings[side]) };
    return out;
  }

  /**
   * The reads check's `heavy` stage (`bench/reads.ts`): an open of a query taking `HEAVY` of as
   * many tiny rows, and its watch, each answering the count plain Convex answers for the same
   * `take`, every row withheld.
   */
  static async heavy(tally: Tally): Promise<{ line: string; answers: boolean }> {
    const cost = new PullCost(HEAVY, tally, HEAVY);
    const { answer: plain } = await cost.plain();
    const read = record((await cost.opened()).answer);
    const pages = Array.isArray(read?.pages) ? read.pages : [];
    const [page] = pages;
    const opened = record(page);
    const watched = record((await cost.watched(await cost.span())).answer);
    const withheld = Array.isArray(opened?.changes) ? opened.changes.length : 0;
    const answers = pages.length === 1 && opened?.result === plain && watched?.result === plain;
    return {
      answers,
      line: `gate ${JSON.stringify({
        gate: `pull open and watch of a take(${HEAVY}) answer plain Convex's count`,
        rows: HEAVY,
        plain,
        open: opened?.result ?? null,
        watch: watched?.result ?? null,
        withheld,
        pass: answers,
      })}`,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const tally = new Tally();
    const sizes = [3_000, 30_000] as const;
    const heavy = await PullCost.heavy(tally);
    const lines: string[] = [heavy.line];
    let flat = heavy.answers;
    for (const rows of sizes) {
      const measured = await new PullCost(rows, tally).measure();
      const { plain } = measured;
      for (const side of ["open", "watch"] as const) {
        const ours = measured[side];
        const ratio = Math.round((100 * ours.cpu) / Math.max(plain.cpu, 1)) / 100;
        const pass = ratio <= 1.6;
        flat &&= pass;
        const per = (value: number) => Math.round((1000 * value) / rows) / 1000;
        lines.push(
          `gate ${JSON.stringify({
            item: side === "open" ? "P1" : "P2",
            gate: `pull ${side} of a collect over plain Convex's run (TS)`,
            rows,
            perRow: {
              read: [per(ours.read), per(plain.read)],
              hashes: [per(ours.hashes), per(plain.hashes)],
              hashedBytes: [per(ours.hashed), per(plain.hashed)],
              clones: [per(ours.clones), per(plain.clones)],
              crossedBytes: [per(ours.crossed), per(plain.crossed)],
              crossingMicros: [per(ours.crossing), per(plain.crossing)],
              cpuMicros: [per(ours.cpu), per(plain.cpu)],
            },
            ratio,
            bound: "<= 1.6",
            pass,
          })}`,
        );
      }
    }
    return { lines, flat };
  }
}

type Side = "open" | "watch" | "plain";

type Pulled = { answer: unknown; crossed: number; crossing: number; client: number };

/** The work the product's hash and clone do, counted where the walker can see it. */
class Tally {
  readonly counted = { hashes: 0, hashed: 0, clones: 0 };

  /** Wraps the hash's and the clone's entry points, counting each call. */
  constructor() {
    const { counted } = this;
    const { fixed, finish } = Hasher.prototype;
    const clone = Value.clone;
    Reflect.set(Hasher.prototype, "fixed", function (this: Hasher, part: Uint8Array) {
      counted.hashed += part.length;
      return fixed.call(this, part);
    });
    Reflect.set(Hasher.prototype, "finish", function (this: Hasher, into?: Uint8Array) {
      counted.hashes += 1;
      return finish.call(this, into);
    });
    Reflect.set(Value, "clone", (value: unknown) => {
      counted.clones += 1;
      return clone(value);
    });
  }

  reset(): void {
    this.counted.hashes = 0;
    this.counted.hashed = 0;
    this.counted.clones = 0;
  }
}
