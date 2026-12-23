/**
 * The deployment's server call path around the component, in process: a push's held fields in
 * its one `fields.push` (`component/chunked/heads.ts`), and the component's `chunks` view, bodies,
 * kept parts, drafted hold, hosted write and its stale state, each run by its registered handler
 * over a {@link Versions} transaction, as Convex runs them. A call's `ctx` answers `runQuery` with the handler its reference names, on the stale
 * snapshot the step chose under `useStaleSnapshot` and in the caller's transaction otherwise,
 * capped where its `transactionLimits` hand it fewer index ranges, documents or bytes read than the
 * transaction has left;
 * `runMutation` in the caller's transaction behind a savepoint its throw drops; and a scheduled settle as a job id, which the
 * history's settle step stands for.
 */
import { type GenericDocument, getFunctionName, makeFunctionReference } from "convex/server";

import { bodies, drafted, hosted, kept, status, view } from "../../src/component/chunks";
import { Heads } from "../../src/component/chunked/heads";
import { Unpushed } from "../../src/component/chunked/unpushed";
import { Room } from "../../src/component/room";
import type { HeldAnswer } from "../../src/component/sequenced/answers";
import { Paged } from "../../src/server/paged";
import { Rows } from "../../src/lib/rows";
import {
  type HeadsAnswer,
  type HeadsArgs,
  headsAnsweredValidator,
  headsValidator,
} from "./carried";
import { mutation } from "../../src/component/server";
import { Admissions } from "../../src/component/sequenced/admissions";
import { Loads } from "../../src/component/loads";
import { ApplicationError, EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import type { Kind } from "../../src/sequence/schema";
import { Folds } from "../../src/server/folds";
import { Settles } from "../../src/server/settles";
import { Pull } from "../../src/server/pull";
import { Registry } from "./registry";
import { Validator } from "./validator";
import type { Ctx, Handed, Versions } from "./store";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";

type Handler = (ctx: object, args: unknown) => Promise<unknown>;

/** A registered function's handler, which refuses arguments its `args` validator refuses as
 * Convex does before it runs, and its `returns` validator, which every call's value is held to as
 * Convex holds it. */
interface Registered {
  readonly run: Handler;
  readonly returns: Validator;
}

const registered = (registration: unknown): Registered => {
  const held: unknown = Reflect.get(Object(registration), "_handler");
  const exportedArgs: unknown = Reflect.get(Object(registration), "exportArgs");
  const exported: unknown = Reflect.get(Object(registration), "exportReturns");
  if (
    typeof held !== "function" ||
    typeof exportedArgs !== "function" ||
    typeof exported !== "function"
  )
    throw new EmbeddedInvariantError("oracle: a registered function without its handler");
  const args: unknown = Reflect.apply(exportedArgs, registration, []);
  const returns: unknown = Reflect.apply(exported, registration, []);
  if (typeof args !== "string" || typeof returns !== "string")
    throw new EmbeddedInvariantError("oracle: a registered function's validators not exported");
  const argued = new Validator(args);
  return {
    run: async (ctx, called) => {
      const refused = argued.refusal(called);
      if (refused !== undefined) throw new ApplicationError(`ArgumentValidationError: ${refused}`);
      return await Promise.resolve(Reflect.apply(held, undefined, [ctx, called]));
    },
    returns: new Validator(returns),
  };
};

const named = (reference: unknown): string => {
  const name: unknown = Reflect.get(Object(reference), Symbol.for("functionName"));
  return typeof name === "string" ? name : getFunctionName(Object(reference));
};

export class Deployment {
  /** The name a push's one crossing goes by, which the harnesses count. */
  static readonly PUSH = "fields:push";
  /** `fields:push`'s part the held fields take: `Heads` over the call's one record, prepared
   * and judged as `component/crossing.ts` does around a record's step, with the step's run already
   * made by the harness (`./carried.ts`). */
  static readonly #push = mutation({
    get args() {
      return { heads: headsValidator() };
    },
    get returns() {
      return headsAnsweredValidator();
    },
    handler: async (ctx, { heads }) => {
      const sent = heads.record;
      const record =
        sent === undefined
          ? undefined
          : {
              counter: sent.counter,
              ...(sent.argued === undefined ? {} : { argued: sent.argued }),
              ...(sent.declared === undefined ? {} : { declared: sent.declared }),
              wrote: Paged.decode(sent.wrote),
              held: Paged.decode(sent.held),
            };
      const born = new Rows<true>();
      for (const { table, rowId } of Paged.decode(heads.born)) born.set(table, rowId, true);
      const holds = new Heads(
        ctx,
        {
          writer: heads.writer,
          forget: heads.forget,
          members: [],
          whole: heads.whole,
          ...(heads.identity === undefined ? {} : { identity: heads.identity }),
        },
        Paged.decode(heads.places),
        record?.held ?? [],
        born,
        new Room(ctx),
      );
      const spelled = new Map(
        Paged.decode(heads.spelled).map(({ id, lineage }) => [id, lineage] as const),
      );
      const hosted = (id: string): string | undefined => spelled.get(id);
      const admissions = new Admissions(ctx, undefined, await holds.view());
      let answered: HeadsAnswer["record"];
      if (record !== undefined) {
        const prepared = await holds.prepare(record, hosted);
        if (prepared.kind === "refused") {
          const { error, held } = holds.reject(record);
          throw Unpushed.encode({ kind: "refused", counter: record.counter, error, held });
        }
        const argued = record.held.flatMap((_entry, at) => {
          const head = prepared.held[at];
          if (head?.argument === undefined || record.declared === undefined) return [];
          return [head.digest, head.unminted, head.spelled].includes(record.declared)
            ? []
            : [{ argument: head.argument, value: head.expected ?? null }];
        });
        if (argued.length > 0)
          throw Unpushed.encode(
            record.argued === true
              ? {
                  kind: "refused",
                  counter: record.counter,
                  error: {
                    code: "EMBEDDED_REJECTED",
                    reason: "its declared arguments are not its held fields' render again",
                  },
                  held: record.held.map((): HeldAnswer => ({
                    verdict: "refused",
                    code: "EMBEDDED_REJECTED",
                  })),
                }
              : { kind: "argued", counter: record.counter, values: argued },
          );
        answered = {
          counter: record.counter,
          held: Paged.encode(
            await holds.judge(record, prepared.held, record.held, record.wrote, hosted),
          ),
        };
      }
      const { landed, woken, entered } = await holds.log(admissions);
      await admissions.close();
      return {
        ...(answered === undefined ? {} : { record: answered }),
        landed,
        woken,
        entered,
      };
    },
  });

  /** What the application's push and pull take of the installation: the component's functions
   * they call, what each call holds back as it starts (a call's load, no context counted here), the
   * held fields' kind, and the room tables and a row's room, none here. */
  readonly installation: {
    readonly component: { readonly chunks: Record<string, unknown> };
    readonly loads: Loads;
    readonly kinds: ReadonlyMap<string, ReadonlyMap<string, Kind>>;
    readonly roomed: (table: string) => boolean;
    readonly room: (table: string, rowId: string, row: unknown) => unknown;
  };
  readonly #handlers = new Map<string, Registered>();
  #jobs = 0;
  /** Whether the last push's view read the stale snapshot: the view its push stood on. */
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
    for (const [name, registration] of [
      [named(Settles.ROWS), new Folds().rows],
      [Deployment.PUSH, Deployment.#push],
      ["chunks:view", view],
      ["chunks:bodies", bodies],
      ["chunks:kept", kept],
      ["chunks:drafted", drafted],
      ["chunks:hosted", hosted],
      ["chunks:status", status],
    ] as const)
      this.#handlers.set(name, registered(registration));
    const pull: unknown = Reflect.construct(Pull, [this.installation]);
    this.#handlers.set("embedded:pull", registered(Reflect.get(Object(pull), "query")));
  }

  #handler(reference: unknown): Handler {
    const name = named(reference);
    const found = this.#handlers.get(name);
    if (found === undefined) throw new EmbeddedInvariantError(`oracle: no function ${name}`);
    const component = name.startsWith("chunks:") || name.startsWith("fields:");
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
  /** {@link Snapshot}: a row as the stale snapshot at `version` holds it, as the run's stale read
   * of its rows reads it. */
  async stood(version: number, table: string, rowId: string): Promise<GenericDocument | null> {
    return await this.store.read(version, async (read) => {
      const id = read.db.normalizeId(table, rowId);
      return id === null ? null : Registry.document(await read.db.get(table, id));
    });
  }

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
          transactionLimits?: Handed;
        },
      ) => {
        const run = this.#handler(reference);
        this.calls += 1;
        if (named(reference) === "chunks:bodies") this.store.meter("further", 1);
        if (named(reference) === "chunks:view") this.stale = options?.useStaleSnapshot === true;
        const limits = options?.transactionLimits;
        if (options?.useStaleSnapshot !== true)
          return limits === undefined
            ? await run(this.ctx(ctx, stale), args)
            : await ctx.bound(limits, async () => await run(this.ctx(ctx, stale), args));
        const answer = await this.store.read(
          stale,
          async (read) => await run(this.ctx(read, stale), args),
        );
        if (named(reference) === "chunks:bodies") Deployment.#further(args, answer);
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

  /** A value `fields.push`'s returns validator admitted, as it types it. */
  static #heads(this: void, value: unknown): value is HeadsAnswer {
    return typeof value === "object" && value !== null;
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

  /** A run's one `fields:push` of the held fields it carries (`./carried.ts`), in the caller's
   * transaction behind a savepoint its throw drops, as a nested run's throw rolls it back. */
  async push(ctx: Ctx, stale: number, heads: HeadsArgs): Promise<HeadsAnswer> {
    const restore = ctx.mark();
    try {
      const answer: unknown = await this.#handler(
        makeFunctionReference<"mutation">(Deployment.PUSH),
      )(this.ctx(ctx, stale), { heads });
      if (!Deployment.#heads(answer))
        throw new EmbeddedInvariantError("oracle: fields:push answered no heads");
      return answer;
    } catch (error) {
      restore();
      throw error;
    }
  }

  /** A server mutation's write of the field, as `server/mutation.ts` calls the component's:
   * its one field's answer, or the write's `reset` or `reminting`. */
  async hosted(ctx: Ctx, stale: number, args: Record<string, unknown>): Promise<unknown> {
    const answer: unknown = await this.#handler(makeFunctionReference<"mutation">("chunks:hosted"))(
      this.ctx(ctx, stale),
      { fields: [args] },
    );
    return Array.isArray(answer) ? answer[0] : answer;
  }
}
