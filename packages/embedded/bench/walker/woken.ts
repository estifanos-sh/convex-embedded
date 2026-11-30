/**
 * {@link Unlogged}, {@link Cost}: the `gap` check's change, in process. A row is inserted holding
 * its held text empty (`notes:seed`), so no device starts the field, then `n` and `10n` hosted
 * runs patch it (`notes:set`), each through `server/mutation.ts` with the component's `chunks`
 * `hosted` and `hostedView` run by their registered handlers over the oracle's versioned store.
 * Counts the settle jobs the runs schedule by name, the rows they log and the row's last value: an
 * unstarted held field answers none from `hosted` and the run renders the row itself, so no settle
 * is woken and a change costs the deployment its mutation and the watch's two runs alone.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { hostedView } from "../../src/component/chunks";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { record } from "../../src/lib/record";
import { Limit } from "../../src/lib/limit";
import { TableNumber } from "../../src/lib/table";
import { Computed } from "../../src/server/computed";
import { Declared } from "../../src/server/declared";
import { Installation } from "../../src/server/installation";
import { Mutation } from "../../src/server/mutation";
import { Deployment } from "../oracle/deployment";
import { Versions } from "../oracle/store";
import type { Unlogged } from "../../../../docs/spec/fields/merge.yaml";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";

const NUMBER = 10_003;
const ID = TableNumber.encode(NUMBER, new Uint8Array(16).fill(3));
const SETTLE = "_embedded/transport/_settle:";

type Row = Record<string, unknown>;

const nameOf = (reference: unknown): string => {
  const path: unknown = Reflect.get(Object(reference), Symbol.for("toReferencePath"));
  if (typeof path === "string") return path;
  const name: unknown = Reflect.get(Object(reference), Symbol.for("functionName"));
  return typeof name === "string" ? name : "";
};

const handle = async (registered: unknown, ctx: unknown, args: unknown): Promise<unknown> =>
  await Reflect.apply(Reflect.get(Object(registered), "_handler"), registered, [ctx, args]);

export class WokenCheck {
  readonly #installation = new Installation({
    component: componentsGeneric().embedded as never,
    schema: new Computed(
      defineEmbeddedSchema({ notes: replicatedTable({ plain: e.text(), run: v.string() }) }),
    ),
  });
  readonly #store = new Versions();
  readonly #deployment: Deployment;
  #row: Row = { _id: ID, _creationTime: 1, plain: "", run: "gap" };
  /** Each job the runs scheduled, by its function's name. */
  readonly #jobs = new Map<string, number>();
  /** The component's `hosted` answers that were none: the field unstarted, the row the run's. */
  #unstarted = 0;

  constructor() {
    const kind = this.#installation.kinds.get("notes")?.get("plain");
    if (kind === undefined) throw new EmbeddedInvariantError("woken: no notes.plain");
    this.#deployment = new Deployment(this.#store, { table: "notes", name: "plain" }, kind);
  }

  #ctx(): object {
    return {
      db: {
        normalizeId: (table: string, id: string) =>
          table === "notes" && TableNumber.decode(id) === NUMBER ? id : null,
        get: async () => ({ ...this.#row }),
        patch: async (...args: unknown[]) => {
          const fields = args[args.length - 1];
          if (typeof fields !== "object" || fields === null)
            throw new EmbeddedInvariantError("woken: a patch of no fields");
          this.#row = { ...this.#row, ...fields };
        },
        query: () => {
          throw new EmbeddedInvariantError("woken: a run queries nothing");
        },
        system: { normalizeId: () => null, get: async () => null },
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => Versions.ts(this.#store.now),
        getFunctionMetadata: async () => ({ name: "notes:set", visibility: "public" }),
        getRequestMetadata: async () => ({ requestId: "woken", ip: null, userAgent: null }),
      },
      auth: { getUserIdentity: async () => null },
      runQuery: async (reference: unknown, args: unknown) => {
        if (!nameOf(reference).endsWith("/chunks/hostedView"))
          throw new EmbeddedInvariantError(`woken: a query of ${nameOf(reference)}`);
        return await this.#store.read(
          this.#store.now,
          async (ctx) => await handle(hostedView, ctx, args),
        );
      },
      runMutation: async (reference: unknown, args: unknown) => {
        const name = nameOf(reference);
        const asked = record(args);
        if (name.endsWith("/chunks/hosted") && asked !== undefined) {
          const answer = await this.#store.write(
            async (ctx) => await this.#deployment.hosted(ctx, this.#store.now, asked),
          );
          if (answer === null) this.#unstarted += 1;
          return answer;
        }
        if (name.endsWith("/fields/rendered")) return null;
        if (name.endsWith("/fields/hosted")) {
          const writes: unknown = Reflect.get(Object(args), "writes");
          if (Array.isArray(writes) && writes.length > 0)
            throw new EmbeddedInvariantError("woken: a held field's write reached the field log");
          return { logged: [], named: [], woken: [] };
        }
        throw new EmbeddedInvariantError(`woken: a call of ${name}`);
      },
      scheduler: {
        runAfter: async (_delay: number, reference: unknown) => {
          const name = nameOf(reference);
          this.#jobs.set(name, (this.#jobs.get(name) ?? 0) + 1);
          return `job:${name}`;
        },
      },
    };
  }

  /** One `notes:set` of the row's text to `plain`. */
  async set(plain: string): Promise<void> {
    const mutation = new Mutation(
      this.#installation,
      async (ctx) => {
        const id = ctx.db.normalizeId("notes", ID);
        if (id === null) throw new EmbeddedInvariantError("woken: no note");
        await ctx.db.patch(id, { plain });
        return null;
      },
      new Declared({}, undefined),
    );
    const stubs: object = { ctx: this.#ctx() };
    await mutation.run(Reflect.get(stubs, "ctx"), {});
  }

  static async run(writes: number): Promise<{
    settles: number;
    named: string;
    unstarted: number;
    logged: number;
    shown: boolean;
  }> {
    const check = new WokenCheck();
    let last = "";
    for (let at = 0; at < writes; at += 1) {
      last = `steady ${at}`;
      await check.set(last);
    }
    const settles = [...check.#jobs].filter(([name]) => name.startsWith(SETTLE));
    return {
      settles: settles.reduce((sum, [, count]) => sum + count, 0),
      named: settles.map(([name, count]) => `${name} ${count}`).join(", ") || "none",
      unstarted: check.#unstarted,
      logged: check.#store.count("chunkRows"),
      shown: check.#row.plain === last,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 4;
    const [at, atM] = [await WokenCheck.run(n), await WokenCheck.run(10 * n)];
    const pass =
      at.settles === 0 &&
      atM.settles === 0 &&
      at.logged === 0 &&
      atM.logged === 0 &&
      at.shown &&
      atM.shown &&
      at.unstarted === n &&
      atM.unstarted === 10 * n;
    return {
      lines: [
        `woken: ${n} hosted writes of an unstarted held text (${at.unstarted} answered unstarted by chunks/hosted) scheduled ${at.settles} settles (${at.named}) and logged ${at.logged} rows; ${10 * n} writes (${atM.unstarted} unstarted), ${atM.settles} (${atM.named}) and ${atM.logged}; the row ${at.shown && atM.shown ? "holds" : "does NOT hold"} the last write`,
        `gate ${JSON.stringify({ item: "gap", gate: "settles a hosted change of an unstarted held text wakes (TS)", unit: "settle jobs", n, m: 10 * n, at: at.settles, atM: atM.settles, bound: 0, pass })}`,
      ],
      flat: pass,
    };
  }
}
