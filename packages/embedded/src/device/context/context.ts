import type { Kind, Registered, Registry } from "../registry";
import { Database, Writer } from "./database";
import { Effect, Op, type Port } from "./port";
import { address, argsOf, Scheduler } from "./scheduler";
import { Storage, StorageWriter } from "./storage";

type Visibility = "public" | "internal";

/** What `ctx.runQuery` and `ctx.runMutation` take beside the arguments. */
interface NestedOptions {
  transactionLimits?: unknown;
  useStaleSnapshot?: boolean;
}

type Call = (reference: unknown, args?: unknown, options?: NestedOptions) => Promise<unknown>;

/** A `ctx`'s parts, made once: each run's `ctx` is new objects holding their functions. */
interface Parts {
  reader: Database;
  writer: Writer;
  storage: Storage;
  storageWriter: StorageWriter;
  scheduler: Scheduler;
  actionScheduler: Scheduler;
  getUserIdentity: () => Promise<unknown>;
  runQuery: Call;
  runQueryFromQuery: Call;
  runMutation: Call;
  actionQuery: Call;
  actionMutation: Call;
  actionAction: Call;
  vectorSearch: () => Promise<never>;
}

/**
 * The `ctx` each kind of handler receives, as Convex's `invokeQuery`, `invokeMutation` and
 * `invokeAction` build it (`convex/server/impl/registration_impl.ts`, convex 1.47, Apache-2.0):
 * every member one port call or effect. A query's or a mutation's nested `runQuery` and
 * `runMutation` run the function here, inside the caller's run, between the port's `nest` and
 * `unnest`, which check its arguments and its result as the core checks a run's; an action's
 * calls are effects the core runs as runs of their own.
 *
 * Each run gets a `ctx` of new plain objects, as Convex's is, so a run that replaces a member
 * changes no later run's; the functions in them hold no run's state and are made once.
 */
export class Context {
  private readonly parts: Parts;
  private readonly metas = new Map<string, () => Record<string, unknown>>();

  constructor(
    private readonly port: Port,
    private readonly registry: Registry,
    commitTs: unknown,
  ) {
    const effect =
      (kind: Kind): Call =>
      async (reference, args) =>
        await port.effect(Effect.call, { kind, ...address(reference), args: argsOf(args) });
    this.parts = {
      reader: new Database(port),
      writer: new Writer(port, commitTs),
      storage: new Storage(port),
      storageWriter: new StorageWriter(port),
      scheduler: new Scheduler(port, false),
      actionScheduler: new Scheduler(port, true),
      getUserIdentity: async () => await port.read(Op.identity, {}),
      runQuery: (reference, args, options) => this.nested("query", reference, args, options),
      runQueryFromQuery: (reference, args, options) => {
        if (options?.useStaleSnapshot === true) {
          throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
        }
        return this.nested("query", reference, args, options);
      },
      runMutation: (reference, args, options) => this.nested("mutation", reference, args, options),
      actionQuery: effect("query"),
      actionMutation: effect("mutation"),
      actionAction: effect("action"),
      vectorSearch: async () => {
        throw new Error("vectorSearch is not available on a device.");
      },
    };
  }

  for(registered: Registered): object {
    const { kind, internal } = registered;
    const parts = this.parts;
    const meta = this.meta(kind, internal ? "internal" : "public");
    const auth = { getUserIdentity: parts.getUserIdentity };
    if (kind === "query") {
      return {
        db: parts.reader.surface(),
        auth,
        storage: parts.storage.surface(),
        meta,
        runQuery: parts.runQueryFromQuery,
      };
    }
    if (kind === "mutation") {
      return {
        db: parts.writer.surface(),
        auth,
        storage: parts.storageWriter.surface(),
        scheduler: parts.scheduler.surface(),
        meta,
        runQuery: parts.runQuery,
        runMutation: parts.runMutation,
      };
    }
    return {
      auth,
      storage: parts.storageWriter.surface(),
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
   * and the port checks its result, or rolls back its writes when it throws.
   */
  private async nested(
    kind: Kind,
    reference: unknown,
    args: unknown,
    options: NestedOptions | undefined,
  ): Promise<unknown> {
    const started = this.port.sync(Op.nest, {
      kind,
      ...address(reference),
      args: argsOf(args),
      useStaleSnapshot: options?.useStaleSnapshot === true,
    });
    const fields = typeof started === "object" && started !== null ? started : {};
    const name: unknown = Reflect.get(fields, "name");
    const checked: unknown = Reflect.get(fields, "args");
    if (typeof name !== "string") throw new TypeError("The port answered no function name.");
    let result: unknown;
    try {
      const registered = this.registry.resolve(name);
      result = await registered.handler(this.for(registered), checked);
    } catch (error) {
      this.port.sync(Op.rewind, {});
      throw error;
    }
    return this.port.sync(Op.unnest, { result: result === undefined ? null : result });
  }
}
