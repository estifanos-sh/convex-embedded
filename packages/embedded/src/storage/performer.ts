import { EmbeddedInvariantError, embeddedFailure, errorMessage, storageError } from "../lib/error";
import {
  readEffect,
  reply,
  type CoreAnswer,
  type CoreEffect,
  type CoreInput,
  type FetchRequest,
  type Tick,
  type Upload,
} from "./call";
import type { Host } from "./host";

type State = { kind: "open" } | { kind: "closed"; error: Error };

interface Inputs {
  give(input: CoreInput): void;
}

interface Answer {
  resolve(answer: CoreAnswer): void;
  reject(error: unknown): void;
}

type Asked = Exclude<Extract<CoreInput, { call: number }>, { kind: "abandon" }>;
type Request = {
  [Kind in Asked["kind"]]: Omit<Extract<Asked, { kind: Kind }>, "call">;
}[Asked["kind"]];

/**
 * What a turn left owed: more work now, or, once idle, the monotonic instant (`getTimerTime`) the
 * core asks its host's one timer to wake it at, the earliest of its clocks.
 */
export interface Step {
  readonly busy: boolean;
  readonly wake?: number;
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
  private frames = new Map<number, Array<(taken: boolean) => void>>();
  /**
   * Ends once every publication the host is still delivering has. The settlement of a call or a
   * commit waits behind it, as the core released it behind the publications of the watches it
   * reached; the host's own calls, which a delivery itself waits on, do not.
   */
  private delivering: Promise<void> | undefined;
  private readonly ordered = new Set<number>();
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

  open(request: Request): { call: number; answered: Promise<CoreAnswer> } {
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
    if (given.kind === "call" || given.kind === "commit") this.ordered.add(call);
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
      const held = this.frames.get(socket);
      if (held === undefined) this.frames.set(socket, [resolve]);
      else held.push(resolve);
      this.inputs.give({ kind: "frame", socket, text });
    });
  }

  give(input: CoreInput): void {
    if (this.state.kind === "open") this.inputs.give(input);
  }

  /** Performs the effects a turn released and answers what it left owed. */
  receive(bytes: Uint8Array): Step {
    if (this.state.kind === "closed") return { busy: false };
    const effects: CoreEffect[] = [];
    let step: Step;
    try {
      step = reply(bytes, (input) => {
        const busy = input.bool();
        const wake = input.bool() ? input.f64() : undefined;
        while (!input.done) effects.push(readEffect(input));
        return wake === undefined ? { busy } : { busy, wake };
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
    this.ordered.clear();
    this.ending?.reject(error);
    this.release();
  }

  private perform(effect: CoreEffect): void {
    switch (effect.kind) {
      case "settle": {
        const answer = this.answers.get(effect.call);
        this.answers.delete(effect.call);
        const settle = () => {
          if (effect.answer.kind === "failed")
            answer?.reject(embeddedFailure(effect.answer.failure));
          else answer?.resolve(effect.answer);
        };
        const ordered = this.ordered.delete(effect.call);
        if (ordered && this.delivering !== undefined) void this.delivering.then(settle);
        else settle();
        return;
      }
      case "connect":
        void this.connect(effect.socket, effect.url, effect.convexClientHeader);
        return;
      case "send":
        void this.send(effect.socket, effect.message);
        return;
      case "taken": {
        const held = this.frames.get(effect.socket);
        held?.shift()?.(true);
        if (held?.length === 0) this.frames.delete(effect.socket);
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
      case "cancel":
        this.host.cancel(effect.op);
        return;
      case "identity":
        this.host.change(effect.provider, effect.authenticated);
        return;
      case "moved":
        this.host.enter(effect.key);
        return;
      case "trace":
        this.host.fault(effect.span, effect.error);
        return;
      case "notify":
        void this.notify(effect.op, effect.tick);
        return;
      case "fetch":
        void this.fetch(effect.op, effect.request);
        return;
      case "publish": {
        const delivery = this.host.publish(effect.watch, effect.at, effect.answer);
        if (delivery !== undefined) this.deliver(delivery);
        return;
      }
      case "ended": {
        const ending = this.ending;
        this.release();
        if (effect.failure === undefined) ending?.resolve();
        else ending?.reject(embeddedFailure(effect.failure));
        return;
      }
    }
  }

  private deliver(delivery: Promise<void>): void {
    const ended = delivery.catch(() => undefined);
    const behind = this.delivering === undefined ? ended : this.delivering.then(() => ended);
    this.delivering = behind;
    void behind.then(() => {
      if (this.delivering === behind) this.delivering = undefined;
    });
  }

  private async connect(socket: number, url: string, header: string): Promise<void> {
    try {
      await this.host.connect(socket, url, header);
      this.give({ kind: "connected", socket });
    } catch (error) {
      this.give({
        kind: "connected",
        socket,
        failure: { kind: "network", message: errorMessage(error) },
      });
    }
  }

  private async send(socket: number, message: string): Promise<void> {
    try {
      await this.host.send(socket, message);
    } catch (error) {
      this.give({ kind: "closed", socket, reason: `FailedToSendMessage: ${errorMessage(error)}` });
    }
  }

  private async auth(op: number, provider: number, forceRefreshToken: boolean): Promise<void> {
    try {
      const token = await this.host.auth(forceRefreshToken, provider);
      this.give({ kind: "token", op, ...(token === null ? {} : { token }) });
    } catch (error) {
      this.give({ kind: "token", op, failure: { kind: "provider", message: errorMessage(error) } });
    }
  }

  private async fetch(op: number, request: FetchRequest): Promise<void> {
    try {
      this.give({ kind: "fetched", op, reply: await this.host.fetch(request) });
    } catch (error) {
      this.give({
        kind: "fetched",
        op,
        failure: { kind: "network", message: errorMessage(error) },
      });
    }
  }

  private async upload(op: number, upload: Upload): Promise<void> {
    try {
      this.give({ kind: "uploaded", op, reply: await this.host.upload(op, upload) });
    } catch (error) {
      this.give({
        kind: "uploaded",
        op,
        failure: { kind: "network", message: errorMessage(error) },
      });
    }
  }

  private async download(op: number, url: string, chunk: number): Promise<void> {
    try {
      this.give({ kind: "downloaded", op, status: await this.host.download(op, url, chunk) });
    } catch (error) {
      this.give({
        kind: "downloaded",
        op,
        failure: { kind: "network", message: errorMessage(error) },
      });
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
    this.frames = new Map();
    for (const held of frames.values()) for (const taken of held) taken(false);
  }
}
