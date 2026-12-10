import { EmbeddedClosedError, EmbeddedError } from "../lib/error";
import { randomId } from "../lib/random";
import type { AuthSource } from "../storage/types";
import { runtimeScope } from "../worker/identity";
import { PortRunner, type Link as PortLink } from "../worker/port";
import type {
  EmbeddedWorker,
  RemoteInit,
  RuntimeIdentity,
  WorkerResponse,
} from "../worker/protocol";
import { workerName } from "./coordinator/protocol";
import type { Stage, Staged } from "./stage";
import type { Carried, Superseded } from "../../../../docs/spec/runtime/tabs.yaml";

interface Link extends PortLink {
  readonly worker: EmbeddedWorker;
  readonly stop: () => void;
  readonly gone: AbortController;
}

export interface CarrierInit {
  /** The ended client whose frames these are. */
  readonly client: string;
  readonly frames: readonly Staged[];
  /** Every frame of the client the stage held when its lock was granted, whose receipts stay. */
  readonly staged: readonly string[];
  /** The token source to run them as, none for signed out; absent, the store's own identity. */
  readonly install?: { source: AuthSource | undefined };
  readonly identity: RuntimeIdentity;
  readonly remote?: RemoteInit;
  readonly storagePath: string;
  readonly stage: Stage;
  readonly start: () => EmbeddedWorker;
  readonly locks: {
    request(name: string, options: { signal: AbortSignal }, work: () => void): Promise<void>;
  };
}

/**
 * An ended client's next worker, which a page holding the client's lock opens to carry its frames
 * ({@link Carried}): it attaches as that client at a generation above any its page took, so the
 * client's older workers hand the core nothing more ({@link Superseded}), with its frames as its held
 * list, each sent, for the core to judge under the client's receipt. Each decided answer removes
 * its frame; once none waits, it names the frames still staged, whose receipts stay, and ends.
 */
export class Carrier extends PortRunner<Link> {
  static readonly GENERATION = Number.MAX_SAFE_INTEGER;

  constructor(private readonly init: CarrierInit) {
    super();
    this.client = init.client;
  }

  hosted(): boolean | undefined {
    return undefined;
  }

  /** Each frame's answer by its mutation id; the worker ends once all settled or `leaving` aborts. */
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

  /** Ends the worker; a frame no answer decided stays staged. */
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
    // The link stays current until the worker's answer, which `receive` takes only from it.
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

  /** {@link Carried}: names what the stage still holds of the client, whose receipts stay. */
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

  /** The worker's own lock, granted at its death, which a killed worker tells nothing else by. */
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
