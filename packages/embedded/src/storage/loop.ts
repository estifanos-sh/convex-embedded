import { EmbeddedClosedError } from "../lib/error";
import { Writer, type Room } from "../lib/writer";
import { getTimerTime, getWallTime } from "../lib/time";
import { writeInput, type CoreInput, type Transport } from "./call";
import type { Host } from "./host";
import { Performer } from "./performer";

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

type Phase = { kind: "idle" } | { kind: "queued" } | { kind: "closed" };

/** A queued turn continues only after an input, a store call, or a busy maintenance unit. */
export class Loop implements Transport {
  readonly client: Performer;
  /** The turn's inputs, one writer and its buffer kept across turns. */
  private readonly inputs: Writer;
  private phase: Phase = { kind: "idle" };
  private readonly channel = new MessageChannel();
  private closing: Promise<void> | undefined;
  private wake: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;
  private readonly idle: () => void;

  constructor(
    private readonly addon: CoreAddon,
    host: Host,
  ) {
    this.client = new Performer(this, host);
    this.inputs = new Writer(64, addon.room);
    // A started port is rooted by the runtime: a strong handler would pin the store past its
    // finalizer, which closes a store the application dropped.
    const weak = new WeakRef(this);
    this.idle = () => weak.deref()?.turn();
    this.channel.port1.onmessage = this.idle;
    host.ended(() => weak.deref()?.release());
    const unref: unknown = Reflect.get(this.channel.port1, "unref");
    if (typeof unref === "function") Reflect.apply(unref, this.channel.port1, []);
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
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
    this.closing ??= this.shutdown();
    return this.closing;
  }

  give(input: CoreInput): void {
    if (this.phase.kind === "closed" || this.client.state.kind === "closed") return;
    writeInput(this.inputs, input);
    this.schedule();
  }

  /** Runs the turn an input queued now, in the caller's task, ahead of every task queued before. */
  step(): void {
    this.turn();
  }

  private schedule(): void {
    if (this.phase.kind !== "idle" || this.client.state.kind === "closed") return;
    this.phase = { kind: "queued" };
    // The queued message holds nothing, so a store whose open only awaits this turn would be
    // collected with it: the handler holds the loop until the turn runs.
    this.channel.port1.onmessage = () => this.turn();
    this.channel.port2.postMessage(null);
  }

  private turn(): void {
    this.channel.port1.onmessage = this.idle;
    if (this.phase.kind !== "queued") return;
    this.phase = { kind: "idle" };
    if (this.client.state.kind === "closed") return;
    try {
      const reply = this.addon.exchange(getTimerTime(), getWallTime(), this.inputs.finish());
      this.inputs.clear();
      const step = this.client.receive(reply);
      if (step.busy) this.schedule();
      else this.arm(step.wake);
    } catch (error) {
      this.client.fail(error);
    }
  }

  /**
   * The host's one timer, at the monotonic instant the core named, the earliest of
   * its clocks: it posts the turn that fires what came due, and each idle turn names the next.
   */
  private arm(at: number | undefined): void {
    if (this.wake !== undefined) clearTimeout(this.wake);
    this.wake = undefined;
    if (at === undefined) return;
    const weak = new WeakRef(this);
    this.wake = setTimeout(
      () => {
        const loop = weak.deref();
        if (loop === undefined) return;
        loop.wake = undefined;
        loop.schedule();
      },
      Math.min(Math.max(0, Math.ceil(at - getTimerTime())), MAX_WAKE_MS),
    );
    this.wake.unref?.();
  }

  private release(): void {
    if (this.wake !== undefined) clearTimeout(this.wake);
    this.wake = undefined;
    this.channel.port1.close();
    this.channel.port2.close();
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
    this.phase = { kind: "closed" };
    this.release();
    this.inputs.clear();
    await this.addon.close(getTimerTime(), getWallTime());
    if (failure !== undefined) throw failure;
  }
}
