import { Worker as Thread, type Transferable } from "node:worker_threads";

import { failed } from "../client/connection";
import type { ConvexEmbeddedRemoteOptions } from "../client/client";
import { asError, EmbeddedClosedError, EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import { randomId } from "../lib/random";
import { Signal } from "../lib/signal";
import { PortRunner, type TypedLink } from "../worker/port";
import type { RuntimeIdentity, WorkerResponse } from "../worker/protocol";
import type { Application } from "./application";
import type { Ended, Erased, Released, Spawned } from "../../../../docs/spec/runtime/node.yaml";
import type { Failure } from "../../../../docs/spec/runtime/thread.yaml";
import type { Persisted } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Spawned} */
export interface ThreadStart {
  readonly data: unknown;
  readonly transfer?: readonly Transferable[];
}

/** {@link Spawned} */
export interface ThreadRunnerInit {
  /** {@link Spawned} */
  readonly entry: URL;
  /** {@link Spawned} */
  readonly application: () => Promise<Application>;
  /** {@link Spawned} */
  readonly start: (application: Application) => ThreadStart;
  readonly path: string;
  readonly remote?: ConvexEmbeddedRemoteOptions;
}

/** {@link Failure} */
interface ThreadLink extends TypedLink<ThreadLink> {
  readonly thread: Thread;
  /** {@link Ended} */
  readonly exited: Promise<void>;
  /** docs/spec/runtime/thread.yaml, Failure */
  exit: { kind: "live" } | { kind: "released" } | { kind: "exited"; asked: boolean };
  readonly stop: () => void;
}

/** {@link Spawned} {@link Ended} {@link Failure} */
export class ThreadRunner extends PortRunner<ThreadLink> {
  /** {@link Persisted} */
  readonly persisted = new Signal(true);
  private runtime: { identity: RuntimeIdentity; application: Application } | undefined;
  private application: Promise<Application> | undefined;
  /** {@link Released} */
  private readonly leaving = new Set<Promise<void>>();

  constructor(private readonly init: ThreadRunnerInit) {
    super();
  }

  /** {@link Spawned} */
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

  /** {@link Erased} */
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

  /** {@link Ended} */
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

  /** {@link Ended} */
  private async end(link = this.link): Promise<void> {
    for (const watch of this.watches.values()) watch.state = "stopped";
    this.watches.clear();
    if (!link) {
      await Promise.all(this.leaving);
      return;
    }
    if (link.exit.kind === "live") link.exit = { kind: "released" };
    // docs/spec/runtime/node.yaml, Ended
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

  /** {@link Spawned} {@link Erased} */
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
              authRefreshTokenLeewaySeconds: remote.authRefreshTokenLeewaySeconds,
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

  /** {@link Released} */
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
