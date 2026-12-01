/**
 * The deployment's server call path around the component, in process: `server/folds.ts`'s push
 * check and further read, and the component's `chunks` view, bodies, log, hosted write and its
 * stale state, each run by its registered handler over a {@link Versions} transaction, as Convex
 * runs them. A call's `ctx` answers `runQuery` with the handler its reference names, on the stale
 * snapshot the step chose under `useStaleSnapshot` and in the caller's transaction otherwise;
 * `runMutation` in the caller's transaction; and a scheduled settle as a job id, which the
 * history's settle step stands for.
 */
import { getFunctionName, makeFunctionReference } from "convex/server";

import { bodies, hold, hosted, hostedState, log, lows, view } from "../../src/component/chunks";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { Kind } from "../../src/sequence/schema";
import { Folds } from "../../src/server/folds";
import type { Ctx, Versions } from "./store";

type Handler = (ctx: object, args: unknown) => Promise<unknown>;

const handler = (registered: unknown): Handler => {
  const held: unknown = Reflect.get(Object(registered), "_handler");
  if (typeof held !== "function")
    throw new EmbeddedInvariantError("oracle: a registered function without its handler");
  return async (ctx, args) => await Promise.resolve(Reflect.apply(held, undefined, [ctx, args]));
};

const named = (reference: unknown): string => {
  const name: unknown = Reflect.get(Object(reference), Symbol.for("functionName"));
  return typeof name === "string" ? name : getFunctionName(Object(reference));
};

export class Deployment {
  /** What `Heads` and `Folds` take of the installation: the component's functions they call, and
   * the held fields' kind. */
  readonly installation: {
    readonly component: { readonly chunks: Record<string, unknown> };
    readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
  };
  readonly #handlers = new Map<string, Handler>();
  #jobs = 0;
  /** Whether the last push check read the stale snapshot: the view its push stood on. */
  stale = false;
  /** Every function call a context made, the push check's own component reads among them. */
  calls = 0;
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
    };
    this.installation = {
      component: { chunks },
      kinds: new Map([[table, new Map(names.map((name) => [name, kind] as const))]]),
    };
    const folds: unknown = Reflect.construct(Folds, [this.installation]);
    for (const [reference, registered] of [
      [Folds.CHECK, Reflect.get(Object(folds), "checking")],
      [Folds.FURTHER, Reflect.get(Object(folds), "further")],
      [chunks.view, view],
      [chunks.bodies, bodies],
      [chunks.log, log],
      [chunks.hold, hold],
      [chunks.hosted, hosted],
    ] as const)
      this.#handlers.set(named(reference), handler(registered));
    this.#handlers.set("chunks:hostedState", handler(hostedState));
    this.#handlers.set("chunks:lows", handler(lows));
  }

  #handler(reference: unknown): Handler {
    const name = named(reference);
    const found = this.#handlers.get(name);
    if (found === undefined) throw new EmbeddedInvariantError(`oracle: no function ${name}`);
    return async (ctx, args) => {
      const before = { ...this.store.counted };
      try {
        this.store.bounded(`${name}'s arguments`, args);
        this.store.meter("calls", 1);
        this.store.meter("wire", DocumentSize.value(args));
        const value = await found(ctx, args);
        this.store.bounded(`${name}'s value`, value);
        this.store.meter("wire", DocumentSize.value(value));
        return value;
      } finally {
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
        options?: { useStaleSnapshot?: boolean },
      ) => {
        const run = this.#handler(reference);
        this.calls += 1;
        if (named(reference) === named(Folds.CHECK))
          this.stale = options?.useStaleSnapshot === true;
        if (options?.useStaleSnapshot !== true) return await run(this.ctx(ctx, stale), args);
        return await this.store.read(stale, async (read) => await run(this.ctx(read, stale), args));
      },
      runMutation: async (reference: unknown, args: unknown) => {
        this.calls += 1;
        return await this.#handler(reference)(this.ctx(ctx, stale), args);
      },
    };
  }

  /** A server mutation's write of the field, as `server/mutation.ts` calls the component's. */
  async hosted(ctx: Ctx, stale: number, args: Record<string, unknown>): Promise<unknown> {
    return await this.#handler(makeFunctionReference<"mutation">("chunks:hosted"))(
      this.ctx(ctx, stale),
      args,
    );
  }
}
