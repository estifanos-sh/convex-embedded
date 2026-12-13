import { ConvexError } from "convex/values";
import type { NativeRandom } from "../engine";
import type { Kind, Registered, Registry } from "../registry";
import { Database, Writer } from "./database";
import { Disclosed } from "./disclosed";
import { Effect, Op, type Port } from "./port";
import { address, argsOf, Scheduler } from "./scheduler";
import { ActionStorage, Storage, StorageWriter } from "./storage";
import { Turn } from "./turn";
import { decodeValue } from "./values";
import type { Random, Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Principal } from "../../../../../docs/spec/sync/auth/partitions.yaml";
import type { Nested, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Accessors, Unbuilt } from "../../../../../docs/spec/fields/disclosure.yaml";
import type { Opened } from "../../../../../docs/spec/fields/sealed.yaml";

type Visibility = "public" | "internal";

/** {@link Nested} */
interface NestedOptions {
  transactionLimits?: unknown;
  useStaleSnapshot?: boolean;
}

type Call = (reference: unknown, args?: unknown, options?: NestedOptions) => Promise<unknown>;

/** {@link Nested} */
async function nestedCall(port: Port, argument: unknown): Promise<unknown> {
  try {
    return await port.effect(Effect.call, argument);
  } catch (error) {
    const data = error instanceof Error && "data" in error ? decodeValue(error.data) : undefined;
    if (data !== undefined) throw new ConvexError(data);
    throw error;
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
  vectorSearch: () => Promise<never>;
}

/** {@link Surfaced} */
export class Context {
  private readonly parts: Parts;
  /** {@link Accessors} {@link Unbuilt} */
  private declared: ReturnType<typeof Disclosed.declared> | undefined;
  /** {@link Accessors} {@link Unbuilt} */
  disclosing: Disclosed | undefined;
  private readonly disclosed = (): Disclosed | undefined => this.disclosing;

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

  /** {@link Accessors} {@link Unbuilt} */
  begin(registered: Registered): void {
    this.disclosing?.close();
    this.disclosing = undefined;
    if (registered.kind === "action") return;
    this.declared ??= Disclosed.declared(this.port);
    if (this.declared.size === 0) return;
    this.disclosing = new Disclosed(this.port, this.declared, registered.kind === "mutation");
  }

  for(registered: Registered, depth = 0): object {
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
    const turn = new Turn(this.port, depth);
    const runQuery: Call = (reference, args, options) =>
      this.nested(turn, "query", reference, args, options);
    if (kind === "query") {
      return {
        db: new Database(turn, false, this.disclosed).surface(),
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
    return {
      db: new Writer(turn, this.commitTs, this.disclosed).surface(),
      auth: { getUserIdentity: parts.getUserIdentity, signJwt: parts.signJwt },
      storage: new StorageWriter(turn).surface(),
      scheduler: new Scheduler(turn, false).surface(),
      meta: meta(turn, kind, visibility),
      runQuery,
      runMutation: (reference: unknown, args?: unknown, options?: NestedOptions) =>
        this.nested(turn, "mutation", reference, args, options),
      open: async (inputs: unknown, compute: unknown) => await open(turn, inputs, compute),
    };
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
    return turn.queue(async () => await this.begun(kind, where, checked, options, seed, depth));
  }

  /** {@link Random} */
  private begun(
    kind: Kind,
    where: Record<string, unknown>,
    args: unknown,
    options: NestedOptions | undefined,
    seed: number | undefined,
    depth: number,
  ): Promise<unknown> {
    if (seed === undefined) return this.call(kind, where, args, options, depth);
    const caller = this.random.enter(seed);
    try {
      return this.call(kind, where, args, options, depth);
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
      if (restoring) await this.displace(checked, depth + 1);
      result = await registered.handler(this.for(registered, depth), checked);
      if (restoring && Reflect.get(Object(result), "origin") === "rejected")
        result = this.port.sync(Op.revision, { step: "refused", revision: result });
    } catch (error) {
      this.port.sync(Op.rewind, {});
      throw error;
    }
    return this.port.sync(Op.unnest, { result: result === undefined ? null : result });
  }

  /** {@link Nested} */
  private async displace(restore: unknown, depth: number): Promise<void> {
    const held = await this.call(
      "query",
      { reference: `${EMBEDDED}/get` },
      restore,
      undefined,
      depth,
    );
    const table: unknown = Reflect.get(Object(restore), "table");
    const rowId: unknown = Reflect.get(Object(restore), "rowId");
    const retain = this.port.sync(Op.revision, { step: "held", table, rowId, held });
    if (retain !== null)
      await this.call("mutation", { reference: `${EMBEDDED}/retain` }, retain, undefined, depth);
  }
}

/** {@link Opened} */
async function open(port: Port, inputs: unknown, compute: unknown): Promise<unknown> {
  if (!Array.isArray(inputs) || typeof compute !== "function")
    throw new TypeError("ctx.open takes an array of values and a function over them.");
  const opened: unknown = port.sync(Op.open, { inputs });
  const value: unknown = Reflect.apply(compute, undefined, [opened]);
  return port.sync(Op.opened, { value: value === undefined ? null : value });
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
