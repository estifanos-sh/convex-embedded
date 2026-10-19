import { EmbeddedInvariantError, errorMessage, storageError } from "../lib/error";
import { Reader } from "../lib/reader";
import {
  readEffect,
  type CoreAnswer,
  type CoreEffect,
  type CoreInput,
  type Stand,
  type Tick,
  type Upload,
} from "./call";
import type { Host } from "./host";
import { decodeIdentity } from "./shape";
import type { Grant } from "./types";

type State = { kind: "open" } | { kind: "closed"; error: Error };

interface Inputs {
  give(input: CoreInput): void;
}

interface Answer {
  resolve(answer: CoreAnswer): void;
  reject(error: unknown): void;
}

type Asked = Exclude<Extract<CoreInput, { call: number }>, { kind: "done" | "abandon" }>;
type Request = {
  [Kind in Asked["kind"]]: Omit<Extract<Asked, { kind: Kind }>, "call">;
}[Asked["kind"]];

/** A call the core was asked to let run: its id, and what it is granted once it may. */
export interface Hold {
  readonly call: number;
  readonly granted: Promise<Grant | undefined>;
}

export interface Step {
  readonly busy: boolean;
  readonly schedule?: number;
}

interface Ending {
  resolve(): void;
  reject(error: unknown): void;
}

export class Performer {
  state: State = { kind: "open" };
  private readonly answers = new Map<number, Answer>();
  private calls = 0;
  private ending: Ending | undefined;
  private frames = new Set<(taken: boolean) => void>();
  private running: Promise<void> = Promise.resolve();

  constructor(
    private readonly inputs: Inputs,
    private readonly host: Host,
  ) {}

  get ended(): Promise<void> {
    return this.running;
  }

  ask(request: Request): Promise<CoreAnswer> {
    return this.open(request).answered;
  }

  /**
   * A call of the application: `granted` is the store's moves and the identity the call runs as
   * once the core lets it run, or `undefined` when the call needs a partition the store is not
   * in. The host ends it with `done`.
   */
  hold(exclusive: boolean, stand: Stand): Hold {
    const { call, answered } = this.open({ kind: "call", exclusive, stand });
    return {
      call,
      granted: answered.then((answer) => {
        if (answer.kind === "left") return undefined;
        if (answer.kind !== "granted")
          throw new EmbeddedInvariantError("the core answered another call");
        return { moves: answer.moves, identity: decodeIdentity(answer.identity) };
      }),
    };
  }

  private open(request: Request): { call: number; answered: Promise<CoreAnswer> } {
    if (this.state.kind === "closed")
      return { call: 0, answered: Promise.reject(this.state.error) };
    if (this.calls === 0xffff_ffff)
      return {
        call: 0,
        answered: Promise.reject(
          new EmbeddedInvariantError("the core's call id space is exhausted"),
        ),
      };
    const call = ++this.calls;
    const given: Asked = { ...request, call };
    if (given.kind === "start") {
      if (this.ending !== undefined)
        return {
          call,
          answered: Promise.reject(
            new EmbeddedInvariantError("the replication client is already started"),
          ),
        };
      const running = new Promise<void>((resolve, reject) => {
        this.ending = { resolve, reject };
      });
      running.catch(() => undefined);
      this.running = running;
    }
    const answered = new Promise<CoreAnswer>((resolve, reject) => {
      this.answers.set(call, { resolve, reject });
      this.inputs.give(given);
    });
    if (given.kind !== "start") return { call, answered };
    return {
      call,
      answered: answered.catch((error: unknown) => {
        this.ending?.reject(error);
        this.release();
        throw error;
      }),
    };
  }

  /** A socket that can stop reading waits until the core takes its frame. */
  frame(socket: number, text: string): Promise<boolean> {
    if (this.state.kind === "closed" || this.ending === undefined) return Promise.resolve(false);
    return new Promise((resolve) => {
      this.frames.add(resolve);
      this.inputs.give({ kind: "frame", socket, text });
    });
  }

  give(input: CoreInput): void {
    if (this.state.kind === "open") this.inputs.give(input);
  }

  /**
   * Performs the effects a turn released and answers what it left owed: more work now, or, once
   * idle, the wall-clock instant in milliseconds of the next scheduled job.
   */
  receive(reply: Uint8Array): Step {
    if (this.state.kind === "closed") return { busy: false };
    const effects: CoreEffect[] = [];
    let step: Step;
    try {
      step = Reader.reply(reply, (input) => {
        const busy = input.bool();
        const schedule = input.bool() ? input.f64() : undefined;
        while (!input.done) effects.push(readEffect(input));
        return schedule === undefined ? { busy } : { busy, schedule };
      });
    } catch (error) {
      this.fail(error);
      return { busy: false };
    }
    for (const effect of effects) this.perform(effect);
    return step;
  }

  fail(error: unknown): void {
    this.close(storageError(error));
  }

  close(error: Error): void {
    if (this.state.kind === "closed") return;
    this.state = { kind: "closed", error };
    for (const answer of this.answers.values()) answer.reject(error);
    this.answers.clear();
    this.ending?.reject(error);
    this.release();
  }

  private perform(effect: CoreEffect): void {
    switch (effect.kind) {
      case "settle": {
        const answer = this.answers.get(effect.call);
        this.answers.delete(effect.call);
        if (effect.answer.kind === "failed") answer?.reject(storageError(effect.answer.message));
        else {
          if (effect.answer.kind === "tick") this.host.tap(effect.answer.tick);
          answer?.resolve(effect.answer);
        }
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
        void this.auth(effect.op, effect.provider, effect.forceRefreshToken);
        return;
      case "upload":
        void this.upload(effect.op, effect.upload);
        return;
      case "download":
        void this.download(effect.op, effect.url, effect.chunk);
        return;
      case "identity":
        this.host.change(effect.provider, effect.authenticated);
        return;
      case "moved":
        this.host.enter(effect.key);
        return;
      case "backoff":
        void this.host.backoff().catch(() => undefined);
        return;
      case "synced":
        void this.host.synced().catch(() => undefined);
        return;
      case "notify":
        this.host.tap(effect.tick);
        void this.notify(effect.op, effect.tick);
        return;
      case "job":
        this.host.job(effect.job, effect.partition);
        return;
      case "rerun":
        this.host.rerun(effect.watch, effect.run);
        return;
      case "publish":
        this.host.publish(effect.watch, effect.run, effect.at);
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

  private async send(socket: number, message: string): Promise<void> {
    try {
      await this.host.send(socket, message);
    } catch (error) {
      this.give({ kind: "closed", socket, reason: errorMessage(error) });
    }
  }

  private async auth(op: number, provider: number, forceRefreshToken: boolean): Promise<void> {
    try {
      const token = await this.host.auth(forceRefreshToken, provider);
      this.give({ kind: "token", op, ...(token === null ? {} : { token }) });
    } catch (error) {
      this.give({ kind: "token", op, failure: errorMessage(error) });
    }
  }

  private async upload(op: number, upload: Upload): Promise<void> {
    try {
      this.give({ kind: "uploaded", op, reply: await this.host.upload(op, upload) });
    } catch (error) {
      this.give({ kind: "uploaded", op, failure: errorMessage(error) });
    }
  }

  private async download(op: number, url: string, chunk: number): Promise<void> {
    try {
      this.give({ kind: "downloaded", op, status: await this.host.download(op, url, chunk) });
    } catch (error) {
      this.give({ kind: "downloaded", op, failure: errorMessage(error) });
    }
  }

  /** Notification acknowledgement releases the core's receive backpressure even on failure. */
  private async notify(op: number, tick: Tick): Promise<void> {
    try {
      await this.host.notify(tick);
    } finally {
      this.give({ kind: "notified", op });
    }
  }

  private release(): void {
    this.ending = undefined;
    const frames = this.frames;
    this.frames = new Set();
    for (const taken of frames) taken(false);
  }
}
