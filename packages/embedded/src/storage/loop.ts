import { EmbeddedClosedError } from "../lib/error";
import { Writer, type Room } from "../lib/writer";
import { getTimerTime, getWallTime } from "../lib/time";
import { writeInput, type CoreInput, type Transport } from "./call";
import type { Host } from "./host";
import { Peer } from "./peer";
import { Performer } from "./performer";
import type { Start } from "../../../../docs/spec/runtime/thread.yaml";
import type { Slot } from "../../../../docs/spec/sync/keys.yaml";
import type { Turns } from "../../../../docs/spec/storage/lifecycle.yaml";

/**
 * A store artifact's core, reached synchronously on the one thread that opened it. `room`, when
 * the artifact has one, is where a turn's inputs are written, so `exchange` reads them in place.
 */
export interface CoreAddon {
  readonly room?: Room;
  call(monoMs: number, wallMs: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  exchange(monoMs: number, wallMs: number, inputs: Uint8Array<ArrayBuffer>): Uint8Array;
  close(monoMs: number, wallMs: number): Promise<void> | void;
}

const MAX_WAKE_MS = 2_147_483_647;

interface Queue {
  post(turn: () => void): void;
  close(): void;
}

/** {@link Start}: a Node or Bun thread's turn builds no `MessageEvent`. */
class Immediate implements Queue {
  post(turn: () => void): void {
    setImmediate(turn);
  }

  close(): void {}
}

/**
 * A browser's worker, whose one zero-delay task is a port's message. A started port is rooted by
 * the runtime, so its idle handler reaches the loop weakly: a strong one would pin the store past
 * its finalizer, which closes a store the application dropped.
 */
class Channel implements Queue {
  private readonly channel = new MessageChannel();
  private readonly idle: () => void;

  constructor(turn: () => void) {
    this.idle = turn;
    this.channel.port1.onmessage = this.idle;
  }

  post(turn: () => void): void {
    // The queued message holds nothing, so a store whose open only awaits this turn would be
    // collected with it: the handler holds the loop until the turn runs.
    this.channel.port1.onmessage = () => {
      this.channel.port1.onmessage = this.idle;
      turn();
    };
    this.channel.port2.postMessage(null);
  }

  close(): void {
    this.channel.port1.close();
    this.channel.port2.close();
  }
}

/** {@link Turns} */
type Phase =
  | { kind: "open"; turn: Turn }
  | { kind: "fenced"; turn: Turn; done: Promise<void> }
  | { kind: "ended"; error: Error }
  | { kind: "closed" };

type Timer = ReturnType<typeof setTimeout> & { unref?(): void };

type Turn = { kind: "idle" } | { kind: "queued" } | { kind: "armed"; wake: Timer };

/**
 * A queued turn continues only after the open, an input, a store call, or a busy maintenance unit:
 * the open's turn asks for the device's key ({@link Slot}) with no call made.
 */
export class Loop implements Transport {
  readonly client: Performer;
  /** The turn's inputs, one writer and its buffer kept across turns. */
  private readonly inputs: Writer;
  private phase: Phase = { kind: "open", turn: { kind: "idle" } };
  /**
   * The inputs that carry a seed ({@link Slot}), written last in their turn so no later write moves
   * the buffer and leaves a copy behind, and wiped with the buffer once the core read them.
   */
  private sealed: Extract<CoreInput, { kind: "slotted" }>[] = [];
  private readonly queue: Queue;
  private readonly peer: Peer;

  constructor(
    private readonly addon: CoreAddon,
    host: Host,
  ) {
    this.peer = new Peer(addon, host.endpoints, this, host);
    this.client = new Performer(this, host, this.peer);
    this.inputs = new Writer(64, addon.room);
    const weak = new WeakRef(this);
    this.queue =
      typeof setImmediate === "function"
        ? new Immediate()
        : new Channel(() => weak.deref()?.turn());
    host.ended((error) => weak.deref()?.end(error));
    this.schedule();
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    if (this.phase.kind === "ended") throw this.phase.error;
    if (this.client.state.kind === "closed") throw this.client.state.error;
    const reply = this.addon.call(getTimerTime(), getWallTime(), request, tail);
    this.schedule();
    return reply;
  }

  /**
   * Asks the core to close, which answers once the store has closed, and then frees it. A core
   * the client already failed is freed without the ask, and closes here to its end.
   */
  close(): Promise<void> {
    const { phase } = this;
    if (phase.kind === "fenced") return phase.done;
    if (phase.kind === "closed") return Promise.resolve();
    const done = Promise.withResolvers<void>();
    const turn: Turn = phase.kind === "ended" ? { kind: "idle" } : phase.turn;
    this.phase = { kind: "fenced", turn, done: done.promise };
    this.shutdown()
      .then(() => {
        this.phase = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  give(input: CoreInput): void {
    const { phase } = this;
    if (phase.kind === "ended" || phase.kind === "closed" || this.client.state.kind === "closed") {
      if (input.kind === "slotted") input.secret?.fill(0);
      return;
    }
    if (input.kind === "slotted" && input.secret !== undefined) this.sealed.push(input);
    else this.write(input);
    this.schedule();
  }

  /**
   * Writes `input` after the turn's inputs, whole or not at all: a field that refuses to encode
   * throws to the giver, and the bytes written before it would be read as the next input.
   */
  private write(input: CoreInput): void {
    const { length } = this.inputs;
    try {
      writeInput(this.inputs, input);
    } catch (error) {
      this.inputs.clear(length);
      throw error;
    }
  }

  /** Runs the turn an input queued now, in the caller's task, ahead of every task queued before. */
  step(): void {
    this.turn();
  }

  private schedule(): void {
    const { phase } = this;
    if (phase.kind === "ended" || phase.kind === "closed" || phase.turn.kind === "queued") return;
    if (this.client.state.kind === "closed") return;
    if (phase.turn.kind === "armed") clearTimeout(phase.turn.wake);
    this.phase = { ...phase, turn: { kind: "queued" } };
    this.queue.post(() => this.turn());
  }

  private turn(): void {
    const { phase } = this;
    if (phase.kind === "ended" || phase.kind === "closed" || phase.turn.kind !== "queued") return;
    this.phase = { ...phase, turn: { kind: "idle" } };
    if (this.client.state.kind === "closed") return;
    const sealed = this.sealed;
    this.sealed = [];
    try {
      this.client.exchanging();
      let reply: Uint8Array;
      // The seeds are wiped once the core read them and before the reply's effects run: an
      // effect gives the next turn's inputs into the same buffer, which a later wipe would zero.
      try {
        for (const input of sealed) this.write(input);
        reply = this.addon.exchange(getTimerTime(), getWallTime(), this.inputs.finish());
      } finally {
        if (sealed.length > 0) this.wipe(sealed);
        this.inputs.clear();
      }
      const step = this.client.receive(reply);
      if (step.busy) this.schedule();
      else this.arm(step.wake);
    } catch (error) {
      this.client.fail(error);
    }
  }

  /** Zeroes the seeds `sealed` carried, and the buffer they were written to. */
  private wipe(sealed: readonly Extract<CoreInput, { kind: "slotted" }>[]): void {
    this.inputs.wipe();
    for (const input of sealed) input.secret?.fill(0);
  }

  /**
   * The host's one timer, at the monotonic instant the core named, the earliest of
   * its clocks: it posts the turn that fires what came due, and each idle turn names the next.
   */
  private arm(at: number | undefined): void {
    const { phase } = this;
    if (at === undefined || phase.kind === "ended" || phase.kind === "closed") return;
    if (phase.turn.kind !== "idle") return;
    const weak = new WeakRef(this);
    const wake: Timer = setTimeout(
      () => weak.deref()?.woke(wake),
      Math.min(Math.max(0, Math.ceil(at - getTimerTime())), MAX_WAKE_MS),
    );
    wake.unref?.();
    this.phase = { ...phase, turn: { kind: "armed", wake } };
  }

  private woke(wake: Timer): void {
    const { phase } = this;
    if (phase.kind === "ended" || phase.kind === "closed") return;
    if (phase.turn.kind !== "armed" || phase.turn.wake !== wake) return;
    this.phase = { ...phase, turn: { kind: "idle" } };
    this.schedule();
  }

  /** {@link Turns} */
  private end(error: Error): void {
    this.release();
    if (this.phase.kind === "open") this.phase = { kind: "ended", error };
  }

  private release(): void {
    this.peer.close();
    const { phase } = this;
    if ((phase.kind === "open" || phase.kind === "fenced") && phase.turn.kind === "armed") {
      clearTimeout(phase.turn.wake);
      this.phase = { ...phase, turn: { kind: "idle" } };
    }
    this.queue.close();
  }

  private async shutdown(): Promise<void> {
    let failure: unknown;
    if (this.client.state.kind === "open") {
      try {
        await this.client.ask({ kind: "close" });
      } catch (error) {
        failure = error;
      }
    }
    this.client.close(new EmbeddedClosedError("the store was closed"));
    if (this.sealed.length > 0) this.wipe(this.sealed);
    this.sealed = [];
    this.release();
    this.inputs.clear();
    await this.addon.close(getTimerTime(), getWallTime());
    if (failure !== undefined) throw failure;
  }
}
