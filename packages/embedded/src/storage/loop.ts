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
import type { Turned, Wiped } from "../../../../docs/spec/runtime/port.yaml";
import type { Unwind } from "../../../../docs/spec/storage/end.md";
import type { Synced } from "../../../../docs/spec/runtime/addon.yaml";

/** {@link Turned} */
export interface CoreAddon {
  readonly room?: Room;
  call(monoMs: number, wallMs: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  exchange(monoMs: number, wallMs: number, inputs: Uint8Array<ArrayBuffer>): Uint8Array;
  close(monoMs: number, wallMs: number): Promise<void> | void;
  /** {@link Synced} */
  synced?(woken: () => void): void;
}

const MAX_WAKE_MS = 2_147_483_647;

interface Queue {
  post(turn: () => void): void;
  close(): void;
}

/** {@link Turned} {@link Start} */
class Immediate implements Queue {
  post(turn: () => void): void {
    setImmediate(turn);
  }

  close(): void {}
}

/** {@link Turned} */
class Channel implements Queue {
  private readonly channel = new MessageChannel();
  private readonly idle: () => void;

  constructor(turn: () => void) {
    this.idle = turn;
    this.channel.port1.onmessage = this.idle;
  }

  post(turn: () => void): void {
    // docs/spec/runtime/port.yaml, Turned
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

/** {@link Turned} {@link Slot} */
export class Loop implements Transport {
  readonly client: Performer;
  /** {@link Turned} */
  private readonly inputs: Writer;
  private phase: Phase = { kind: "open", turn: { kind: "idle" } };
  /** {@link Wiped} {@link Slot} */
  private sealed: Extract<CoreInput, { kind: "slotted" }>[] = [];
  private readonly queue: Queue;
  private readonly peer: Peer;

  constructor(
    private readonly addon: CoreAddon,
    host: Host,
  ) {
    this.peer = new Peer(addon, host.endpoints, this);
    this.client = new Performer(this, host, this.peer);
    this.inputs = new Writer(64, addon.room);
    const weak = new WeakRef(this);
    this.queue =
      typeof setImmediate === "function"
        ? new Immediate()
        : new Channel(() => weak.deref()?.turn());
    host.ended((error) => weak.deref()?.end(error));
    addon.synced?.(() => weak.deref()?.schedule());
    this.schedule();
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    if (this.phase.kind === "ended") throw this.phase.error;
    if (this.client.state.kind === "closed") throw this.client.state.error;
    const reply = this.addon.call(getTimerTime(), getWallTime(), request, tail);
    this.schedule();
    return reply;
  }

  /** {@link Turned} */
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

  /** {@link Unwind} */
  fail(error: Error): void {
    this.client.fail(error);
  }

  give(input: CoreInput): void {
    const { phase } = this;
    if (phase.kind === "ended" || phase.kind === "closed" || this.client.state.kind === "closed") {
      if (input.kind === "slotted") input.secret?.fill(0);
      return;
    }
    if (input.kind === "slotted" && input.secret !== undefined) this.sealed.push(input);
    else this.write(input);
    if (input.kind === "visibility" && input.visible) this.peer.visible();
    this.schedule();
  }

  /** {@link Turned} */
  private write(input: CoreInput): void {
    const { length } = this.inputs;
    try {
      writeInput(this.inputs, input);
    } catch (error) {
      this.inputs.clear(length);
      throw error;
    }
  }

  /** {@link Turned} */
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
      // docs/spec/runtime/port.yaml, Wiped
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

  /** {@link Wiped} */
  private wipe(sealed: readonly Extract<CoreInput, { kind: "slotted" }>[]): void {
    this.inputs.wipe();
    for (const input of sealed) input.secret?.fill(0);
  }

  /** {@link Turned} */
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
