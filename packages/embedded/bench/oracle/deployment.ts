/**
 * The deployment's server call path around the component, in process: `server/folds.ts`'s push
 * check and further read, and the component's `chunks` view, bodies, log, hosted write and its
 * stale state, each run by its registered handler over a {@link Versions} transaction, as Convex
 * runs them. A call's `ctx` answers `runQuery` with the handler its reference names, on the stale
 * snapshot the step chose under `useStaleSnapshot` and in the caller's transaction otherwise,
 * capped where its `transactionLimits` hand it fewer index ranges than the transaction has left;
 * `runMutation` in the caller's transaction behind a savepoint its throw drops; and a scheduled settle as a job id, which the
 * history's settle step stands for.
 */
import { getFunctionName, makeFunctionReference } from "convex/server";

import {
  bodies,
  hold,
  hosted,
  hostedState,
  log,
  lows,
  started,
  status,
  view,
} from "../../src/component/chunks";
import { Loads } from "../../src/component/loads";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { Kind } from "../../src/sequence/schema";
import { Folds } from "../../src/server/folds";
import { Settles } from "../../src/server/settles";
import { Pull } from "../../src/server/pull";
import { Returns } from "./returns";
import type { Ctx, Versions } from "./store";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";

type Handler = (ctx: object, args: unknown) => Promise<unknown>;

/** A registered function's handler and its `returns` validator, which every call's value is held
 * to as Convex holds it. */
interface Registered {
  readonly run: Handler;
  readonly returns: Returns;
}

const registered = (registration: unknown): Registered => {
  const held: unknown = Reflect.get(Object(registration), "_handler");
  const exported: unknown = Reflect.get(Object(registration), "exportReturns");
  if (typeof held !== "function" || typeof exported !== "function")
    throw new EmbeddedInvariantError("oracle: a registered function without its handler");
  const returns: unknown = Reflect.apply(exported, registration, []);
  if (typeof returns !== "string")
    throw new EmbeddedInvariantError("oracle: a registered function's returns not exported");
  return {
    run: async (ctx, args) => await Promise.resolve(Reflect.apply(held, undefined, [ctx, args])),
    returns: new Returns(returns),
  };
};

const named = (reference: unknown): string => {
  const name: unknown = Reflect.get(Object(reference), Symbol.for("functionName"));
  return typeof name === "string" ? name : getFunctionName(Object(reference));
};

export class Deployment {
  /** What `Heads` and `Folds` take of the installation: the component's functions they call, what
   * each call holds back as it starts (a call's load, no context counted here), the held fields'
   * kind, and the room tables and a row's room, none here. */
  readonly installation: {
    readonly component: { readonly chunks: Record<string, unknown> };
    readonly loads: Loads;
    readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
    readonly roomed: (table: string) => boolean;
    readonly room: (table: string, rowId: string, row: unknown) => unknown;
  };
  readonly #handlers = new Map<string, Registered>();
  #jobs = 0;
  /** Whether the last push check read the stale snapshot: the view its push stood on. */
  stale = false;
  /** Every function call a context made, the push check's own component reads among them. */
  calls = 0;
  /** The component functions the application called, by name, in order: a call from inside a
   * component function is no crossing. */
  readonly crossed: string[] = [];
  #inside = 0;
  /** The index ranges and point reads each function spent, by name, its nested calls' among them. */
  readonly spent = new Map<string, { ranges: number; gets: number }>();

  constructor(
    private readonly store: Versions,
    table: string,
    names: readonly string[],
    kind: Kind,
  ) {
    const chunks = {
      view: makeFunctionReference<"query">("chunks:view"),
      bodies: makeFunctionReference<"query">("chunks:bodies"),
      log: makeFunctionReference<"mutation">("chunks:log"),
      hold: makeFunctionReference<"mutation">("chunks:hold"),
      hosted: makeFunctionReference<"mutation">("chunks:hosted"),
      status: makeFunctionReference<"query">("chunks:status"),
    };
    this.installation = {
      component: { chunks },
      loads: Loads.NONE,
      kinds: new Map([[table, new Map(names.map((name) => [name, kind] as const))]]),
      roomed: () => false,
      room: () => undefined,
    };
    const folds: unknown = Reflect.construct(Folds, [this.installation]);
    for (const [reference, registration] of [
      [Folds.CHECK, Reflect.get(Object(folds), "checking")],
      [Folds.FURTHER, Reflect.get(Object(folds), "further")],
      [Settles.ROWS, Reflect.get(Object(folds), "rows")],
      [chunks.view, view],
      [chunks.bodies, bodies],
      [chunks.log, log],
      [chunks.hold, hold],
      [chunks.hosted, hosted],
      [chunks.status, status],
    ] as const)
      this.#handlers.set(named(reference), registered(registration));
    this.#handlers.set("chunks:hostedState", registered(hostedState));
    this.#handlers.set("chunks:lows", registered(lows));
    this.#handlers.set("chunks:started", registered(started));
    const pull: unknown = Reflect.construct(Pull, [this.installation]);
    this.#handlers.set("embedded:pull", registered(Reflect.get(Object(pull), "query")));
  }

  #handler(reference: unknown): Handler {
    const name = named(reference);
    const found = this.#handlers.get(name);
    if (found === undefined) throw new EmbeddedInvariantError(`oracle: no function ${name}`);
    const component = name.startsWith("chunks:");
    return async (ctx, args) => {
      const before = { ...this.store.counted };
      if (component && this.#inside === 0) this.crossed.push(name);
      if (component) this.#inside += 1;
      this.store.calling.push(name);
      try {
        this.store.bounded(`${name}'s arguments`, args);
        this.store.meter("calls", 1);
        this.store.meter("wire", DocumentSize.value(args));
        const value = await found.run(ctx, args);
        const refused = found.returns.refusal(value);
        if (refused !== undefined)
          throw new EmbeddedInvariantError(
            `oracle: ${name} returned what its returns validator refuses: ${refused}`,
          );
        this.store.bounded(`${name}'s value`, value);
        this.store.meter("wire", DocumentSize.value(value));
        return value;
      } finally {
        if (component) this.#inside -= 1;
        this.store.calling.pop();
        const held = this.spent.get(name) ?? { ranges: 0, gets: 0 };
        held.ranges += this.store.counted.ranges - before.ranges;
        held.gets += this.store.counted.gets - before.gets;
        this.spent.set(name, held);
      }
    };
  }

  /** The jobs every function's context scheduled. */
  get jobs(): number {
    return this.#jobs;
  }

  /** `ctx` as a function's context: its stale reads at `stale`. */
  ctx(ctx: Ctx, stale: number): object {
    return {
      db: ctx.db,
      meta: ctx.meta,
      auth: { getUserIdentity: async () => null },
      scheduler: {
        runAfter: async () => {
          this.#jobs += 1;
          return `job:${this.#jobs}`;
        },
      },
      runQuery: async (
        reference: unknown,
        args: unknown,
        options?: {
          useStaleSnapshot?: boolean;
          transactionLimits?: { databaseQueries?: number };
        },
      ) => {
        const run = this.#handler(reference);
        this.calls += 1;
        if (named(reference) === named(Folds.FURTHER)) this.store.meter("further", 1);
        if (named(reference) === named(Folds.CHECK))
          this.stale = options?.useStaleSnapshot === true;
        const ranges = options?.transactionLimits?.databaseQueries;
        if (options?.useStaleSnapshot !== true)
          return ranges === undefined
            ? await run(this.ctx(ctx, stale), args)
            : await ctx.bound(ranges, async () => await run(this.ctx(ctx, stale), args));
        const answer = await this.store.read(
          stale,
          async (read) => await run(this.ctx(read, stale), args),
        );
        if (named(reference) === named(Folds.FURTHER)) Deployment.#further(args, answer);
        return answer;
      },
      runMutation: async (reference: unknown, args: unknown) => {
        this.calls += 1;
        const restore = ctx.mark();
        try {
          return await this.#handler(reference)(this.ctx(ctx, stale), args);
        } catch (error) {
          restore();
          throw error;
        }
      },
    };
  }

  /** The application's `embedded:pull` query as a device calls it, its value held to its returns
   * validator. */
  async pull(ctx: Ctx, stale: number, request: Record<string, unknown>): Promise<unknown> {
    return await this.#handler(makeFunctionReference<"query">("embedded:pull"))(
      this.ctx(ctx, stale),
      { request },
    );
  }

  /** {@link Snapshot}: a further read at the control's version answers every chunk asked, which
   * the router at that version names, so a correction moved past the check's reads is read and the
   * call never rolls back unread while the field stood still; `null` only where the control moved. */
  static #further(this: void, args: unknown, answer: unknown): void {
    if (answer === null) return;
    const incs: unknown = Reflect.get(Object(args), "incs");
    const asked = Array.isArray(incs) ? incs : [];
    const answered = new Set(
      (Array.isArray(answer) ? answer : []).map((doc: unknown) => Reflect.get(Object(doc), "inc")),
    );
    const missed = asked.filter((inc) => !answered.has(inc));
    if (missed.length > 0)
      throw new EmbeddedInvariantError(
        `oracle: a further read at the control's version answered ${asked.length - missed.length} of ${asked.length} chunks asked`,
      );
  }

  /** A server mutation's write of the field, as `server/mutation.ts` calls the component's. */
  async hosted(ctx: Ctx, stale: number, args: Record<string, unknown>): Promise<unknown> {
    return await this.#handler(makeFunctionReference<"mutation">("chunks:hosted"))(
      this.ctx(ctx, stale),
      args,
    );
  }
}
