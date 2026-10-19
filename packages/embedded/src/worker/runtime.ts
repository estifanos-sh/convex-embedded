import type { ConnectionFrame } from "../runtime/connection";
import { CoreRunner } from "../runtime/core-runner";
import type { RuntimeFunctionManifest } from "../runtime/described";
import type { Runner } from "../runtime/runner";
import type { Span, Trace } from "../runtime/trace";
import type { DataFile } from "../storage/call";
import { Setup } from "../storage/setup";
import type { Dialer } from "../storage/socket";
import type { NativeStore } from "../storage/native";
import type { Store } from "../storage/store";
import type { Transfer } from "../storage/transfer";
import type { StoreSchema } from "../storage/types";
import { Once } from "../lib/once";
import { WorkerRemote } from "./remote";

/** What the application's bundle gives the runtime: its functions and its schema. */
export interface WorkerBundle {
  /** The application's functions as the QuickJS bytecode the core runs. */
  pack: Uint8Array;
  /** Where the host installed the ICU data. */
  data: DataFile;
  manifest?: RuntimeFunctionManifest;
  moduleGraphHash?: string;
  storeSchema: StoreSchema;
}

/** The page side of the worker: where spans and connection frames go. */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: ConnectionFrame): void;
  /** Whether any page currently listens to spans; unforwarded spans cost nothing. */
  observed(): boolean;
}

/** How the host moves bytes to the deployment: its sockets, and its file transfers. */
export interface Performers {
  readonly dialer: Dialer;
  readonly transfer: Transfer;
}

/**
 * The worker's runtime over one opened store, on every host that runs the device in a worker (the
 * browser's dedicated worker, Node's and Bun's `worker_threads` Worker): its runner, its trace,
 * its page, and its remote. Each host opens its store its own way and hands it here with
 * `release`, which lets go of what the host holds beside the store (OPFS handles). The leader
 * attaches its page after the store opens, so the trace reads `page` at each span rather than
 * holding one. `abandoned` is a store instance the host gave up on: closing skips the store.
 */
export class Worker {
  state: "open" | "abandoned" | "closed" = "open";
  private readonly closing = new Once();
  /** The leader term that fences every replication frame this runtime produces. */
  term?: { leader: string; incarnation: string };
  /**
   * Set by the owner of this store instance. Called when a page commit's outcome is unknown: the
   * owner reopens the same store under a new term, which resolves the page against its receipt.
   */
  reopen?: (error: unknown) => void;
  readonly stops = new Map<number, () => void>();
  readonly remote: WorkerRemote;

  constructor(
    readonly trace: Trace,
    public page: WorkerPage | undefined,
    readonly runner: Runner,
    readonly store: Store<NativeStore>,
    performers: Performers,
    private readonly release: () => void,
    /**
     * The host's watch over this store instance, which tells `abandon` once the instance is lost:
     * the browser module's, which a trap breaks. An addon's store answers its own failures.
     */
    private readonly supervisor?: (worker: Worker, abandon: (error: Error) => void) => void,
  ) {
    this.remote = new WorkerRemote(this, performers);
  }

  /** Starts the host's supervision, which calls `abandon` once the store instance is lost. */
  supervise(abandon: (error: Error) => void): void {
    this.supervisor?.(this, abandon);
  }

  /**
   * The runner over an opened store: the store's setup against the bundle's schema, reporting each
   * step through `progress`, and the application's functions over it.
   */
  static async runner(
    store: Store<NativeStore>,
    bundle: WorkerBundle,
    trace: Trace,
    remote: boolean,
    progress: () => void,
  ): Promise<CoreRunner> {
    return await new Setup<CoreRunner>(store, {
      runner: async ({ schema, remote: attached }) =>
        await CoreRunner.open(store, schema, {
          pack: bundle.pack,
          data: bundle.data,
          moduleGraphHash: bundle.moduleGraphHash,
          manifest: bundle.manifest,
          remote: attached,
          trace,
        }),
      progress,
      remote,
      schema: bundle.storeSchema,
    }).open();
  }

  get closed(): boolean {
    return this.state === "closed";
  }

  get abandoned(): boolean {
    return this.state === "abandoned";
  }

  /** Marks the store instance dead: nothing is awaited on it again, and `close` skips it. */
  abandon(): void {
    if (this.state === "open") this.state = "abandoned";
  }

  close(): Promise<void> {
    return this.closing.run(() => this.shutdown());
  }

  private async shutdown(): Promise<void> {
    const abandoned = this.abandoned;
    this.state = "closed";
    await this.remote.close(!abandoned);
    for (const stop of this.stops.values()) stop();
    this.stops.clear();
    try {
      if (!abandoned) await this.store.close();
    } finally {
      this.release();
    }
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}
