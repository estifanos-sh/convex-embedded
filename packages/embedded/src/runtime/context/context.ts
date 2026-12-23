import type { JSONValue } from "convex/values";

import { LIMITS } from "../../lib/limits";
import { errors } from "../chunks";
import type { NativeRandom, NativeText } from "../engine";
import type { Kind, Registered, Registry } from "../registry";
import { Database, Writer } from "./database";
import { required, VectorFilterBuilder } from "./expression";
import type { Handouts } from "./handouts";
import { Effect, Op, type Port } from "./port";
import { address, Scheduler } from "./scheduler";
import { ActionStorage, Storage, StorageWriter } from "./storage";
import { Turn } from "./turn";
import type { Ported } from "../ported";
import { called, captured, limited, present, sized, staled } from "./values";
import type { Random, Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Principal } from "../../../../../docs/spec/sync/auth/partitions.yaml";
import type { Nested, Spelled, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Opened } from "../../../../../docs/spec/fields/sealed.yaml";
import type { Rethrown } from "../../../../../docs/spec/errors/codes.yaml";
import type { Unreturned } from "../../../../../docs/spec/sync/pages.yaml";

type Visibility = "public" | "internal";

/** {@link Nested} */
interface NestedOptions {
  transactionLimits?: object;
  useStaleSnapshot?: boolean;
}

/** {@link Spelled} */
type Sent = { args: JSONValue } | { size: number };

type Call = (reference: unknown, args?: unknown, options?: NestedOptions) => Promise<unknown>;

/** {@link Nested} {@link Rethrown} */
async function nestedCall(port: Port, argument: JSONValue): Promise<unknown> {
  try {
    return await port.effect(Effect.call, argument);
  } catch (error) {
    throw errors().rethrown(error);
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
    private readonly port: Ported,
    private readonly natives: { random: NativeRandom; text: Pick<NativeText, "size"> },
    private readonly registry: Registry,
    private readonly commitTs: unknown,
  ) {
    const effect =
      (kind: Kind): Call =>
      async (reference, args) =>
        await nestedCall(port, { kind, ...address(reference), args: called(args) });
    this.parts = {
      actionStorage: new ActionStorage(port),
      actionScheduler: new Scheduler(port, true),
      getUserIdentity: async () => await port.read(Op.identity, {}),
      signJwt: async (options) => await port.read(Op.signJwt, captured(options)),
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
          table: captured(tableName),
          index: captured(indexName),
          vector: captured(vector),
          ...(limit === undefined ? {} : { limit: captured(limit) }),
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
    const turn = new Turn(this.port, depth, handouts, registered.placement === "replicated");
    const runQuery: Call = (reference, args, options) => {
      const stale = staled(kind, options);
      return this.nested(turn, "query", reference, args, options?.transactionLimits, stale);
    };
    if (kind === "query") {
      return {
        db: new Database(turn, false).surface(),
        auth,
        storage: new Storage(turn).surface(),
        meta: meta(turn, kind, visibility),
        runQuery,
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
        this.nested(turn, "mutation", reference, args, options?.transactionLimits, false),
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
    limits: object | undefined,
    stale: boolean,
  ): Promise<unknown> {
    let where: Record<string, JSONValue>;
    let call: string;
    try {
      const given = called(args);
      where = address(reference);
      const options = { useStaleSnapshot: stale, ...limited(limits) };
      call = this.spelled(kind, where, this.sent(turn, where, given), options);
    } catch (error) {
      return Promise.reject(error);
    }
    const seed =
      "name" in where ? new DataView(this.natives.random.bytes(4)).getUint32(0, true) : undefined;
    const depth = turn.depth + 1;
    return turn.queue(async () => await this.begun(call, seed, depth, turn.handouts));
  }

  /** {@link Spelled} */
  private sent(turn: Turn, where: Record<string, JSONValue>, args: JSONValue): Sent {
    if (!turn.limited || !("name" in where)) return { args };
    const size = 2 + sized(args, this.natives.text);
    return size > LIMITS.functionArgumentBytes ? { size } : { args };
  }

  /** {@link Serial} {@link Spelled} */
  private spelled(
    kind: Kind,
    where: Record<string, JSONValue>,
    sent: Sent,
    options: NestedOptions,
  ): string {
    return this.port.spelled({
      kind,
      ...where,
      ...sent,
      useStaleSnapshot: options.useStaleSnapshot === true,
      ...(options.transactionLimits === undefined
        ? {}
        : { transactionLimits: captured(options.transactionLimits) }),
    });
  }

  /** {@link Random} */
  private begun(
    call: string,
    seed: number | undefined,
    depth: number,
    handouts: Handouts | undefined,
  ): Promise<unknown> {
    if (seed === undefined) return this.call(call, depth, handouts);
    const caller = this.natives.random.enter(seed);
    try {
      return this.call(call, depth, handouts);
    } finally {
      this.natives.random.leave(caller);
    }
  }

  private async call(
    call: string,
    depth: number,
    handouts: Handouts | undefined,
  ): Promise<unknown> {
    const started = this.port.native.sync(Op.nest, call);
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
        result = this.port.sync(Op.revision, { step: "refused", revision: captured(result) });
    } catch (error) {
      this.port.sync(Op.rewind, {});
      throw error;
    }
    return this.port.sync(Op.unnest, { result: captured(result === undefined ? null : result) });
  }

  /** {@link Nested} */
  private async displace(
    restore: unknown,
    depth: number,
    handouts: Handouts | undefined,
  ): Promise<void> {
    const held = await this.call(
      this.spelled("query", { reference: `${EMBEDDED}/get` }, { args: captured(restore) }, {}),
      depth,
      handouts,
    );
    const table: unknown = Reflect.get(Object(restore), "table");
    const rowId: unknown = Reflect.get(Object(restore), "rowId");
    const retain = this.port.sync(Op.revision, {
      step: "held",
      ...present("table", table),
      ...present("rowId", rowId),
      held: captured(held),
    });
    if (retain !== null)
      await this.call(
        this.spelled(
          "mutation",
          { reference: `${EMBEDDED}/retain` },
          { args: captured(retain) },
          {},
        ),
        depth,
        handouts,
      );
  }
}

/** {@link Opened} */
async function open(port: Port, inputs: unknown, compute: unknown): Promise<unknown> {
  const listed = Array.isArray(inputs) && typeof compute === "function";
  const answered: unknown = port.sync(Op.open, {
    inputs: listed
      ? Array.from(inputs, (input: unknown) =>
          input instanceof ArrayBuffer ? captured(input) : null,
        )
      : null,
  });
  if (!listed) return answered;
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
  return port.sync(Op.opened, { value: captured(plain) });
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
