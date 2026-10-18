import {
  EmbeddedClosedError,
  EmbeddedInvariantError,
  errorMessage,
  storageError,
} from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";
import { getTimerTime, getWallTime } from "../lib/time";
import {
  readEffect,
  writeInput,
  type CoreAnswer,
  type CoreEffect,
  type CoreInput,
  type Tick,
  type Transport,
  type Upload,
} from "./call";
import type { Host } from "./host";

/** A store artifact's core, reached synchronously on the one thread that opened it. */
export interface CoreAddon {
  call(monoMs: number, wallMs: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  /** The turn's inputs in; the step and the effects the core released out, as a reply. */
  exchange(monoMs: number, wallMs: number, inputs: Uint8Array): Uint8Array;
  close(monoMs: number, wallMs: number): Promise<void> | void;
}

type LoopState = { kind: "open" } | { kind: "closed"; error: Error };

/** Where one client call's answer goes. */
interface Answer {
  resolve(answer: CoreAnswer): void;
  reject(error: unknown): void;
}

type Asked = Extract<CoreInput, { call: number }>;
type Request = {
  [Kind in Asked["kind"]]: Omit<Extract<Asked, { kind: Kind }>, "call">;
}[Asked["kind"]];

/** Where the running replication client's end goes: closed, or the error it ended with. */
interface Ending {
  resolve(): void;
  reject(error: unknown): void;
}

/**
 * The host's loop over its core, on the core's thread: the call table's transport, and the
 * performer of the effects the core releases (`CoreRemote` is the client's receiver). A call
 * answers at once. Every input (a client call, a completion, a frame, an event) queues for the
 * turn's one exchange, which a message on the loop's own channel runs after the calls of the
 * turn that queued it; a turn that leaves the core `Busy` posts the next the same way, so the
 * core continues on an event, never a clock. A call also asks for a turn, since a commit owes the
 * store maintenance and a finished run lets the client's waiting inputs through the store's gate.
 */
export class Loop implements Transport {
  state: LoopState = { kind: "open" };
  private inputs = new Writer();
  private given = false;
  private readonly answers = new Map<number, Answer>();
  private calls = 0;
  private scheduled = false;
  private readonly channel = new MessageChannel();
  private ending: Ending | undefined;
  /** The frames given and not yet taken, oldest first: each answered once the client takes it. */
  private frames = new Set<(taken: boolean) => void>();
  private running: Promise<void> = Promise.resolve();

  constructor(
    private readonly addon: CoreAddon,
    private readonly host: Host,
  ) {
    this.channel.port1.onmessage = () => this.turn();
    // A Node or Bun worker's open channel would keep its thread alive past the store.
    const unref: unknown = Reflect.get(this.channel.port1, "unref");
    if (typeof unref === "function") Reflect.apply(unref, this.channel.port1, []);
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    return this.callSync(request, tail);
  }

  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array {
    if (this.state.kind === "closed") throw this.state.error;
    const reply = this.addon.call(getTimerTime(), getWallTime(), request, tail);
    this.schedule();
    return reply;
  }

  async close(): Promise<void> {
    if (this.state.kind === "closed") return;
    this.end(new EmbeddedClosedError("the store was closed"));
    await this.addon.close(getTimerTime(), getWallTime());
  }

  /** Settles once the client the last `start` started has ended: closed, or by its error. */
  ended(): Promise<void> {
    return this.running;
  }

  /** One of the client's calls, under a number of its own: the core's answer, once it settles. */
  ask(request: Request): Promise<CoreAnswer> {
    if (this.state.kind === "closed") return Promise.reject(this.state.error);
    const call = ++this.calls;
    const given: Asked = { ...request, call };
    if (given.kind === "start") {
      if (this.ending !== undefined)
        return Promise.reject(
          new EmbeddedInvariantError("the replication client is already started"),
        );
      const running = new Promise<void>((resolve, reject) => {
        this.ending = { resolve, reject };
      });
      running.catch(() => undefined);
      this.running = running;
    }
    const answered = new Promise<CoreAnswer>((resolve, reject) => {
      this.answers.set(call, { resolve, reject });
      this.give(given);
    });
    if (given.kind !== "start") return answered;
    return answered.catch((error: unknown) => {
      this.release();
      throw error;
    });
  }

  /**
   * Gives the client one frame of `socket`, answering once it took it, or `false` once no client
   * reads them: a socket that can stop reading waits for this before it reads the next.
   */
  frame(socket: number, text: string): Promise<boolean> {
    if (!this.reading) return Promise.resolve(false);
    return new Promise((resolve) => {
      this.frames.add(resolve);
      this.give({ kind: "frame", socket, text });
    });
  }

  /** Queues `input` for the turn's exchange. */
  give(input: CoreInput): void {
    if (this.state.kind === "closed") return;
    writeInput(this.inputs, input);
    this.given = true;
    this.schedule();
  }

  /** Whether a client runs, so its socket's frames have a reader. */
  private get reading(): boolean {
    return this.state.kind === "open" && this.ending !== undefined;
  }

  private schedule(): void {
    if (this.scheduled || this.state.kind === "closed") return;
    this.scheduled = true;
    this.channel.port2.postMessage(null);
  }

  /** The turn's one exchange: the inputs queued since the last, and the effects it released. */
  private turn(): void {
    this.scheduled = false;
    if (this.state.kind === "closed") return;
    const inputs = this.given ? this.inputs.finish() : new Uint8Array();
    this.inputs = new Writer();
    this.given = false;
    let busy: boolean;
    const effects: CoreEffect[] = [];
    try {
      busy = Reader.reply(this.addon.exchange(getTimerTime(), getWallTime(), inputs), (input) => {
        const stepped = input.bool();
        while (!input.done) effects.push(readEffect(input));
        return stepped;
      });
    } catch (error) {
      this.end(storageError(error));
      return;
    }
    for (const effect of effects) this.perform(effect);
    if (busy) this.schedule();
  }

  private perform(effect: CoreEffect): void {
    switch (effect.kind) {
      case "settle": {
        const answer = this.answers.get(effect.call);
        this.answers.delete(effect.call);
        if (effect.answer.kind === "failed") answer?.reject(storageError(effect.answer.message));
        else answer?.resolve(effect.answer);
        return;
      }
      case "connect":
        void this.connect(effect.socket, effect.url, effect.convexClientHeader);
        return;
      case "send":
        void this.send(effect.socket, effect.message);
        return;
      case "taken": {
        const taken = this.frames.values().next().value;
        if (taken !== undefined) {
          this.frames.delete(taken);
          taken(true);
        }
        return;
      }
      case "close":
        void this.host.close(effect.socket).catch(() => undefined);
        return;
      case "auth":
        void this.auth(effect.op, effect.forceRefreshToken);
        return;
      case "upload":
        void this.upload(effect.op, effect.upload);
        return;
      case "download":
        void this.download(effect.op, effect.url, effect.stage, effect.chunk);
        return;
      case "backoff":
        void this.host.backoff().catch(() => undefined);
        return;
      case "synced":
        void this.host.synced().catch(() => undefined);
        return;
      case "notify":
        void this.notify(effect.op, effect.tick);
        return;
      case "ended": {
        const ending = this.ending;
        this.release();
        if (effect.failure === undefined) ending?.resolve();
        else ending?.reject(storageError(effect.failure));
        return;
      }
    }
  }

  private async connect(socket: number, url: string, header: string): Promise<void> {
    try {
      await this.host.connect(socket, url, header);
      this.give({ kind: "connected", socket });
    } catch (error) {
      this.give({ kind: "connected", socket, failure: errorMessage(error) });
    }
  }

  /** A send the host could not make closes its socket. */
  private async send(socket: number, message: string): Promise<void> {
    try {
      await this.host.send(socket, message);
    } catch (error) {
      this.give({ kind: "closed", socket, reason: errorMessage(error) });
    }
  }

  private async auth(op: number, forceRefreshToken: boolean): Promise<void> {
    try {
      const token = await this.host.auth(forceRefreshToken);
      this.give({ kind: "token", op, ...(token === null ? {} : { token }) });
    } catch (error) {
      this.give({ kind: "token", op, failure: errorMessage(error) });
    }
  }

  private async upload(op: number, upload: Upload): Promise<void> {
    try {
      this.give({ kind: "uploaded", op, reply: await this.host.upload(upload) });
    } catch (error) {
      this.give({ kind: "uploaded", op, failure: errorMessage(error) });
    }
  }

  private async download(op: number, url: string, stage: number, chunk: number): Promise<void> {
    try {
      this.give({ kind: "downloaded", op, status: await this.host.download(url, stage, chunk) });
    } catch (error) {
      this.give({ kind: "downloaded", op, failure: errorMessage(error) });
    }
  }

  /** The client grants no frame while a notify is unanswered, so it is answered either way. */
  private async notify(op: number, tick: Tick): Promise<void> {
    try {
      await this.host.notify(tick);
    } finally {
      this.give({ kind: "notified", op });
    }
  }

  /** Ends the loop: every call still waiting, and the client's end, settle with `error`. */
  private end(error: Error): void {
    if (this.state.kind === "closed") return;
    this.state = { kind: "closed", error };
    this.channel.port1.close();
    for (const answer of this.answers.values()) answer.reject(error);
    this.answers.clear();
    this.ending?.reject(error);
    this.release();
  }

  /** No client reads frames any more: every one still given answers `false`. */
  private release(): void {
    this.ending = undefined;
    const frames = this.frames;
    this.frames = new Set();
    for (const taken of frames) taken(false);
  }
}
