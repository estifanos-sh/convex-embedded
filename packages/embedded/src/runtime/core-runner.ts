import type { StoreBinding } from "../storage/binding";
import type { CallRequest } from "../storage/call";
import type { Placed, RemoteTick, StoreSchema } from "../storage/types";
import { Writer } from "../lib/writer";
import { Signal, type Source } from "../lib/signal";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { LOCAL_FUNCTION_PREFIX } from "../local/registration";
import { Answers } from "./answers";
import { Change, type Commit } from "./change";
import { replicationState, sessionState, type ConnectionFrame } from "./connection";
import { Core, type CoreOptions } from "./core";
import { Functions } from "./described";
import { STORAGE_TABLES, Uploads } from "./file";
import type { FunctionReference } from "./functions";
import type { Runner, RunnerRoute, RunMutationOptions, RunOptions } from "./runner";
import { Rows } from "./rows";
import { describe } from "./tick";
import type { Trace } from "./trace";
import { Watch, type Committed } from "./watch";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";

interface RunnerOptions extends Omit<CoreOptions, "functions"> {
  /** Where the host placed the application's installed pack (`docs/laws/engine.md`). */
  pack: Placed;
  manifest?: ConstructorParameters<typeof Functions>[1];
}

/**
 * The runner over a store whose core runs the application's functions (`crates/kernel`): each
 * call is one input the core answers once its handler ended, and each watch is a query the core
 * runs and answers, online from the deployment's copy of what it reads; what stays here is routing
 * a call to the device or the deployment, and the devtools' window into the store.
 */
export class CoreRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly turns = new Signal<number>(0);
  readonly connection = new Signal<ConnectionFrame>({});
  readonly rows: Runner["rows"];
  readonly schema: Runner["schema"];
  private readonly core: Core;
  private readonly watches: Watch;
  private readonly answers: Answers;
  private readonly uploads: Uploads;
  private readonly stops: Array<() => void>;

  private constructor(
    private readonly store: StoreBinding,
    functions: Functions,
    schema: StoreSchema,
    options: Omit<CoreOptions, "functions">,
  ) {
    const core = new Core(store, schema, { ...options, functions });
    this.core = core;
    this.trace = core.trace;
    this.local = { configured: functions.local };
    this.answers = new Answers(core);
    this.uploads = new Uploads(core);
    this.watches = new Watch(core, this.answers, (ref, detached, options) =>
      this.request("query", ref, detached, options),
    );
    this.changes = this.watches.changes;
    const rows = new Rows(core, this.watches, this.answers);
    this.rows = {
      read: (table, cursor) => rows.read(table, cursor),
      write: (table, id, fields, { provider } = {}) =>
        rows.write(table, id, fields, core.stand(provider)),
      delete: (table, id, { provider } = {}) => rows.delete(table, id, core.stand(provider)),
      clear: () => rows.clear(),
    };
    this.schema = { read: async () => [...core.schemas.values()] };
    this.stops = [
      store.calls.entered(() => this.enter()),
      store.calls.faulted((span, error) => {
        core.trace.close(core.trace.open(span, {}), error);
      }),
      store.remote.reported((status) =>
        this.connection.write({
          replication: replicationState(status),
          session: sessionState(status),
        }),
      ),
      store.remote.turned((tick) => this.turn(tick)),
    ];
  }

  /** Installs the application's pack in the store's core and reads the functions it registers. */
  static async open(
    store: StoreBinding,
    schema: StoreSchema,
    options: RunnerOptions,
  ): Promise<CoreRunner> {
    const { pack, manifest, ...rest } = options;
    await store.functions.install(pack);
    const runner = new CoreRunner(
      store,
      new Functions(await store.functions.read(), manifest),
      schema,
      rest,
    );
    store.schedule.run(runner.core.remoteEnabled);
    runner.enter();
    return runner;
  }

  /**
   * The store stands in another partition: what the runtime scoped to the partition it left is
   * let go, and every watch, which the core runs again, reads against this one.
   */
  private enter(): void {
    const { core } = this;
    core.objects.clear();
    core.trace.change("local", [...core.tables]);
  }

  /**
   * A replication turn: its count moves, the tables it changed reach the trace, and the writes it
   * settled refused reach every client.
   */
  private turn(tick: RemoteTick): void {
    this.turns.write(this.turns.get() + 1);
    if (tick.tables.length > 0) this.trace.change("remote", tick.tables);
    describe(this.trace, tick);
    const refused = tick.events.flatMap((event) =>
      event.kind === "settlement" && event.settlement.outcome === "rejected"
        ? [
            {
              mutationId: event.settlement.mutationId,
              functionName: event.settlement.functionName,
              code: event.settlement.cause?.code ?? event.settlement.code,
              message: event.settlement.cause?.message ?? event.settlement.code,
            },
          ]
        : [],
    );
    if (refused.length > 0) this.connection.write({ refused });
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    install: async (provider, source, replaces, hosted) =>
      this.partition().install(provider, source, replaces, hosted),
  };

  flush(): Promise<void> {
    return this.store.flush();
  }

  close(): void {
    for (const stop of this.stops) stop();
  }

  private partition(): StoreBinding["identity"] {
    return this.store.identity;
  }

  /** A route maps ids beside every other call; a call the application made as a provider waits for it. */
  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation",
    _options: RunOptions = {},
  ): Promise<RunnerRoute> {
    const { functions } = this.core;
    const name = Functions.address(ref);
    const local = name.startsWith(LOCAL_FUNCTION_PREFIX);
    const declared = local ? undefined : functions.declared(name);
    if (!local && functions.manifest && !declared) {
      throw new EmbeddedInvalidArgumentError(`unknown embedded function: ${name}`);
    }
    if (declared) {
      if (declared.kind !== kind)
        throw new EmbeddedInvalidArgumentError(`${Functions.describe(ref)} is not a ${kind}`);
      if (declared.visibility !== "public") {
        throw new EmbeddedInvalidArgumentError(
          `${Functions.describe(ref)} is internal and cannot be called from the public client.`,
        );
      }
      if (declared.placement === "remote") {
        return CoreRunner.hosted(await functions.hosted(this.store, args));
      }
    }
    const fn = functions.require(name);
    if (fn.kind !== kind) {
      throw new EmbeddedInvalidArgumentError(
        fn.placement === "local"
          ? `${name} is a local ${fn.kind} and cannot be called as a ${kind}.`
          : `${Functions.describe(ref)} is not a ${kind}`,
      );
    }
    return { execution: "local", placement: fn.placement === "local" ? "local" : "replicated" };
  }

  private static hosted(
    hosted: Record<string, unknown> | "pending" | "unmapped",
  ): Exclude<RunnerRoute, { execution: "local" }> {
    if (hosted === "pending") return { execution: "blocked" };
    if (hosted === "unmapped") return { execution: "unmapped" };
    return { execution: "hosted", args: hosted };
  }

  /** The request a call of `ref` is: its arguments' encoding, and what the store must stand as. */
  private request(
    kind: CallRequest["kind"],
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: RunOptions & Partial<RunMutationOptions>,
  ): CallRequest {
    const name = Functions.address(ref);
    const request: CallRequest = {
      kind,
      name,
      args: Writer.encode((out) => out.value(args)),
      stand: this.core.stand(options.provider),
      ...(options.allowInternal === true ? { internal: true } : {}),
    };
    if (kind === "mutation" && options.mutationId !== undefined) {
      if (options.receipt !== undefined)
        request.replay = { mutationId: options.mutationId, owner: options.receipt };
      if (options.pushCall !== undefined)
        request.push = {
          mutationId: options.mutationId,
          function: options.pushCall.fn,
          seed: options.pushCall.rngSeed,
        };
    }
    if (options.job !== undefined) request.job = options.job;
    return request;
  }

  async query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    const answer = await this.store.calls.call(
      this.request("query", ref, args, options),
      options.signal,
    );
    return await this.answers.value(answer);
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const answer = await this.store.calls.call(this.request("mutation", ref, args, options));
    try {
      return await this.answers.value(answer);
    } finally {
      this.watches.changes.write({ change: new Change(), source: "local" });
    }
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    const answer = await this.store.calls.call(
      this.request("action", ref, args, options),
      options.signal,
    );
    return await this.answers.value(answer, undefined, "A");
  }

  async upload(url: string, blob: Blob, _options: RunOptions = {}): Promise<{ storageId: string }> {
    const stored = await this.uploads.handle(url, blob, blob.type);
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    return stored;
  }

  rescope(key?: string): void {
    this.watches.rescope(key);
  }

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate {
    return this.watches.open(ref, args, callback, onError, options);
  }

  fresh(): Promise<Committed> {
    return this.watches.fresh();
  }
}
