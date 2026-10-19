import type { Value } from "convex/values";
import type { StoreBinding } from "../storage/binding";
import type { DataFile } from "../storage/call";
import { Setup } from "../storage/setup";
import type { StoreSchema } from "../storage/types";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { remoteDeploymentMismatch, storeReopen } from "../lib/error";
import { EmbeddedClient, type ClientState, type EmbeddedClientOptions } from "./client";
import type { RuntimeFunctionManifest } from "./described";
import { Replication } from "./replicate";
import { CoreRunner } from "./core-runner";
import type { Runner } from "./runner";
import { Value as RuntimeValue } from "./value";

/** A store the client builds its local runtime over; `open` is the platform's one act of I/O. @internal */
export interface EmbeddedStore {
  manifest?: RuntimeFunctionManifest;
  /** The application's functions as the QuickJS bytecode the core runs. */
  pack: Uint8Array;
  /** Where the host installed the ICU data. */
  data: DataFile;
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
    const store = await source.open();
    const hosted = this.hosted;
    const opening = this.tracer.open("runtime.open", { runner: "local", durable: true });
    let runner: Runner;
    try {
      opening.event("store-open");
      runner = await new Setup<CoreRunner>(store, {
        runner: async ({ schema: runnerSchema, remote }) =>
          await CoreRunner.open(store, runnerSchema, {
            pack: source.pack,
            data: source.data,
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
    let loop: Replication | undefined;
    let stopPartition: (() => void) | undefined;
    let restart: (() => void) | undefined;
    try {
      await this.reinstall(runner);
      if (hosted !== undefined) {
        const remote = store.remote;
        opening.event("remote-attach");
        // A store holding a signed-in identity replicates only once the application installs or
        // clears a provider: a session started before would negotiate no token and sign the store
        // out, where the client runs as the identity the store last accepted.
        const held = ((await runner.identity.read())?.identity ?? null) !== null;
        // The provider the attached session authenticates with. A session authenticates as one
        // identity: one that took a new provider's token would push the pending writes of the
        // partition it was started for under another identity.
        let attached: { provider: number } | undefined;
        let moved = false;
        // A store that moved to another identity partition replicates it from a fresh attach, as
        // an open on that partition would.
        stopPartition = runner.remote?.partition?.subscribe(() => {
          moved = true;
          loop?.wake();
        });
        restart = () => loop?.wake();
        // The loop attaches the surface on its first turn: an attach that fails is asked again at
        // once, its start held by the core's reconnect clock, and a tick delivered while
        // attaching is consumed.
        loop = new Replication(
          remote,
          runner,
          async () => {
            if (attached && (moved || attached.provider !== this.provider)) {
              await remote.close();
              attached = undefined;
            }
            moved = false;
            // A client closing while this turn detached closes the surface itself; starting it
            // again here would leave a session the close never stops.
            if (loop?.state === "stopped") return;
            if (attached === undefined) {
              const { provider } = this;
              try {
                await remote.start({
                  ...(provider === 0 ? {} : { provider }),
                  contractId: CURRENT_WIRE_CONTRACT_ID,
                  convexClientHeader: hosted.convexClientHeader,
                  moduleGraphHash,
                  notify: (tick) => loop?.tick(tick),
                  schemaHash: schema.hash ?? "local",
                  url: hosted.url,
                });
                await runner.remote?.identity.read();
                await runner.remote?.scope.write();
              } catch (error) {
                await remote.close().catch(() => undefined);
                throw error;
              }
              attached = { provider };
            }
          },
          (frame) => {
            if (frame.replication !== undefined) runner.remote?.connected?.(frame.replication);
            this.apply(frame);
          },
          {
            paused: () => this.provider === 0 && held,
            admit: async () => {
              if (attached === undefined || this.provider === 0) return;
              if (!(await store.calls.stood({ kind: "provider", provider: this.provider })).serves)
                await runner.remote?.identity.read();
            },
            terminal: (error) => remoteDeploymentMismatch(error) || storeReopen(error),
            ended: (error) => {
              if (storeReopen(error)) this.reopen();
            },
          },
        );
      }
    } catch (error) {
      this.tracer.close(opening, error);
      stopPartition?.();
      await Promise.all([loop?.stop(), store.remote.close().catch(() => undefined)]);
      await store.close();
      throw error;
    }
    opening.event("ready");
    this.tracer.close(opening);
    const close = async (): Promise<void> => {
      stopPartition?.();
      runner.close?.();
      await Promise.all([loop?.stop(), store.remote.close().catch(() => undefined)]);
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
