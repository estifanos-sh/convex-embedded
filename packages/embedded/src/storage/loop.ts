import { EmbeddedClosedError } from "../lib/error";
import { Writer } from "../lib/writer";
import { getTimerTime, getWallTime } from "../lib/time";
import { writeInput, type CoreInput, type Transport } from "./call";
import type { Host } from "./host";
import { Performer } from "./performer";

/** A store artifact's core, reached synchronously on the one thread that opened it. */
export interface CoreAddon {
  call(monoMs: number, wallMs: number, request: Uint8Array, tail?: Uint8Array): Uint8Array;
  exchange(monoMs: number, wallMs: number, inputs: Uint8Array): Uint8Array;
  close(monoMs: number, wallMs: number): Promise<void> | void;
}

const MAX_WAKE_MS = 2_147_483_647;

type Phase = { kind: "idle" } | { kind: "queued" } | { kind: "closed" };

/** A queued turn continues only after an input, a store call, or a busy maintenance unit. */
export class Loop implements Transport {
  readonly client: Performer;
  private inputs = new Writer();
  private phase: Phase = { kind: "idle" };
  private readonly channel = new MessageChannel();
  private closing: Promise<void> | undefined;
  private wake: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;

  constructor(
    private readonly addon: CoreAddon,
    host: Host,
  ) {
    this.client = new Performer(this, host);
    // A started port is rooted by the runtime: a strong handler would pin the store past its
    // finalizer, which closes a store the application dropped.
    const weak = new WeakRef(this);
    this.channel.port1.onmessage = () => weak.deref()?.turn();
    const unref: unknown = Reflect.get(this.channel.port1, "unref");
    if (typeof unref === "function") Reflect.apply(unref, this.channel.port1, []);
  }

  get state() {
    return this.client.state;
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    return this.callSync(request, tail);
  }

  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array {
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

  private schedule(): void {
    if (this.phase.kind !== "idle" || this.client.state.kind === "closed") return;
    this.phase = { kind: "queued" };
    this.channel.port2.postMessage(null);
  }

  private turn(): void {
    if (this.phase.kind !== "queued") return;
    this.phase = { kind: "idle" };
    if (this.client.state.kind === "closed") return;
    const inputs = this.inputs.finish();
    this.inputs = new Writer();
    try {
      const step = this.client.receive(this.addon.exchange(getTimerTime(), getWallTime(), inputs));
      if (step.busy) this.schedule();
      else this.arm(step.schedule);
    } catch (error) {
      this.client.fail(error);
      this.release();
    }
  }

  /**
   * The wake at a scheduled job's own time, the host loop's clock (sans-IO §2.6): it posts the
   * turn that runs the jobs due by then, and each turn answers the next time to wake at.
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
      Math.min(Math.max(0, Math.ceil(at - getWallTime())), MAX_WAKE_MS),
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
    this.inputs = new Writer();
    await this.addon.close(getTimerTime(), getWallTime());
    if (failure !== undefined) throw failure;
  }
}
