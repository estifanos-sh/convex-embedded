import { EmbeddedClosedError, EmbeddedError } from "../lib/error";
import { randomId } from "../lib/random";
import type { Signal } from "../lib/signal";
import type { AuthSource } from "../storage/types";
import { runtimeScope } from "../worker/identity";
import { PortRunner, type TypedLink } from "../worker/port";
import type {
  EmbeddedWorker,
  RemoteInit,
  RuntimeIdentity,
  WorkerResponse,
} from "../worker/protocol";
import { workerName } from "./coordinator/protocol";
import type { Stage, Staged } from "./stage";
import type { Carried, Superseded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Leased } from "../../../../docs/spec/runtime/browser.yaml";
import type { Stamped } from "../../../../docs/spec/storage/stage.yaml";
import type { Persisted } from "../../../../docs/spec/runtime/client.yaml";

interface Link extends TypedLink<Link> {
  readonly worker: EmbeddedWorker;
  readonly stop: () => void;
  readonly gone: AbortController;
}

export interface CarrierInit {
  /** {@link Carried} */
  readonly client: string;
  readonly frames: readonly Staged[];
  /** {@link Carried} */
  readonly staged: readonly string[];
  /** {@link Carried} {@link Stamped} */
  readonly install?: { source: AuthSource | undefined };
  readonly identity: RuntimeIdentity;
  /** {@link Persisted} */
  readonly persisted: Pick<Signal<boolean>, "get" | "subscribe">;
  readonly remote?: RemoteInit;
  readonly storagePath: string;
  readonly stage: Stage;
  readonly start: () => EmbeddedWorker;
  readonly locks: {
    request(name: string, options: { signal: AbortSignal }, work: () => void): Promise<void>;
  };
}

/** {@link Carried} {@link Superseded} */
export class Carrier extends PortRunner<Link> {
  static readonly GENERATION = Number.MAX_SAFE_INTEGER;

  /** {@link Persisted} */
  readonly persisted: Pick<Signal<boolean>, "get" | "subscribe">;

  constructor(private readonly init: CarrierInit) {
    super();
    this.client = init.client;
    this.persisted = init.persisted;
  }

  hosted(): boolean | undefined {
    return undefined;
  }

  /** {@link Carried} */
  carry(leaving: AbortSignal): Map<string, Promise<unknown>> {
    const { install, frames } = this.init;
    if (install !== undefined) this.identity.set(install.source).catch(() => undefined);
    const answers = new Map<string, Promise<unknown>>();
    for (const { mutationId, path, args } of frames)
      answers.set(mutationId, this.replay(mutationId, path, args));
    for (const answer of answers.values()) answer.catch(() => undefined);
    leaving.addEventListener("abort", () => void this.close(), { once: true });
    if (leaving.aborted) void this.close();
    else this.open().catch(() => undefined);
    void Promise.allSettled(answers.values()).then(() => this.finish());
    return answers;
  }

  async open(): Promise<void> {
    const { init } = this;
    const worker = init.start();
    const runnerId = randomId("runner");
    const onMessage = (event: { data: WorkerResponse }) => {
      if (this.link === link) this.receive(link, event.data);
    };
    const onError = () => {
      if (this.link === link)
        this.fail(
          link,
          new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker failed."),
        );
    };
    worker.addEventListener("message", onMessage);
    worker.addEventListener("error", onError);
    worker.addEventListener("messageerror", onError);
    const link: Link = {
      gone: new AbortController(),
      reported: { keys: false, peers: false },
      port: worker,
      ready: Promise.resolve(),
      runnerId,
      state: { kind: "unsent" },
      stop: () => {
        worker.removeEventListener("message", onMessage);
        worker.removeEventListener("error", onError);
        worker.removeEventListener("messageerror", onError);
      },
      worker,
    };
    worker.start?.();
    this.state = { kind: "live", link, forgone: false };
    const answered = this.request(link, {
      carried: this.handed(link, false),
      client: init.client,
      generation: Carrier.GENERATION,
      identity: init.identity,
      op: "init",
      runnerId,
      remote: init.remote,
      storagePath: init.storagePath,
      storageOwner: false,
    });
    this.sent(link);
    await answered;
  }

  reset(): Promise<void> {
    return Promise.reject(new EmbeddedClosedError());
  }

  /** {@link Carried} */
  close(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const link = this.link;
    if (link === undefined || this.ended(link) !== undefined) {
      this.state = { kind: "closed" };
      this.abandon(new EmbeddedClosedError());
      return Promise.resolve();
    }
    // docs/spec/runtime/tabs.yaml, Carried
    const done = Promise.withResolvers<void>();
    this.state = { kind: "fenced", link, forgone: false, done: done.promise };
    this.request(link, { op: "close" })
      .catch(() => undefined)
      .then(() => {
        this.let(link, new EmbeddedClosedError());
        this.state = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  /** {@link Carried} */
  private finish(): Promise<void> {
    const link = this.link;
    if (link !== undefined && this.ended(link) === undefined) {
      const left = this.init.stage.scan().clients.get(this.client)?.frames ?? [];
      link.port.postMessage({
        id: this.nextId++,
        mutationIds: left.map(({ mutationId }) => mutationId),
        op: "keep",
      });
    }
    return this.close();
  }

  protected override unstage(mutationId: string): void {
    this.init.stage.remove(mutationId);
  }

  protected override awaited(): string[] {
    return [...this.init.staged];
  }

  /** {@link Leased} */
  protected override leased(link: Link): void {
    void this.init.locks
      .request(
        workerName(runtimeScope(this.init.identity), link.runnerId),
        { signal: link.gone.signal },
        () => {
          if (this.link === link)
            this.fail(
              link,
              new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient worker died."),
            );
        },
      )
      .catch(() => undefined);
  }

  protected release(link: Link): void {
    link.stop();
    link.gone.abort();
    link.worker.terminate?.();
  }
}
