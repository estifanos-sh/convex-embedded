import { CoreRunner } from "../client/core-runner";
import type { Runner } from "../client/runner";
import type { Span, Trace } from "../client/trace";
import type { Dialer } from "../storage/socket";
import type { NativeStore } from "../storage/native";
import type { Transfer } from "../storage/transfer";
import type { StoreSchema } from "../storage/types";
import type { Signal } from "../lib/signal";
import type { PrimedDialer } from "./dialer";
import type { WorkerFrame } from "./protocol";
import { WorkerRemote } from "./remote";
import type { Turn } from "../../../../docs/spec/storage/end.md";
import type { Written } from "../../../../docs/spec/storage/opfs.md";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type { Runtime } from "../../../../docs/spec/storage/lifecycle.yaml";

/** What the application's bundle gives the runtime: its functions and its schema. */
export interface WorkerBundle {
  /**
   * Where the host placed the application's installed pack: its manifest's path, or its name in
   * the origin-private file system in a browser.
   */
  root: string;
  /** On Node and Bun, the package's ICU data file, which no pack's directory holds. */
  icu?: string;
  /** The public key the build signed the pack with, which the core verifies it under. */
  key?: string;
  moduleGraphHash?: string;
  storeSchema: () => Promise<StoreSchema>;
}

/** The page side of the worker: where spans and connection frames go. */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: WorkerFrame): void;
  /** Whether any page currently listens to spans; unforwarded spans cost nothing. */
  observed(): boolean;
}

/** How the host moves bytes to the deployment: its sockets, and its file transfers. */
export interface Performers {
  readonly dialer: Dialer;
  readonly transfer: Transfer;
}

export type Primed = Performers & { readonly dialer: PrimedDialer };

/**
 * The worker's runtime over one opened store, on every host that runs the device in a worker (the
 * browser's dedicated worker, Node's and Bun's `worker_threads` Worker): its runner, its trace,
 * its page, and its remote. Each host opens its store its own way and hands it here with
 * `release`, which lets go of what the host holds beside the store (OPFS handles). The leader
 * attaches its page after the store opens, so the trace reads `page` at each span rather than
 * holding one.
 */
export class Worker {
  private state: Life = { kind: "open" };
  /** The leader term that fences every replication frame this runtime produces. */
  term?: { leader: string; incarnation: string };
  readonly remote: WorkerRemote;

  constructor(
    readonly trace: Trace,
    private readonly pages: Signal<WorkerPage | undefined>,
    readonly runner: Runner,
    readonly store: NativeStore,
    performers: Primed,
    private readonly release: () => void,
  ) {
    this.remote = new WorkerRemote(this, performers);
  }
  get page(): WorkerPage | undefined {
    return this.pages.get();
  }

  set page(page: WorkerPage | undefined) {
    this.pages.write(page);
    this.trace.moved();
  }

  /**
   * Calls `abandon` once the store's core ends under its host, on every host alike: a turn threw,
   * or the browser module trapped ({@link Turn}).
   */
  supervise(abandon: (error: Error) => void): void {
    this.store.host.ended(abandon);
  }

  /**
   * The runner over an opened store: the application's functions, whose install sets the store up
   * for the bundle's schema, reporting each unit of a migration through `progress`.
   */
  static async runner(
    store: NativeStore,
    bundle: WorkerBundle,
    trace: Trace,
    remote: boolean,
    progress: () => void,
  ): Promise<CoreRunner> {
    const migrated = store.functions.migrated(progress);
    try {
      return await CoreRunner.open(store, bundle.storeSchema, {
        pack: {
          root: bundle.root,
          files: [],
          ...(bundle.icu === undefined ? {} : { icu: bundle.icu }),
          ...(bundle.key === undefined ? {} : { key: bundle.key }),
        },
        remote,
        trace,
      });
    } finally {
      migrated();
    }
  }

  get closed(): boolean {
    return this.state.kind === "fenced" || this.state.kind === "closed";
  }

  get abandoned(): boolean {
    return this.state.kind === "abandoned";
  }

  /** Marks the store instance dead: nothing is awaited on it again, and `close` skips it. */
  abandon(): void {
    if (this.state.kind === "open") this.state = { kind: "abandoned" };
  }

  /**
   * Fences, abandons the store and lets go of what the host holds beside it now, in this task: the
   * files' handles close before anything after it runs. Every acknowledged commit is already in its
   * file ({@link Written}) and the fence syncs it ({@link Edges}), so nothing is lost without the
   * store's close.
   */
  drop(): void {
    if (this.state.kind === "open") this.store.fence();
    this.abandon();
    this.release();
  }

  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", done: done.promise };
    new Promise<void>((resolve) => resolve(this.shutdown(state.kind === "abandoned")))
      .then(() => {
        this.state = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  private async shutdown(abandoned: boolean): Promise<void> {
    await this.remote.close(!abandoned);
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

/** {@link Runtime} */
type Life =
  | { kind: "open" }
  | { kind: "abandoned" }
  | { kind: "fenced"; done: Promise<void> }
  | { kind: "closed" };
