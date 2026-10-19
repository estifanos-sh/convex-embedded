import { EmbeddedClosedError } from "../lib/error";
import { Writer } from "../lib/writer";
import {
  CallBinding,
  writeInput,
  type CoreInput,
  type NativeCore,
  type Transport,
} from "../storage/call";
import type { Host } from "../storage/host";
import { Performer } from "../storage/performer";
import type { NativeStoreObject } from "./runtime";

/** Replies retain the library's buffers until the JavaScript runtime collects them. */
export interface NativeCalls {
  call(handle: number, request: Uint8Array): Promise<ArrayBuffer>;
  callSync(handle: number, request: Uint8Array): ArrayBuffer;
}

type State =
  | { kind: "idle" }
  | { kind: "open"; read: Promise<void> }
  | { kind: "queued"; read: Promise<void> }
  | { kind: "closed"; done: Promise<void> };

/** The native owner runs maintenance; JavaScript posts only input-triggered batches. */
export class ExpoLoop implements Transport {
  readonly client: Performer;
  private readonly core: NativeCore;
  private readonly handle: number;
  private inputs = new Writer();
  private state: State = { kind: "idle" };

  constructor(
    private readonly native: NativeStoreObject,
    private readonly calls: NativeCalls,
    host: Host,
  ) {
    this.handle = native.handle();
    this.client = new Performer(this, host);
    this.core = new CallBinding(this).core();
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    this.ensure();
    return new Uint8Array(await this.calls.call(this.handle, Writer.join(request, tail)));
  }

  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array {
    this.ensure();
    return new Uint8Array(this.calls.callSync(this.handle, Writer.join(request, tail)));
  }

  async close(): Promise<void> {
    if (this.state.kind === "closed") return this.state.done;
    const reading = this.state.kind === "idle" ? undefined : this.state.read;
    this.client.close(new EmbeddedClosedError("the store was closed"));
    this.inputs = new Writer();
    const done = this.dispose(reading);
    this.state = { kind: "closed", done };
    await done;
  }

  ensure(): void {
    if (this.client.state.kind === "closed") throw this.client.state.error;
  }

  give(input: CoreInput): void {
    if (this.closed) return;
    writeInput(this.inputs, input);
    const state = this.state;
    if (state.kind === "queued" || state.kind === "closed") return;
    const read = state.kind === "idle" ? this.read() : state.read;
    this.state = { kind: "queued", read };
    queueMicrotask(() => this.flush());
  }

  private get closed(): boolean {
    return this.state.kind === "closed" || this.client.state.kind === "closed";
  }

  private flush(): void {
    if (this.state.kind !== "queued" || this.closed) return;
    this.state = { kind: "open", read: this.state.read };
    const inputs = this.inputs.finish();
    this.inputs = new Writer();
    void this.core.give(inputs).catch((error: unknown) => this.client.fail(error));
  }

  private async read(): Promise<void> {
    try {
      for (;;) {
        const reply = await this.core.next();
        if (this.closed) return;
        if (reply === null) {
          this.client.close(new EmbeddedClosedError("the mobile core closed"));
          return;
        }
        this.client.receive(reply);
        if (this.client.state.kind === "closed") return;
      }
    } catch (error) {
      if (!this.closed) this.client.fail(error);
    }
  }

  private async dispose(reading: Promise<void> | undefined): Promise<void> {
    try {
      await this.native.close();
    } finally {
      this.native.release();
    }
    await reading;
  }
}
