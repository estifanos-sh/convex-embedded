import type { Value } from "convex/values";
import type { StoreBinding } from "../storage/binding";
import { Setup } from "../storage/setup";
import type { StoreSchema } from "../storage/types";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedError, remoteDeploymentMismatch, storeReopen } from "../lib/error";
import {
  EmbeddedClient,
  type ClientState,
  type ConvexModules,
  type EmbeddedClientOptions,
} from "./client";
import type { RuntimeFunctionManifest } from "./registry";
import { Replication } from "./replicate";
import { Handlers } from "./handlers";
import type { Runner } from "./runner";
import { Value as RuntimeValue } from "./value";

/** A store the client builds its local runtime over; `open` is the platform's one act of I/O. @internal */
export interface EmbeddedStore {
  manifest?: RuntimeFunctionManifest;
  modules: ConvexModules;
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
      runner = await new Setup<Handlers>(store, {
        runner: async ({ schema: runnerSchema, remote }) => {
          const candidateRunner = new Handlers(source.modules, store, runnerSchema, {
            trace: this.tracer,
            localModules: this.options.localModules,
            manifest: source.manifest,
            moduleGraphHash,
            remote,
          });
          await candidateRunner.local.ready;
          return candidateRunner;
        },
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
      this.identify(runner, false);
      if (hosted !== undefined) {
        const remote = store.remote;
        opening.event("remote-attach");
        // The provider generation the attached session authenticates with. A session authenticates
        // as one identity: one that took a new provider's token would push the pending writes of
        // the partition it was started for under another identity, and an identity it negotiates
        // is admitted only for its own generation.
        let attached: { generation: number } | undefined;
        let moved = false;
        // A store that moved to another identity partition replicates it from a fresh attach, as
        // an open on that partition would.
        stopPartition = runner.remote?.partition?.subscribe(() => {
          moved = true;
          loop?.wake(true);
        });
        restart = () => loop?.wake(true);
        // The loop attaches the surface on its first turn: an attach that fails backs off and
        // retries as a failed pull does, and a tick delivered while attaching is consumed.
        loop = new Replication(
          remote,
          runner,
          async () => {
            if (attached && (moved || attached.generation !== this.authGeneration)) {
              await remote.close();
              attached = undefined;
            }
            moved = false;
            // A client closing while this turn detached closes the surface itself; starting it
            // again here would leave a session the close never stops.
            if (loop?.state === "stopped") return;
            if (attached === undefined) {
              const generation = this.authGeneration;
              const token = this.authState.fetchToken;
              try {
                await remote.start({
                  auth: async (request) =>
                    (await token?.({ forceRefreshToken: request.forceRefreshToken })) ?? null,
                  provider: generation,
                  contractId: CURRENT_WIRE_CONTRACT_ID,
                  convexClientHeader: hosted.convexClientHeader,
                  moduleGraphHash,
                  notify: (tick) => loop?.tick(tick),
                  schemaHash: schema.hash ?? "local",
                  url: hosted.url,
                });
                await this.refreshRunnerIdentity(runner, generation, undefined);
                await runner.remote?.scope.write();
              } catch (error) {
                await remote.close().catch(() => undefined);
                throw error;
              }
              attached = { generation };
            }
          },
          (frame) => {
            if (frame.replication !== undefined) runner.remote?.connected?.(frame.replication);
            this.apply(frame);
          },
          {
            // A store holding a signed-in identity replicates only once the application installs
            // or clears a provider: a session started before would negotiate no token and sign
            // the store out, where the client runs as the identity the store last accepted.
            paused: () =>
              this.authGeneration === 0 &&
              (this.acceptedAuthGeneration !== 0 || this.authState.identity !== null),
            admit: async () => {
              if (attached === undefined) return;
              if (!(await this.refreshIdentity(attached.generation, undefined))) {
                throw new EmbeddedError(
                  "EMBEDDED_REPLICATION",
                  "Remote replication is waiting for identity negotiation.",
                );
              }
            },
            terminal: (error) => remoteDeploymentMismatch(error) || storeReopen(error),
            ended: (error) => {
              if (storeReopen(error)) this.reopen();
            },
          },
        );
        void this.identityReady.then(
          () => loop?.wake(true),
          () => undefined,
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
