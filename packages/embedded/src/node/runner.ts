import { Worker as Thread, type Transferable } from "node:worker_threads";

import { failed } from "../client/connection";
import type { ConvexEmbeddedRemoteOptions } from "../client/client";
import { asError, EmbeddedClosedError, EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import { randomId } from "../lib/random";
import { PortRunner, type Link } from "../worker/port";
import type { RuntimeIdentity, WorkerResponse } from "../worker/protocol";
import type { Application } from "./application";

/** What one thread is started with: its `workerData`, and the ports that data carries. */
export interface ThreadStart {
  readonly data: unknown;
  readonly transfer?: readonly Transferable[];
}

/** Where a client's store runs: the thread's entry, the application, the store, the deployment. */
export interface ThreadRunnerInit {
  /** The worker entry the thread runs: the package's own, or a build's. */
  readonly entry: URL;
  /** The application as this thread loads it; the entry loads it in the thread too. */
  readonly application: () => Promise<Application>;
  /** What each thread the runner starts is handed, which the entry reads. */
  readonly start: (application: Application) => ThreadStart;
  readonly path: string;
  readonly remote?: ConvexEmbeddedRemoteOptions;
}

/** One thread generation: the `worker_threads` Worker, and whether it has exited. */
interface ThreadLink extends Link {
  readonly thread: Thread;
  /** Settles once the thread exited. */
  readonly exited: Promise<void>;
  /** docs/spec/runtime/thread.yaml, Failure */
  exit: { kind: "live" } | { kind: "released" } | { kind: "exited"; asked: boolean };
  readonly stop: () => void;
}

/**
 * The runner of a Node or Bun client's main thread over the thread that runs its store
 * (`Thread`): the client posts each call and watch as the browser's page does, and nothing on
 * this thread reads the store. The thread ends only by this runner's close, which waits for its
 * answer and then for the thread's exit; a thread that fails (`error`, `messageerror`, or an
 * exit no close asked for) fails the client with a typed error, and every request still waiting
 * on it settles at once. Only the documented `worker_threads` subset Bun implements is used.
 */
export class ThreadRunner extends PortRunner<ThreadLink> {
  private runtime: { identity: RuntimeIdentity; application: Application } | undefined;
  private application: Promise<Application> | undefined;
  /** The exits of threads let go of while still running, each still closing its store. */
  private readonly leaving = new Set<Promise<void>>();

  constructor(private readonly init: ThreadRunnerInit) {
    super();
  }

  /**
   * Loads the application here, naming its device-only functions in this realm, and opens a
   * thread over the store, resolving once its init is answered; a thread whose open failed is
   * replaced by the next `open`, once the thread let go of has exited and released the store.
   */
  async open(): Promise<void> {
    this.ensureOpen();
    let application: Application;
    try {
      application = await (this.application ??= this.load());
    } catch (error) {
      this.abandon(asError(error));
      throw error;
    }
    this.runtime = { identity: application.identity.runtime(this.init.path), application };
    if (this.state.kind === "failed") this.state = { kind: "unopened" };
    await Promise.all(this.leaving);
    this.ensureOpen();
    const link = this.spawn(true);
    this.state = { kind: "live", link, forgone: false };
    await link.ready;
  }

  /**
   * Deletes the store. A live thread closes it, deletes it and opens it again, answering once the
   * fresh store serves; without one (the open failed or never ran) a thread of its own deletes it,
   * and the next `open` starts fresh.
   */
  reset(): Promise<void> {
    const link = this.live;
    if (link !== undefined && this.ended(link) === undefined)
      return this.request(link, { op: "reset" }, true).then(() => undefined);
    return this.erase(this.nextId);
  }

  private async erase(before: number): Promise<void> {
    await this.end();
    this.abandon(new EmbeddedClosedError(), before);
    const deleting = this.spawn(false);
    try {
      await this.request(deleting, { op: "reset" });
    } finally {
      await this.end(deleting);
    }
  }

  /** Idempotent: every call answers what the one close did. */
  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const forgone = state.kind !== "unopened" && state.forgone;
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", link: this.link, forgone, done: done.promise };
    this.end().then(
      () => {
        this.state = { kind: "closed" };
        done.resolve();
      },
      (error: unknown) => {
        this.state = { kind: "fenced", link: undefined, forgone: true, done: done.promise };
        done.reject(error);
      },
    );
    return done.promise;
  }

  private async load(): Promise<Application> {
    const application = await this.init.application();
    await application.stamp();
    return application;
  }

  /**
   * Ends the current thread: its watches, and the store it holds. It waits for the thread's close
   * answer, which comes once the store closed, and then for the thread's exit, or for its failure,
   * and rejects with the failure either one names. A thread let go of earlier is waited for too:
   * its store's owner lease lasts until it exits.
   */
  private async end(link = this.link): Promise<void> {
    for (const watch of this.watches.values()) watch.state = "stopped";
    this.watches.clear();
    if (!link) {
      await Promise.all(this.leaving);
      return;
    }
    if (link.exit.kind === "live") link.exit = { kind: "released" };
    // A thread that ended on its own before it read the close answers nothing; its exit is the end.
    const answered = this.request(link, { op: "close" });
    answered.catch(() => undefined);
    try {
      await Promise.race([answered, link.exited]);
    } catch (error) {
      this.let(link, asError(error));
      throw error;
    }
    await link.exited;
    this.let(link, new EmbeddedClosedError());
  }

  hosted(name: string): boolean | undefined {
    return this.runtime?.application.functions.hosted(name);
  }

  /** A thread over the store; `init` opens it at once, where a reset's thread only deletes it. */
  private spawn(init: boolean): ThreadLink {
    if (this.runtime === undefined)
      throw new EmbeddedInvariantError("ConvexEmbeddedClient has not been opened.");
    const { identity: runtime, application } = this.runtime;
    const { path, remote, entry } = this.init;
    const start = this.init.start(application);
    const thread = new Thread(entry, {
      workerData: start.data,
      ...(start.transfer === undefined ? {} : { transferList: [...start.transfer] }),
    });
    const runnerId = randomId("runner");
    const exited = Promise.withResolvers<void>();
    const onMessage = (message: WorkerResponse) => {
      if (this.link === link || !init) this.receive(link, message);
    };
    const onError = (error: unknown) => {
      if (this.link !== link) return;
      const failure = new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `ConvexEmbeddedClient worker failed: ${asError(error).message}`,
        { cause: error },
      );
      this.connection.write(failed(failure));
      this.fail(link, failure);
    };
    const onExit = (code: number) => {
      const asked = link.exit.kind === "released";
      link.exit = { kind: "exited", asked };
      exited.resolve();
      if (this.link !== link || asked) return;
      const failure = new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `ConvexEmbeddedClient worker exited with code ${code}.`,
      );
      this.connection.write(failed(failure));
      this.fail(link, failure);
    };
    thread.on("message", onMessage);
    thread.on("error", onError);
    thread.on("messageerror", onError);
    thread.on("exit", onExit);
    const link: ThreadLink = {
      exit: { kind: "live" },
      exited: exited.promise,
      port: thread,
      ready: Promise.resolve(),
      runnerId,
      state: { kind: "unsent" },
      stop: () => {
        thread.off("message", onMessage);
        thread.off("error", onError);
        thread.off("messageerror", onError);
      },
      thread,
    };
    if (!init) return link;
    link.ready = this.request(link, {
      client: this.client,
      generation: 1,
      identity: runtime,
      op: "init",
      remote:
        remote === undefined
          ? undefined
          : {
              convexClientHeader: remote.convexClientHeader,
              contractId: runtime.contractId,
              moduleGraphHash: runtime.moduleGraphHash,
              schemaHash: runtime.schemaHash,
              url: remote.url,
            },
      runnerId,
      storagePath: path,
    }).then((localConfigured) => {
      this.local.configured = localConfigured === true;
      if (this.observed) this.observe(link);
    });
    link.ready.catch((error: unknown) => this.fail(link, asError(error)));
    this.sent(link, true);
    return link;
  }

  /**
   * Lets go of a thread this runner no longer serves through. One still running is asked to close,
   * so it closes its store and exits on its own rather than being terminated with native work in
   * flight, and no longer holds the process open.
   */
  protected release(link: ThreadLink): void {
    link.stop();
    if (link.exit.kind !== "live") return;
    link.exit = { kind: "released" };
    this.leaving.add(link.exited);
    void link.exited.then(() => this.leaving.delete(link.exited));
    link.thread.postMessage({ id: this.nextId++, op: "close" });
    link.thread.unref();
  }
}
