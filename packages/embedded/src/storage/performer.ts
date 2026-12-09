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

/**
 * What a turn left owed: more work now, or, once idle, the monotonic instant (`getTimerTime`) the
 * core asks its host's one timer to wake it at, the earliest of its clocks.
 */
export interface Step {
  readonly busy: boolean;
  readonly wake?: number;
}

/**
 * The platform's DNS-SD for a host whose library runs none (Android under React Native): the
 * core's `advertise`, `browse` and `unlisten`, which the platform performs and answers with the
 * core's `found` and `browsed` inputs (docs/spec/sync/peers.yaml, Advertised).
 */
export interface Nearby {
  advertise(key: Uint8Array, port: number): void;
  browse(add: Uint8Array, drop: Uint8Array): void;
  unadvertise(): void;
}

export class Performer {
  state: State = { kind: "open" };
  private readonly answers = new Map<number, Answer>();
  private calls = 0;
  private frames = new Map<number, Array<(unread: string | undefined) => void>>();
  /**
   * Ends once every publication the host is still delivering has. Each turn's transition ends
   * behind it, and the settlement of a call or a commit with that transition, as the core released
   * it behind the publications of the watches it reached; the host's own calls, which a delivery
   * itself waits on, do not.
   */
  private delivering: Promise<void> | undefined;
  /** {@link Taken}: each call's `taken`, in call order, until a turn that took it released. */
  private readonly taking = new Map<number, (transition: Transition) => void>();
  /** The last call given before the turn whose reply comes next began. */
  private took = 0;
  /**
   * {@link Taken}: the mutation calls given that no turn is known to have taken, and the effects
   * of every turn received while one is, held until a turn takes the last.
   */
  private untaken = 0;
  private behind: CoreEffect[] = [];
  /** The landing the core's last `landed` effect named. */
  private stamp: number | undefined;
  /**
   * The landing of the last turn whose publications or call answers were told, which a call of
   * this host's own client names ({@link Device}). Every client's releases write it, so it is that
   * one client's only where the host has one: a worker's pages name their own (`worker/port.ts`).
   */
  handed: number | undefined;

  constructor(
    private readonly inputs: Inputs,
    private readonly host: Host,
    private readonly peer: Peer,
    private readonly nearby?: Nearby,
  ) {}

  ask(request: Request): Promise<CoreAnswer> {
    return this.open(request).answered;
  }

  /**
   * Gives the core `request` and answers its number with its answer. `told` hears the answer and
   * the transition of the turn that tells it, as it is told, so before any later turn's
   * publication ({@link Device}); `taken` hears the transition of a turn that took it, after that
   * turn's publications ({@link Taken}).
   */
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
        this.inputs.give(given);
      } catch (error) {
        this.answers.delete(call);
        this.taking.delete(call);
        if (mutation && this.state.kind === "open") this.untaken--;
        throw error;
      }
    });
    return { call, answered };
  }

  /**
   * {@link Taken}: a turn begins, taking every call given before it. A transport whose turn
   * reads its inputs as it begins says so here; one that never does tells no call `taken`.
   */
  exchanging(): void {
    this.took = this.calls;
    this.untaken = 0;
  }

  /**
   * A socket that can stop reading waits until the core takes its frame, or lets it go: the
   * core answers every frame with `taken`.
   */
  frame(socket: number, text: string): Promise<string | undefined> {
    if (this.state.kind === "closed") return Promise.resolve(this.state.error.message);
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

  /**
   * Performs the effects a turn released and answers what it left owed. It never throws: a turn
   * whose effects fail to perform ends the core ({@link Turn}), after the settlements it already
   * released are told. A turn received while a mutation call given is untaken is held, and the
   * turn that takes the last performs every one held with its own as one landing, at its own, so
   * each watch hears only its last answer ({@link Taken}).
   */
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
      this.behind.push(...effects);
      return step;
    }
    if (this.behind.length > 0) effects = this.release(effects);
    const took = this.took;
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

  /**
   * The core ended under its host (a turn threw, its reply did not read, or the module under it
   * trapped): what waits on it is refused ({@link Unknown}), and the host tells its supervisor and
   * every watch.
   */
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

  /** Refuses every waiting call `error`, a write `written` when its fate is unknown. */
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

  /**
   * {@link Taken}: the effects held and then `effects`, their publications under the last landing
   * among them alone.
   */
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

  /** {@link Taken}: tells each call through `took` that a turn took it. */
  private taken(took: number, transition: Transition): void {
    for (const [call, taken] of this.taking) {
      if (call > took) return;
      this.taking.delete(call);
      taken(transition);
    }
  }

  /** Tells the host's client the landing `transition` was released behind ({@link Landed}). */
  private hand(transition: Transition): () => void {
    return () => {
      this.handed = transition.landed;
    };
  }

  private near(span: string, perform: (nearby: Nearby) => void): void {
    if (this.nearby === undefined) return;
    try {
      perform(this.nearby);
    } catch (error) {
      this.host.fault(`peer.${span}`, errorMessage(error));
    }
  }

  /**
   * Performs one effect of the turn `transition` holds: the settlement of a call or a commit is
   * told once the turn's publications are, as the core released it behind them.
   */
  private perform(effect: CoreEffect, transition: Transition, hand: () => void): void {
    switch (effect.kind) {
      case "landed":
      case "took":
        return;
      case "advertise":
        this.near("advertise", (nearby) => nearby.advertise(effect.key, effect.port));
        return;
      case "browse":
        this.peer.browse(effect.add, effect.drop);
        this.near("browse", (nearby) => nearby.browse(effect.add, effect.drop));
        return;
      case "listen":
        this.peer.listen(effect.contract, effect.schema, effect.relay);
        return;
      case "unlisten":
        this.peer.unlisten();
        this.near("unlisten", (nearby) => nearby.unadvertise());
        return;
      case "dial":
        this.peer.dial(effect.key, effect.addresses, effect.relay);
        return;
      case "transmit":
        this.peer.transmit(effect.link, effect.channel, effect.bytes);
        return;
      case "channel":
        this.peer.channel(effect.link);
        return;
      case "unlink":
        this.peer.unlink(effect.link, effect.refusal);
        return;
      case "peers": {
        const counts = this.peer.counts();
        this.host.peers.write(counts === undefined ? effect.report : { ...effect.report, counts });
        return;
      }
      case "keys":
        this.host.keys.write(effect.report);
        return;
      case "shared":
        this.host.shared.write({
          open: effect.open,
          links: effect.links,
          ...(effect.refused === undefined ? {} : { refused: effect.refused }),
        });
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
        if (answer?.ordered === true) {
          transition.defer(hand);
          transition.defer(settle);
        } else settle();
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
        held?.shift()?.(undefined);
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
      case "holder":
        this.host.hold(effect.provider);
        return;
      case "attend":
        this.host.attend(effect.client);
        return;
      case "deposed":
        this.host.depose(embeddedFailure(effect.failure));
        return;
      case "trace":
        this.host.fault(effect.span, effect.error);
        return;
      case "span":
        this.host.span(effect.span);
        return;
      case "log":
        this.host.log(effect.provider, effect.logged);
        return;
      case "tick":
        this.host.turn(decodeTick(effect.tick));
        return;
      case "status":
        this.host.report(effect.status);
        return;
      case "fetch":
        void this.fetch(effect.op, effect.request);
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
        this.host.lease(effect.held, []);
        const { released } = effect;
        if (released.length === 0) return;
        if (this.delivering === undefined) this.host.lease([], released);
        else void this.delivering.then(() => this.host.lease([], released));
        return;
      }
      case "migrated":
        this.host.migrate(effect.phase, effect.records);
        return;
      case "ended":
        this.host.fault("replication.ended", effect.failure.message);
        return;
      case "slot":
        void this.slot(effect.op, effect.name);
        return;
      case "fill":
        void this.fill(effect.op, effect.name, effect.secret);
        return;
      case "empty":
        void this.empty(effect.op, effect.name);
        return;
      case "mark":
        this.give({ kind: "marked", op: effect.op });
        return;
      case "keyed":
        this.host.device.write(effect.key);
        return;
      case "share":
        this.host.invites.write({ link: effect.link, token: effect.token });
        return;
    }
  }

  /**
   * Reads the secret slot `name` for the core's `slot` effect `op`, answered `slotted`; the loop
   * wipes the seed once the core read it.
   */
  private async slot(op: number, name: string): Promise<void> {
    try {
      const secret = await this.held().read(name);
      this.give({ kind: "slotted", op, ...(secret === undefined ? {} : { secret }) });
    } catch (error) {
      this.give({
        kind: "slotted",
        op,
        failure: { kind: "refused", message: errorMessage(error) },
      });
    }
  }

  /** Writes the core's `fill` effect `op` to the empty slot `name`, answered `filled`. */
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

  /** Removes the slot `name` for the core's `empty` effect `op`, answered `emptied`. */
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

  /** The host's secret slot, which a host whose platform performs the slot never reaches. */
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

  /** Reads the provider's token for the core's `auth` effect `op` and hands it back as `token`. */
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
}
