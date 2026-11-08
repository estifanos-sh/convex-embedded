import { ConvexError } from "convex/values";
import type { NativeRandom } from "../engine";
import type { Kind, Registered, Registry } from "../registry";
import { Database, Writer } from "./database";
import { Disclosing } from "./disclosing";
import { Effect, Op, type Port } from "./port";
import { address, argsOf, Scheduler } from "./scheduler";
import { ActionStorage, Storage, StorageWriter } from "./storage";
import { decodeValue } from "./values";
import type { Random, Serial } from "../../../../../docs/spec/mutations/nested.yaml";

type Visibility = "public" | "internal";

/** What `ctx.runQuery` and `ctx.runMutation` take beside the arguments. */
interface NestedOptions {
  transactionLimits?: unknown;
  useStaleSnapshot?: boolean;
}

type Call = (reference: unknown, args?: unknown, options?: NestedOptions) => Promise<unknown>;

/** The nested call a run's handler began last, which its next one waits on ({@link Serial}). */
interface Turn {
  last: Promise<unknown>;
}

/** An action's call of another function: a `ConvexError` it threw is thrown here with its data. */
async function nestedCall(port: Port, argument: unknown): Promise<unknown> {
  try {
    return await port.effect(Effect.call, argument);
  } catch (error) {
    const data = error instanceof Error && "data" in error ? decodeValue(error.data) : undefined;
    if (data !== undefined) throw new ConvexError(data);
    throw error;
  }
}

/** A `ctx`'s parts, made once: each run's `ctx` is new objects holding their functions. */
interface Parts {
  reader: Database;
  writer: Writer;
  storage: Storage;
  storageWriter: StorageWriter;
  actionStorage: ActionStorage;
  scheduler: Scheduler;
  actionScheduler: Scheduler;
  getUserIdentity: () => Promise<unknown>;
  signJwt: (options: unknown) => Promise<unknown>;
  actionQuery: Call;
  actionMutation: Call;
  actionAction: Call;
  vectorSearch: () => Promise<never>;
}

/**
 * The `ctx` each kind of handler receives, as Convex's `invokeQuery`, `invokeMutation` and
 * `invokeAction` build it (`convex/server/impl/registration_impl.ts`, convex 1.48, Apache-2.0):
 * every member one port call or effect. A query's or a mutation's nested `runQuery` and
 * `runMutation` run the function here, inside the caller's run, between the port's `nest` and
 * `unnest`, which check its arguments and its result as the core checks a run's; an action's
 * calls are effects the core runs as runs of their own.
 *
 * Each run gets a `ctx` of new plain objects, as Convex's is, so a run that replaces a member
 * changes no later run's; the functions in them hold no run's state and are made once, but for
 * `runQuery` and `runMutation`, which hold the run's turn.
 */
export class Context {
  private readonly parts: Parts;
  /** What the collaborative fields each table declares, which the core answers once. */
  private declared: ReturnType<typeof Disclosing.declared> | undefined;
  /**
   * The disclosure of the run now: a query's rows build their collaborative fields on read, a
   * mutation's those a page stripped.
   */
  disclosing: Disclosing | undefined;
  private readonly metas = new Map<string, () => Record<string, unknown>>();

  constructor(
    private readonly port: Port,
    private readonly random: NativeRandom,
    private readonly registry: Registry,
    commitTs: unknown,
  ) {
    const effect =
      (kind: Kind): Call =>
      async (reference, args) =>
        await nestedCall(port, { kind, ...address(reference), args: argsOf(args) });
    this.parts = {
      reader: new Database(port, false, () => this.disclosing),
      writer: new Writer(port, commitTs, () => this.disclosing),
      storage: new Storage(port),
      storageWriter: new StorageWriter(port),
      actionStorage: new ActionStorage(port),
      scheduler: new Scheduler(port, false),
      actionScheduler: new Scheduler(port, true),
      getUserIdentity: async () => await port.read(Op.identity, {}),
      signJwt: async (options) => await port.read(Op.signJwt, options),
      actionQuery: effect("query"),
      actionMutation: effect("mutation"),
      actionAction: effect("action"),
      vectorSearch: async () => {
        throw Object.assign(
          new Error(
            "vectorSearch is not available on a device: a vector index is the deployment's.",
          ),
          { name: "ConvexEmbeddedError", code: "EMBEDDED_UNSUPPORTED" },
        );
      },
    };
  }

  /**
   * Begins a run of `registered`, ending the last one's disclosure: a query's rows disclose the
   * fields its handler reads, and a mutation's refuse a field a page stripped only when read.
   */
  begin(registered: Registered): void {
    this.disclosing?.close();
    this.disclosing = undefined;
    if (registered.kind === "action") return;
    this.declared ??= Disclosing.declared(this.port);
    if (this.declared.size === 0) return;
    this.disclosing = new Disclosing(this.port, this.declared, registered.kind === "mutation");
  }

  for(registered: Registered): object {
    const { kind, internal } = registered;
    const parts = this.parts;
    const meta = this.meta(kind, internal ? "internal" : "public");
    const auth = { getUserIdentity: parts.getUserIdentity };
    const turn: Turn = { last: Promise.resolve() };
    const runQuery: Call = (reference, args, options) =>
      this.nested(turn, "query", reference, args, options);
    if (kind === "query") {
      return {
        db: parts.reader.surface(),
        auth,
        storage: parts.storage.surface(),
        meta,
        runQuery: (reference: unknown, args?: unknown, options?: NestedOptions) => {
          if (options?.useStaleSnapshot === true) {
            throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
          }
          return runQuery(reference, args, options);
        },
      };
    }
    if (kind === "mutation") {
      return {
        db: parts.writer.surface(),
        auth: { getUserIdentity: parts.getUserIdentity, signJwt: parts.signJwt },
        storage: parts.storageWriter.surface(),
        scheduler: parts.scheduler.surface(),
        meta,
        runQuery,
        runMutation: (reference: unknown, args?: unknown, options?: NestedOptions) =>
          this.nested(turn, "mutation", reference, args, options),
      };
    }
    return {
      auth,
      storage: parts.actionStorage.surface(),
      scheduler: parts.actionScheduler.surface(),
      meta,
      runQuery: parts.actionQuery,
      runMutation: parts.actionMutation,
      runAction: parts.actionAction,
      vectorSearch: parts.vectorSearch,
    };
  }

  /** `ctx.meta` of a kind and visibility: a new object a run, its functions made once. */
  private meta(kind: Kind, visibility: Visibility): Record<string, unknown> {
    const key = `${kind} ${visibility}`;
    let make = this.metas.get(key);
    if (make === undefined) {
      const port = this.port;
      const getFunctionMetadata = async () => {
        const found = await port.read(Op.functionMetadata, {});
        const fields = typeof found === "object" && found !== null ? found : {};
        const name: unknown = Reflect.get(fields, "name");
        const componentPath: unknown = Reflect.get(fields, "componentPath");
        return { name, componentPath, type: kind, visibility };
      };
      const getDeploymentMetadata = async () => await port.read(Op.deploymentMetadata, {});
      const getRequestMetadata = async () => await port.read(Op.requestMetadata, {});
      const getTransactionMetrics = async () => await port.read(Op.transactionMetrics, {});
      const getSnapshotTs = () => port.sync(Op.snapshot, {});
      make =
        kind === "action"
          ? () => ({ getFunctionMetadata, getDeploymentMetadata, getRequestMetadata })
          : kind === "query"
            ? () => ({
                getFunctionMetadata,
                getTransactionMetrics,
                getDeploymentMetadata,
                getSnapshotTs,
              })
            : () => ({
                getFunctionMetadata,
                getTransactionMetrics,
                getDeploymentMetadata,
                getRequestMetadata,
                getSnapshotTs,
              });
      this.metas.set(key, make);
    }
    return make();
  }

  /**
   * A nested query or mutation, run inside the caller's: the port checks the call and answers
   * the function's name and checked arguments, the handler runs with a `ctx` of its own kind,
   * and the port checks its result, or rolls back its writes when it throws ({@link Random}),
   * each call of a run begun once the one before it settled ({@link Serial}).
   */
  private nested(
    turn: Turn,
    kind: Kind,
    reference: unknown,
    args: unknown,
    options: NestedOptions | undefined,
  ): Promise<unknown> {
    const call = turn.last.then(async () => await this.begun(kind, reference, args, options));
    turn.last = call.then(
      () => undefined,
      () => undefined,
    );
    return call;
  }

  private async begun(
    kind: Kind,
    reference: unknown,
    args: unknown,
    options: NestedOptions | undefined,
  ): Promise<unknown> {
    const where = address(reference);
    if (!("name" in where)) return await this.call(kind, where, argsOf(args), options);
    // An application function runs on a generator its caller's next draw seeds, as the
    // deployment's replay of the caller seeds its nested call.
    const caller = this.random.enter();
    try {
      return await this.call(kind, where, argsOf(args), options);
    } finally {
      this.random.leave(caller);
    }
  }

  private async call(
    kind: Kind,
    where: Record<string, unknown>,
    args: unknown,
    options: NestedOptions | undefined,
  ): Promise<unknown> {
    const started = this.port.sync(Op.nest, {
      kind,
      ...where,
      args,
      useStaleSnapshot: options?.useStaleSnapshot === true,
      ...(options?.transactionLimits === undefined
        ? {}
        : { transactionLimits: options.transactionLimits }),
    });
    const fields = typeof started === "object" && started !== null ? started : {};
    const name: unknown = Reflect.get(fields, "name");
    const checked: unknown = Reflect.get(fields, "args");
    if (typeof name !== "string") throw new TypeError("The port answered no function name.");
    let result: unknown;
    try {
      const registered = this.registry.resolve(name);
      const restoring = Reflect.get(fields, "restore") === true;
      if (restoring) await this.displace(checked);
      result = await registered.handler(this.for(registered), checked);
      if (restoring && Reflect.get(Object(result), "origin") === "rejected")
        result = this.port.sync(Op.revision, { step: "refused", revision: result });
    } catch (error) {
      this.port.sync(Op.rewind, {});
      throw error;
    }
    return this.port.sync(Op.unnest, { result: result === undefined ? null : result });
  }

  /**
   * Every restore keeps the row it overwrites when the two differ, a refused write's included, so
   * a restore is undone by restoring that copy.
   */
  private async displace(restore: unknown): Promise<void> {
    const held = await this.call("query", { reference: `${EMBEDDED}/get` }, restore, undefined);
    const table: unknown = Reflect.get(Object(restore), "table");
    const rowId: unknown = Reflect.get(Object(restore), "rowId");
    const retain = this.port.sync(Op.revision, { step: "held", table, rowId, held });
    if (retain !== null)
      await this.call("mutation", { reference: `${EMBEDDED}/retain` }, retain, undefined);
  }
}

/** The path Convex's component reference proxy gives the embedded component's `rev` module. */
const EMBEDDED = "_reference/childComponent/embedded/rev";
