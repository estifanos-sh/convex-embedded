import type { Value } from "convex/values";
import type { StorePort } from "../storage/port";
import type { Placed, StoreSchema } from "../storage/types";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { storeReopen } from "../lib/error";
import { Signal } from "../lib/signal";
import { EmbeddedClient, type ClientState, type EmbeddedClientOptions } from "./client";
import { CoreRunner } from "./core-runner";
import { Trace } from "./trace";
import type { Runner } from "./runner";
import { Value as RuntimeValue } from "./value";
import type {
  Copied,
  Erased,
  Identity,
  Persisted,
  Realm,
} from "../../../../docs/spec/runtime/client.yaml";

/** {@link Realm} */
export interface EmbeddedStore {
  /** {@link Realm} */
  place(): Promise<Placed>;
  schema: StoreSchema;
  open(): Promise<StorePort>;
  /** {@link Realm} {@link Erased} */
  delete(): Promise<void>;
}

/** {@link Realm} */
export interface ProcessClientOptions extends EmbeddedClientOptions {
  /** {@link Identity} */
  moduleGraphHash: string;
  store: EmbeddedStore;
}

/** {@link Realm} */
export class ProcessClient extends EmbeddedClient {
  private readonly source: EmbeddedStore;
  private readonly moduleGraphHash: string;

  constructor(options: ProcessClientOptions) {
    super(options);
    this.source = options.store;
    this.moduleGraphHash = options.moduleGraphHash;
  }

  /** {@link Copied} */
  protected override args(
    args: Record<string, Value> | undefined,
  ): Record<string, Value | undefined> {
    return RuntimeValue.object(args ?? {}, 1, "freeze");
  }

  protected override delete(): Promise<void> {
    return this.source.delete();
  }

  /** {@link Persisted} */
  protected override async launch(): Promise<ClientState> {
    const { source } = this;
    const { schema } = source;
    const { moduleGraphHash } = this;
    const [placed, opened] = await Promise.allSettled([source.place(), source.open()]);
    if (opened.status === "rejected") throw opened.reason;
    const store = opened.value;
    if (placed.status === "rejected") {
      await store.close();
      throw placed.reason;
    }
    const pack = placed.value;
    const hosted = this.hosted;
    const opening = this.tracer.open("runtime.open", { runner: "local" });
    let runner: Runner;
    const migrated = store.functions.migrated(() => opening.event("store-setup"));
    try {
      opening.event("store-open");
      runner = await CoreRunner.open(store, () => Promise.resolve(schema), {
        pack,
        trace: this.tracer,
        remote: hosted !== undefined,
      });
    } catch (error) {
      this.tracer.close(opening, Trace.failure(error));
      await store.close();
      throw error;
    } finally {
      migrated();
    }
    let stops: Array<(() => void) | undefined> = [];
    try {
      await this.reinstall(runner);
      if (hosted !== undefined) {
        opening.event("remote-attach");
        stops = [runner.connection?.subscribe((frame) => this.apply(frame))];
        await store.remote.start({
          contractId: CURRENT_WIRE_CONTRACT_ID,
          authRefreshTokenLeewaySeconds: hosted.authRefreshTokenLeewaySeconds,
          convexClientHeader: hosted.convexClientHeader,
          moduleGraphHash,
          schemaHash: schema.hash,
          url: hosted.url,
        });
      }
    } catch (error) {
      this.tracer.close(opening, Trace.failure(error));
      for (const stop of stops) stop?.();
      await store.remote.close().catch(() => undefined);
      await store.close();
      throw error;
    }
    opening.event("ready");
    this.tracer.close(opening);
    const close = async (): Promise<void> => {
      for (const stop of stops) stop?.();
      await runner.close?.();
      await store.remote.close().catch(() => undefined);
      await store.close();
    };
    return {
      close,
      release: () =>
        close().catch((error: unknown) => {
          if (!storeReopen(error)) throw error;
        }),
      runner,
      persisted: new Signal(true),
    };
  }
}
