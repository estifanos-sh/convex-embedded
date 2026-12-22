import { ConvexError, type Value } from "convex/values";
import type { NativeRandom } from "../engine";
import type { Kind, Registered, Registry } from "../registry";
import { Database, Writer } from "./database";
import { required, VectorFilterBuilder } from "./expression";
import type { Handouts } from "./handouts";
import { Effect, Op, type Port } from "./port";
import { address, argsOf, Scheduler } from "./scheduler";
import { ActionStorage, Storage, StorageWriter } from "./storage";
import { Turn } from "./turn";
import { decodeValue } from "./values";
import type { Random, Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Principal } from "../../../../../docs/spec/sync/auth/partitions.yaml";
import type { Nested, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Opened } from "../../../../../docs/spec/fields/sealed.yaml";
import type { Rethrown } from "../../../../../docs/spec/errors/codes.yaml";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";

type Visibility = "public" | "internal";

/** {@link Nested} */
interface NestedOptions {
  transactionLimits?: unknown;
  useStaleSnapshot?: boolean;
}

type Call = (reference: unknown, args?: unknown, options?: NestedOptions) => Promise<unknown>;

/** {@link Nested} {@link Rethrown} */
async function nestedCall(port: Port, argument: unknown): Promise<unknown> {
  try {
    return await port.effect(Effect.call, argument);
  } catch (error) {
    const data = error instanceof Error && "data" in error ? decodeValue(error.data) : undefined;
    if (data === undefined || !(error instanceof Error)) throw error;
    if (error.message === "ConvexError") throw new ConvexError(data);
    const rethrown = new ConvexError<Value>(error.message);
    rethrown.data = data;
    throw rethrown;
  }
}

/** {@link Surfaced} */
interface Parts {
  actionStorage: ActionStorage;
  actionScheduler: Scheduler;
  getUserIdentity: () => Promise<unknown>;
  signJwt: (options: unknown) => Promise<unknown>;
  actionQuery: Call;
  actionMutation: Call;
  actionAction: Call;
  vectorSearch: (tableName: unknown, indexName: unknown, query: unknown) => Promise<unknown>;
}

/** {@link Surfaced} */
export class Context {
  private readonly parts: Parts;

  constructor(
    private readonly port: Port,
    private readonly random: NativeRandom,
    private readonly registry: Registry,
    private readonly commitTs: unknown,
  ) {
    const effect =
      (kind: Kind): Call =>
      async (reference, args) =>
        await nestedCall(port, { kind, ...address(reference), args: argsOf(args) });
    this.parts = {
      actionStorage: new ActionStorage(port),
      actionScheduler: new Scheduler(port, true),
      getUserIdentity: async () => await port.read(Op.identity, {}),
      signJwt: async (options) => await port.read(Op.signJwt, options),
      actionQuery: effect("query"),
      actionMutation: effect("mutation"),
      actionAction: effect("action"),
      vectorSearch: async (tableName, indexName, query) => {
        required(tableName, 1, "vectorSearch", "tableName");
        required(indexName, 2, "vectorSearch", "indexName");
        required(query, 3, "vectorSearch", "query");
        const { vector, limit, filter } = Object(query);
        if (!Array.isArray(vector) || vector.length === 0) {
          throw new Error("`vector` must be a non-empty Array in vectorSearch");
        }
        return await port.effect(Effect.vectorSearch, {
          table: tableName,
          index: indexName,
          vector,
          limit,
          filter: filter ? VectorFilterBuilder.serialize(filter(new VectorFilterBuilder())) : null,
        });
      },
    };
  }

  /** {@link Unreturned} */
  for(registered: Registered, depth = 0, handouts?: Handouts): object {
    const { kind, internal } = registered;
    const parts = this.parts;
    const visibility = internal ? "internal" : "public";
    const auth = { getUserIdentity: parts.getUserIdentity };
    if (kind === "action") {
      return {
        auth,
        storage: parts.actionStorage.surface(),
        scheduler: parts.actionScheduler.surface(),
        meta: meta(this.port, kind, visibility),
        runQuery: parts.actionQuery,
        runMutation: parts.actionMutation,
        runAction: parts.actionAction,
        vectorSearch: parts.vectorSearch,
      };
    }
    const turn = new Turn(this.port, depth, handouts);
    const runQuery: Call = (reference, args, options) =>
      this.nested(turn, "query", reference, args, options);
    if (kind === "query") {
      return {
        db: new Database(turn, false).surface(),
        auth,
        storage: new Storage(turn).surface(),
        meta: meta(turn, kind, visibility),
        runQuery: (reference: unknown, args?: unknown, options?: NestedOptions) => {
          if (options?.useStaleSnapshot === true) {
            throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
          }
          return runQuery(reference, args, options);
        },
      };
    }
    const surface = {
      db: new Writer(turn, this.commitTs).surface(),
      auth: { getUserIdentity: parts.getUserIdentity, signJwt: parts.signJwt },
      storage: new StorageWriter(turn).surface(),
      scheduler: new Scheduler(turn, false).surface(),
      meta: meta(turn, kind, visibility),
      runQuery,
      runMutation: (reference: unknown, args?: unknown, options?: NestedOptions) =>
        this.nested(turn, "mutation", reference, args, options),
    };
    return Object.defineProperty(surface, "open", {
      value: async (inputs: unknown, compute: unknown) => await open(turn, inputs, compute),
      enumerable: false,
    });
  }

  /** {@link Nested} {@link Principal} {@link Random} {@link Serial} */
  private nested(
    turn: Turn,
    kind: Kind,
    reference: unknown,
    args: unknown,
    options: NestedOptions | undefined,
  ): Promise<unknown> {
    let where: Record<string, unknown>;
    let checked: unknown;
    try {
      where = address(reference);
      checked = argsOf(args);
    } catch (error) {
      return Promise.reject(error);
    }
    const seed =
      "name" in where ? new DataView(this.random.bytes(4)).getUint32(0, true) : undefined;
    const depth = turn.depth + 1;
    return turn.queue(
      async () => await this.begun(kind, where, checked, options, seed, depth, turn.handouts),
    );
  }

  /** {@link Random} */
  private begun(
    kind: Kind,
    where: Record<string, unknown>,
    args: unknown,
    options: NestedOptions | undefined,
    seed: number | undefined,
    depth: number,
    handouts: Handouts | undefined,
  ): Promise<unknown> {
    if (seed === undefined) return this.call(kind, where, args, options, depth, handouts);
    const caller = this.random.enter(seed);
    try {
      return this.call(kind, where, args, options, depth, handouts);
    } finally {
      this.random.leave(caller);
    }
  }

  private async call(
    kind: Kind,
    where: Record<string, unknown>,
    args: unknown,
    options: NestedOptions | undefined,
    depth: number,
    handouts: Handouts | undefined,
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
    if ("answered" in fields) return Reflect.get(fields, "answered");
    const name: unknown = Reflect.get(fields, "name");
    const checked: unknown = Reflect.get(fields, "args");
    if (typeof name !== "string") throw new TypeError("The port answered no function name.");
    let result: unknown;
    try {
      const registered = this.registry.resolve(name);
      const restoring = Reflect.get(fields, "restore") === true;
      if (restoring) await this.displace(checked, depth + 1, handouts);
      const from = handouts?.length ?? 0;
      result = await registered.handler(this.for(registered, depth, handouts), checked);
      handouts?.revised(name, result, from);
      if (restoring && Reflect.get(Object(result), "origin") === "rejected")
        result = this.port.sync(Op.revision, { step: "refused", revision: result });
    } catch (error) {
      this.port.sync(Op.rewind, {});
      throw error;
    }
    return this.port.sync(Op.unnest, { result: result === undefined ? null : result });
  }

  /** {@link Nested} */
  private async displace(
    restore: unknown,
    depth: number,
    handouts: Handouts | undefined,
  ): Promise<void> {
    const held = await this.call(
      "query",
      { reference: `${EMBEDDED}/get` },
      restore,
      undefined,
      depth,
      handouts,
    );
    const table: unknown = Reflect.get(Object(restore), "table");
    const rowId: unknown = Reflect.get(Object(restore), "rowId");
    const retain = this.port.sync(Op.revision, { step: "held", table, rowId, held });
    if (retain !== null)
      await this.call(
        "mutation",
        { reference: `${EMBEDDED}/retain` },
        retain,
        undefined,
        depth,
        handouts,
      );
  }
}

/** {@link Opened} */
async function open(port: Port, inputs: unknown, compute: unknown): Promise<unknown> {
  if (!Array.isArray(inputs) || typeof compute !== "function")
    throw new TypeError("ctx.open takes an array of values and a function over them.");
  const answered: unknown = port.sync(Op.open, {
    inputs: Array.from(inputs, (input: unknown) => (input instanceof ArrayBuffer ? input : null)),
  });
  const opened: unknown = Reflect.get(Object(answered), "opened");
  const sealed = Reflect.get(Object(answered), "sealed") === true;
  const handed = inputs.some((input: unknown) => input instanceof ArrayBuffer)
    ? Array.from(inputs, (input: unknown, at) =>
        input instanceof ArrayBuffer && Array.isArray(opened) ? opened[at] : input,
      )
    : inputs;
  const value: unknown = Reflect.apply(compute, undefined, [handed]);
  const plain = value === undefined ? null : value;
  if (!sealed) {
    port.sync(Op.opened, { value: null });
    return plain;
  }
  return port.sync(Op.opened, { value: plain });
}

/** {@link Serial} */
function meta(port: Port, kind: Kind, visibility: Visibility): Record<string, unknown> {
  const getFunctionMetadata = async () => {
    const found = await port.read(Op.functionMetadata, {});
    const fields = typeof found === "object" && found !== null ? found : {};
    const name: unknown = Reflect.get(fields, "name");
    const componentPath: unknown = Reflect.get(fields, "componentPath");
    return { name, componentPath, type: kind, visibility };
  };
  const getDeploymentMetadata = async () => await port.read(Op.deploymentMetadata, {});
  const getRequestMetadata = async () => await port.read(Op.requestMetadata, {});
  if (kind === "action") return { getFunctionMetadata, getDeploymentMetadata, getRequestMetadata };
  const getTransactionMetrics = async () => await port.read(Op.transactionMetrics, {});
  const getSnapshotTs = () => port.sync(Op.snapshot, {});
  return kind === "query"
    ? { getFunctionMetadata, getTransactionMetrics, getDeploymentMetadata, getSnapshotTs }
    : {
        getFunctionMetadata,
        getTransactionMetrics,
        getDeploymentMetadata,
        getRequestMetadata,
        getSnapshotTs,
      };
}

/** {@link Nested} */
const EMBEDDED = "_reference/childComponent/embedded/rev";
