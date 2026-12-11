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
import type { Dialed, Instance, Relayed, Traced } from "../../../../docs/spec/runtime/client.yaml";
import type { Term } from "../../../../docs/spec/runtime/tabs.yaml";

/** {@link Instance} */
export interface WorkerBundle {
  /** {@link Instance} */
  root: string;
  /** {@link Instance} */
  icu?: string;
  /** {@link Instance} */
  key?: string;
  moduleGraphHash?: string;
  storeSchema: () => Promise<StoreSchema>;
}

/** {@link Traced} */
export interface WorkerPage {
  span(span: Span): void;
  frame(frame: WorkerFrame): void;
  /** {@link Traced} */
  observed(): boolean;
}

/** {@link Dialed} */
export interface Performers {
  readonly dialer: Dialer;
  readonly transfer: Transfer;
}

export type Primed = Performers & { readonly dialer: PrimedDialer };

/** {@link Instance} {@link Runtime} */
export class Worker {
  private state: Life = { kind: "open" };
  /** {@link Relayed} {@link Term} */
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

  /** {@link Instance} {@link Turn} */
  supervise(abandon: (error: Error) => void): void {
    this.store.host.ended(abandon);
  }

  /** {@link Instance} */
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

  /** {@link Instance} */
  abandon(): void {
    if (this.state.kind === "open") this.state = { kind: "abandoned" };
  }

  /** {@link Instance} {@link Written} {@link Edges} */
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
