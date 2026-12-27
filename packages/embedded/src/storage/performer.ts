import {
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
  embeddedFailure,
  errorMessage,
  storageError,
} from "../lib/error";
import {
  readEffect,
  reply,
  type CoreAnswer,
  type CoreEffect,
  type CoreInput,
  type FetchRequest,
  type Upload,
} from "./call";
import type { Host } from "./host";
import type { Peer } from "./peer";
import type { Slot } from "./slot";
import { Transition } from "../lib/transition";
import { decodeTick } from "./shape";
import type { Turn, Unknown } from "../../../../docs/spec/storage/end.md";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { Landed, Taken } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Ended,
  Performed,
  Slotted,
  Sockets,
  Sourced,
  Turned,
  Wiped,
} from "../../../../docs/spec/runtime/port.yaml";

type State = { kind: "open" } | { kind: "closed"; error: Error };

interface Inputs {
  give(input: CoreInput): void;
}

interface Answer {
  resolve(answer: CoreAnswer): void;
  reject(error: unknown): void;
  told: ((answer: CoreAnswer, transition: Transition) => void) | undefined;
  readonly ordered: boolean;
  readonly write: boolean;
}

type Asked = Exclude<Extract<CoreInput, { call: number }>, { kind: "abandon" }>;
type Request = {
  [Kind in Asked["kind"]]: Omit<Extract<Asked, { kind: Kind }>, "call">;
}[Asked["kind"]];

/** {@link Performed} {@link Turned} */
export interface Step {
  readonly busy: boolean;
  readonly wake?: number;
}

export class Performer {
  state: State = { kind: "open" };
  private readonly answers = new Map<number, Answer>();
  private calls = 0;
  private frames = new Map<number, Array<(unread: string | undefined) => void>>();
  /** {@link Performed} */
  private delivering: Promise<void> | undefined;
  /** {@link Performed} {@link Taken} */
  private readonly taking = new Map<number, (transition: Transition) => void>();
  /** {@link Performed} {@link Taken} */
  private untaken = 0;
  private behind: CoreEffect[] = [];
  /** {@link Landed} */
  private stamp: number | undefined;
  /** {@link Device} */
  handed: number | undefined;
  // docs/spec/runtime/kernel.yaml, Acked
  applying: number | undefined;
  private told: number | undefined;

  constructor(
    private readonly inputs: Inputs,
    private readonly host: Host,
    private readonly peer: Peer,
  ) {}

  ask(request: Request): Promise<CoreAnswer> {
    return this.open(request).answered;
  }

  /** {@link Device} {@link Taken} */
  open(
    request: Request,
    told?: (answer: CoreAnswer, transition: Transition) => void,
    taken?: (transition: Transition) => void,
  ): { call: number; answered: Promise<CoreAnswer> } {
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
    const ordered = given.kind === "call" || given.kind === "commit";
    const mutation = given.kind === "call" && given.request.kind === "mutation";
    const write = given.kind === "commit" || mutation;
    if (mutation) this.untaken++;
    const answered = new Promise<CoreAnswer>((resolve, reject) => {
      this.answers.set(call, { resolve, reject, told, ordered, write });
      if (taken !== undefined) this.taking.set(call, taken);
      try {
        this.pass(given);
      } catch (error) {
        this.answers.delete(call);
        this.taking.delete(call);
        if (mutation && this.state.kind === "open") this.untaken--;
        throw error;
      }
    });
    return { call, answered };
  }

  /** {@link Taken} */
  exchanging(): void {
    this.untaken = 0;
  }

  /** {@link Sockets} */
  frame(socket: number, text: string): Promise<string | undefined> {
    if (this.state.kind === "closed") return Promise.resolve(this.state.error.message);
    return new Promise((resolve) => {
      const held = this.frames.get(socket);
      if (held === undefined) this.frames.set(socket, [resolve]);
      else held.push(resolve);
      this.pass({ kind: "frame", socket, text });
    });
  }

  give(input: CoreInput): void {
    if (this.state.kind === "open") this.pass(input);
  }

  // docs/spec/runtime/kernel.yaml, Acked
  private pass(input: CoreInput): void {
    const { applying: provider, handed: landed } = this;
    if (provider !== undefined && landed !== undefined && landed !== this.told) {
      this.told = landed;
      this.inputs.give({ kind: "applied", provider, landed });
    }
    this.inputs.give(input);
  }

  /** {@link Performed} {@link Turn} {@link Taken} */
  receive(bytes: Uint8Array): Step {
    if (this.state.kind === "closed") return { busy: false };
    let effects: CoreEffect[] = [];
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
    for (const effect of effects) if (effect.kind === "took") this.untaken -= effect.writes;
    if (this.untaken > 0) {
      try {
        for (const effect of effects) {
          if (!this.serve(effect)) this.behind.push(effect);
          else if (effect.kind === "ended") return { busy: false };
        }
      } catch (error) {
        this.fail(error);
        return { busy: false };
      }
      return step;
    }
    if (this.behind.length > 0) effects = this.release(effects);
    // docs/spec/queries/watches.yaml, Taken
    const took = this.calls;
    let transition = new Transition(this.stamp);
    let hand = this.hand(transition);
    let thrown: { error: unknown } | undefined;
    try {
      for (const effect of effects) {
        if (effect.kind === "landed") {
          transition.end(this.delivering);
          this.stamp = effect.at;
          transition = new Transition(effect.at);
          hand = this.hand(transition);
        } else this.perform(effect, transition, hand);
      }
    } catch (error) {
      thrown = { error };
    }
    transition.defer(() => this.taken(took, transition));
    transition.end(this.delivering);
    if (thrown === undefined) return step;
    this.fail(thrown.error);
    return { busy: false };
  }

  /** {@link Ended} {@link Unknown} */
  fail(error: unknown): void {
    if (this.state.kind === "closed") return;
    const failure = storageError(error);
    const ended =
      failure instanceof EmbeddedError
        ? failure
        : new EmbeddedError("EMBEDDED_RUNTIME", `embedded store ended: ${failure.message}`, {
            cause: error,
          });
    this.close(ended, new IndeterminateMutationError(ended.message, { cause: ended }));
    this.host.end(ended);
  }

  /** {@link Ended} */
  close(error: Error, written: Error = error): void {
    if (this.state.kind === "closed") return;
    this.state = { kind: "closed", error };
    for (const answer of this.answers.values()) answer.reject(answer.write ? written : error);
    this.answers.clear();
    this.taking.clear();
    this.untaken = 0;
    this.behind = [];
    const frames = this.frames;
    this.frames = new Map();
    for (const held of frames.values()) for (const unread of held) unread(error.message);
  }

  /** {@link Taken} */
  private release(effects: CoreEffect[]): CoreEffect[] {
    const held = [...this.behind, ...effects];
    this.behind = [];
    let landed: CoreEffect | undefined;
    const rest: CoreEffect[] = [];
    for (const effect of held) {
      if (effect.kind === "landed") landed = effect;
      else rest.push(effect);
    }
    return landed === undefined ? rest : [landed, ...rest];
  }

  /** {@link Taken} */
  private taken(took: number, transition: Transition): void {
    for (const [call, taken] of this.taking) {
      if (call > took) return;
      this.taking.delete(call);
      taken(transition);
    }
  }

  /** {@link Landed} */
  private hand(transition: Transition): () => void {
    return () => {
      this.handed = transition.landed;
    };
  }

  /** {@link Performed} {@link Taken} {@link Ended} */
  private serve(effect: CoreEffect): boolean {
    switch (effect.kind) {
      case "advertise":
        return true;
      case "browse":
        this.peer.browse(effect.add, effect.drop);
        return true;
      case "listen":
        this.peer.listen(effect.contract, effect.schema, effect.relay);
        return true;
      case "unlisten":
        this.peer.unlisten();
        return true;
      case "dial":
        this.peer.dial(effect.key, effect.addresses, effect.relay);
        return true;
      case "transmit":
        this.peer.transmit(effect.link, effect.channel, effect.bytes);
        return true;
      case "channel":
        this.peer.channel(effect.link);
        return true;
      case "unlink":
        this.peer.unlink(effect.link, effect.refusal);
        return true;
      case "connect":
        void this.connect(effect.socket, effect.url, effect.convexClientHeader);
        return true;
      case "send":
        void this.send(effect.socket, effect.message);
        return true;
      case "taken": {
        const held = this.frames.get(effect.socket);
        held?.shift()?.(undefined);
        if (held?.length === 0) this.frames.delete(effect.socket);
        return true;
      }
      case "close":
        void this.host.close(effect.socket).catch(() => undefined);
        return true;
      case "auth":
        void this.auth(effect.op, effect.provider, effect.forceRefreshToken);
        return true;
      case "upload":
        void this.upload(effect.op, effect.upload);
        return true;
      case "download":
        void this.download(effect.op, effect.url, effect.chunk);
        return true;
      case "cancel":
        this.host.cancel(effect.op);
        return true;
      case "fetch":
        void this.fetch(effect.op, effect.request);
        return true;
      case "slot":
        void this.slot(effect.op, effect.name);
        return true;
      case "fill":
        void this.fill(effect.op, effect.name, effect.secret);
        return true;
      case "empty":
        void this.empty(effect.op, effect.name);
        return true;
      case "mark":
        this.give({ kind: "marked", op: effect.op });
        return true;
      case "ended":
        this.fail(embeddedFailure(effect.failure));
        return true;
      default:
        return false;
    }
  }

  /** {@link Performed} {@link Ended} */
  private perform(effect: CoreEffect, transition: Transition, hand: () => void): void {
    if (this.serve(effect)) return;
    switch (effect.kind) {
      case "landed":
      case "took":
        return;
      case "peers": {
        const counts = this.peer.counts();
        const { peers } = this.host;
        const number = (peers.get()?.number ?? 0) + 1;
        const { report } = effect;
        peers.write(counts === undefined ? { number, report } : { number, report, counts });
        return;
      }
      case "keys":
        this.host.keys.write(effect.report);
        return;
      case "settle": {
        const answer = this.answers.get(effect.call);
        this.answers.delete(effect.call);
        const settle = () => {
          answer?.told?.(effect.answer, transition);
          if (effect.answer.kind === "failed")
            answer?.reject(embeddedFailure(effect.answer.failure));
          else answer?.resolve(effect.answer);
        };
        // docs/spec/mutations/settlement.yaml, Urls
        if (answer?.ordered === true) {
          transition.defer(hand);
          transition.defer(settle);
        } else settle();
        return;
      }
      case "identity":
        this.host.change(effect.provider, effect.reported);
        return;
      case "moved":
        this.host.enters.tell(effect.key);
        return;
      case "holder":
        this.host.holders.tell(effect.provider);
        return;
      case "attend":
        this.host.attend(effect.client);
        return;
      case "deposed":
        this.host.deposals.tell(embeddedFailure(effect.failure));
        return;
      case "trace":
        this.host.faults.tell(effect.span, effect.failure);
        return;
      case "span":
        this.host.spans.tell(effect.span);
        return;
      case "log":
        this.host.logs.tell(effect.provider, effect.logged);
        return;
      case "tick":
        this.host.turns.tell(decodeTick(effect.tick));
        return;
      case "status":
        this.host.reports.tell(effect.status);
        return;
      case "publish": {
        transition.defer(hand);
        const delivery = this.host.publish(effect.subscribers, {
          answer: effect.answer,
          edits: effect.edits,
          puts: effect.puts,
          transition,
          owed: effect.owed,
        });
        if (delivery !== undefined) this.deliver(delivery);
        return;
      }
      case "urls": {
        this.host.leases.tell(effect.held, []);
        const { released } = effect;
        if (released.length === 0) return;
        if (this.delivering === undefined) this.host.leases.tell([], released);
        else void this.delivering.then(() => this.host.leases.tell([], released));
        return;
      }
      case "migrated":
        this.host.migrations.tell(effect.phase, effect.records);
        return;
      case "terminal":
        this.host.faults.tell("replication.ended", effect.failure);
        return;
      case "keyed":
        this.host.device.write(effect.key);
        return;
      case "share":
        this.host.invites.write({ link: effect.link, token: effect.token });
        return;
    }
  }

  /** {@link Slotted} {@link Wiped} */
  private async slot(op: number, name: string): Promise<void> {
    try {
      const secret = await this.held().read(name);
      this.give({
        kind: "slotted",
        op,
        marker: false,
        ...(secret === undefined ? {} : { secret }),
      });
    } catch (error) {
      this.give({
        kind: "slotted",
        op,
        marker: false,
        failure: { kind: "refused", message: errorMessage(error) },
      });
    }
  }

  /** {@link Slotted} */
  private async fill(op: number, name: string, secret: Uint8Array): Promise<void> {
    try {
      await this.held().fill(name, secret);
      this.give({ kind: "filled", op });
    } catch (error) {
      this.give({ kind: "filled", op, failure: { kind: "refused", message: errorMessage(error) } });
    } finally {
      secret.fill(0);
    }
  }

  /** {@link Slotted} */
  private async empty(op: number, name: string): Promise<void> {
    try {
      await this.held().empty(name);
      this.give({ kind: "emptied", op });
    } catch (error) {
      this.give({
        kind: "emptied",
        op,
        failure: { kind: "refused", message: errorMessage(error) },
      });
    }
  }

  /** {@link Slotted} */
  private held(): Slot {
    const slot = this.host.slot;
    if (slot === undefined)
      throw new EmbeddedInvariantError("the core asked for a secret slot this host does not keep");
    return slot;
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

  /** {@link Sourced} */
  async auth(op: number, provider: number, forceRefreshToken: boolean): Promise<void> {
    try {
      const token = await this.host.auth(forceRefreshToken, provider);
      this.give({ kind: "token", op, ...(token === null ? {} : { token }) });
    } catch (error) {
      this.give({ kind: "token", op, failure: { kind: "provider", message: errorMessage(error) } });
    }
  }

  private async fetch(op: number, request: FetchRequest): Promise<void> {
    try {
      const reply = await this.host.fetch(request);
      this.give({ kind: "fetched", op, result: { kind: "replied", reply } });
    } catch (error) {
      this.give({
        kind: "fetched",
        op,
        result: { kind: "failed", failure: { kind: "network", message: errorMessage(error) } },
      });
    }
  }

  private async upload(op: number, upload: Upload): Promise<void> {
    try {
      const reply = await this.host.upload(op, upload);
      this.give({ kind: "uploaded", op, result: { kind: "replied", reply } });
    } catch (error) {
      this.give({
        kind: "uploaded",
        op,
        result: { kind: "failed", failure: { kind: "network", message: errorMessage(error) } },
      });
    }
  }

  private async download(op: number, url: string, chunk: number): Promise<void> {
    try {
      const status = await this.host.download(op, url, chunk);
      this.give({ kind: "downloaded", op, result: { kind: "replied", status } });
    } catch (error) {
      this.give({
        kind: "downloaded",
        op,
        result: { kind: "failed", failure: { kind: "network", message: errorMessage(error) } },
      });
    }
  }
}
