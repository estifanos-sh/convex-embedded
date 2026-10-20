import type { Value } from "convex/values";
import type { StoreBinding } from "../storage/binding";
import { Setup } from "../storage/setup";
import type { Placed, StoreSchema } from "../storage/types";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { storeReopen } from "../lib/error";
import { EmbeddedClient, type ClientState, type EmbeddedClientOptions } from "./client";
import type { RuntimeFunctionManifest } from "./described";
import { CoreRunner } from "./core-runner";
import type { Runner } from "./runner";
import { Value as RuntimeValue } from "./value";

/** A store the client builds its local runtime over; `place` and `open` are the platform's I/O. @internal */
export interface EmbeddedStore {
  manifest?: RuntimeFunctionManifest;
  /** Places the application's pack where the core maps it, or names what the core places. */
  place(): Promise<Placed>;
  schema: StoreSchema;
  open(): Promise<StoreBinding>;
  /** Deletes the store `open` opens; called only while no store of it is open. */
  delete(): Promise<void>;
}

/** @internal */
export interface ProcessClientOptions extends EmbeddedClientOptions {
  store: EmbeddedStore;
}

/**
 * The client of a host that runs the store in the application's own realm (Expo, until its
 * handlers move into the core's thread): it opens the store and its runner here and replicates
 * in this realm. A page's, Node's or Bun's client reaches its store through a worker's runner
 * instead, so nothing here is in their module graphs.
 * @internal
 */
export class ProcessClient extends EmbeddedClient {
  private readonly source: EmbeddedStore;

  constructor(options: ProcessClientOptions) {
    super(options);
    this.source = options.store;
  }

  /** The handler runs in this realm, so it runs on a frozen copy no caller holds. */
  protected override args(
    args: Record<string, Value> | undefined,
  ): Record<string, Value | undefined> {
    return RuntimeValue.object(args ?? {}, 1, "freeze");
  }

  protected override delete(): Promise<void> {
    return this.source.delete();
  }

  protected override async launch(): Promise<ClientState> {
    const { source } = this;
    const { schema } = source;
    const moduleGraphHash = this.options.moduleGraphHash ?? "direct-runtime";
    const [placed, opened] = await Promise.allSettled([source.place(), source.open()]);
    if (opened.status === "rejected") throw opened.reason;
    const store = opened.value;
    if (placed.status === "rejected") {
      await store.close();
      throw placed.reason;
    }
    const pack = placed.value;
    const hosted = this.hosted;
    const opening = this.tracer.open("runtime.open", { runner: "local", durable: true });
    let runner: Runner;
    try {
      opening.event("store-open");
      runner = await new Setup<CoreRunner>(store, {
        runner: async ({ schema: runnerSchema, remote }) =>
          await CoreRunner.open(store, runnerSchema, {
            pack,
            trace: this.tracer,
            manifest: source.manifest,
            moduleGraphHash,
            remote,
          }),
        progress: () => opening.event("store-setup"),
        remote: hosted !== undefined,
        schema,
      }).open();
    } catch (error) {
      this.tracer.close(opening, error);
      await store.close();
      throw error;
    }
    let stops: Array<(() => void) | undefined> = [];
    let restart: (() => void) | undefined;
    try {
      await this.reinstall(runner);
      if (hosted !== undefined) {
        const remote = store.remote;
        opening.event("remote-attach");
        stops = [
          runner.connection?.subscribe((frame) => this.apply(frame)),
          remote.ended((error) => {
            if (storeReopen(error)) this.reopen();
          }),
        ];
        // The core restarts the session under a provider other than the one it runs with.
        const start = () =>
          remote.start({
            ...(this.provider === 0 ? {} : { provider: this.provider }),
            contractId: CURRENT_WIRE_CONTRACT_ID,
            convexClientHeader: hosted.convexClientHeader,
            moduleGraphHash,
            schemaHash: schema.hash ?? "local",
            url: hosted.url,
          });
        await start();
        restart = () => void start().catch(() => undefined);
      }
    } catch (error) {
      this.tracer.close(opening, error);
      for (const stop of stops) stop?.();
      await store.remote.close().catch(() => undefined);
      await store.close();
      throw error;
    }
    opening.event("ready");
    this.tracer.close(opening);
    const close = async (): Promise<void> => {
      for (const stop of stops) stop?.();
      runner.close?.();
      await store.remote.close().catch(() => undefined);
      await store.close();
    };
    return {
      close,
      release: () =>
        close().catch((error: unknown) => {
          if (!storeReopen(error)) throw error;
        }),
      restart,
      runner,
    };
  }
}
