import type { StoreBinding } from "../storage/binding";
import type { CallRequest } from "../storage/call";
import type { RemoteIdentity, RemoteQueryRefusal, StoreSchema } from "../storage/types";
import { Writer } from "../lib/writer";
import { Signal, type Source } from "../lib/signal";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { LOCAL_FUNCTION_PREFIX } from "../local/internal";
import { Answers } from "./answers";
import { Change, type Commit } from "./change";
import { Core, type CoreOptions } from "./core";
import { Functions } from "./described";
import { STORAGE_TABLES, Uploads } from "./file";
import type { FunctionReference } from "./functions";
import type { Runner, RunnerRoute, RunMutationOptions, RunOptions } from "./runner";
import { Rows } from "./rows";
import type { Trace } from "./trace";
import { Watch, type Committed } from "./watch";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";

interface RunnerOptions extends Omit<CoreOptions, "functions"> {
  /** The application's pack: its functions as QuickJS bytecode. */
  pack: Uint8Array;
  /** The ICU data file the host installed: a path natively, an OPFS file's name in a browser. */
  data: string;
  manifest?: ConstructorParameters<typeof Functions>[1];
}

/**
 * The runner over a store whose core runs the application's functions (`crates/device`): each
 * call is one input the core answers once its handler ended, and each watch is a query the core
 * runs and answers; what stays here is routing a call to the device or the deployment, the hosted
 * copies a watch may answer from, and the devtools' window into the store.
 */
export class CoreRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly turns = new Signal<number>(0);
  readonly rows: Runner["rows"];
  readonly schema: Runner["schema"];
  private readonly core: Core;
  private readonly watches: Watch;
  private readonly answers: Answers;
  private readonly uploads: Uploads;
  private readonly wakes = new Signal<void>(undefined);
  private readonly partitions = new Signal<string>("");
  private readonly entered: () => void;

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
    this.entered = store.calls.entered((key) => {
      this.enter(key);
      this.partitions.write(key);
    });
  }

  /** Installs the application's pack in the store's core and reads the functions it registers. */
  static async open(
    store: StoreBinding,
    schema: StoreSchema,
    options: RunnerOptions,
  ): Promise<CoreRunner> {
    const { pack, data, manifest, ...rest } = options;
    const moduleGraphHash = rest.moduleGraphHash ?? schema.hash ?? "local";
    await store.functions.install(pack, schema.hash ?? "local", moduleGraphHash, data);
    const runner = new CoreRunner(
      store,
      new Functions(await store.functions.read(), manifest),
      schema,
      rest,
    );
    store.schedule.run(runner.core.remoteEnabled);
    runner.enter((await runner.partition().read()).identityKey);
    return runner;
  }

  /**
   * The store stands in partition `key`: what the runtime scoped to the partition it left is let
   * go, and every watch, which the core runs again, reads against this one.
   */
  private enter(key: string): void {
    const { core } = this;
    core.objects.clear();
    this.watches.entered();
    core.trace.change("local", [...core.tables]);
    void key;
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    install: async (provider, source, replaces, hosted) =>
      this.partition().install(provider, source, replaces, hosted),
  };

  readonly remote: NonNullable<Runner["remote"]> = {
    identity: {
      read: () => this.negotiate(),
      claim: async () => this.negotiate(),
    },
    scope: { write: () => this.watches.publish(true) },
    wake: this.wakes as Source<void>,
    partition: this.partitions,
    connected: (replication) => this.watches.connect(replication),
  };

  flush(): Promise<void> {
    return this.store.flush();
  }

  close(): void {
    this.entered();
    this.watches.close();
  }

  private negotiate(): Promise<RemoteIdentity> {
    return this.store.remote.identity();
  }

  private partition(): StoreBinding["identity"] {
    return this.store.identity;
  }

  /** A route maps ids beside every other call; a call the application made as a provider waits for it. */
  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
    _options: RunOptions = {},
  ): Promise<RunnerRoute> {
    const { functions } = this.core;
    const name = Functions.address(ref);
    if (kind !== "action") {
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
    return CoreRunner.hosted(await functions.hosted(this.store, args));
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
      if (options.pushCall !== undefined) this.wakes.write();
    }
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    const answer = await this.store.calls.call(
      this.request("action", ref, args, options),
      options.signal,
    );
    return await this.answers.value(answer);
  }

  async upload(url: string, blob: Blob, _options: RunOptions = {}): Promise<{ storageId: string }> {
    const stored = await this.uploads.handle(url, blob, blob.type);
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    this.wakes.write();
    return stored;
  }

  invalidate(changedTables: string[], source: Parameters<Runner["invalidate"]>[1]): void {
    if (!changedTables.length) return;
    this.core.trace.change(source, changedTables);
    this.watches.invalidate(Change.wholesale(changedTables), source);
  }

  rerun(keys: string[], refusals: readonly RemoteQueryRefusal[] = []): void {
    void this.watches.rerunResults(keys, refusals);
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
