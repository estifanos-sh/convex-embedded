import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import { Reader } from "../storage/reader";
import { Writer } from "../storage/writer";

/** A function the module exports: every argument and result is an `i32`. */
type Export = (...args: number[]) => number;

interface Exports {
  binding_contract_id: Export;
  contract_id: Export;
  store_open: Export;
  store_call: Export;
  store_close: Export;
  remote_run: Export;
  transport_frame: Export;
  transport_closed: Export;
  transport_wake: Export;
  host_next: Export;
  host_reply: Export;
  job_run: Export;
  binding_alloc: Export;
  binding_release: Export;
}

const PENDING = 2;
const CALL = 0;
const POST = 1;
const JOB = 2;
const SETTLED = 3;

/**
 * The browser module instantiated on this worker, reached through its own exports. A request is
 * written into a block the module allocates and takes; a reply is a block it leaves, copied out
 * once and released. A reply the module answers off this worker is pending under a token, settled
 * through the host queue, which this worker drains when a thread rings it: host calls go to the
 * host, store jobs run here, since only this worker reaches the store's files.
 */
export class WasmInstance {
  private handler: ((request: Uint8Array) => Promise<Uint8Array>) | undefined;
  private readonly waiting = new Map<number, (reply: Uint8Array) => void>();
  private scheduled = false;
  /** A view of linear memory, replaced once the memory grows past it. */
  private heap = new Uint8Array(0);
  /** Bytes copied across the boundary, both ways: the work counter its cost gate reads. */
  copied = 0;

  private constructor(
    readonly exports: Exports,
    readonly memory: WebAssembly.Memory,
    /** Every export, the testkit's hooks among them. */
    readonly raw: WebAssembly.Instance,
  ) {}

  /** The instance's exports, or the first one the artifact lacks. */
  static decode(instance: WebAssembly.Instance, memory: WebAssembly.Memory): WasmInstance {
    const bind = (name: keyof Exports): Export => {
      const found = instance.exports[name];
      if (typeof found !== "function") {
        throw new EmbeddedError("EMBEDDED_RUNTIME", `browser WASM artifact did not export ${name}`);
      }
      return (...args) => {
        const result: unknown = Reflect.apply(found, undefined, args);
        return typeof result === "number" ? result : 0;
      };
    };
    return new WasmInstance(
      {
        binding_contract_id: bind("binding_contract_id"),
        contract_id: bind("contract_id"),
        store_open: bind("store_open"),
        store_call: bind("store_call"),
        store_close: bind("store_close"),
        remote_run: bind("remote_run"),
        transport_frame: bind("transport_frame"),
        transport_closed: bind("transport_closed"),
        transport_wake: bind("transport_wake"),
        host_next: bind("host_next"),
        host_reply: bind("host_reply"),
        job_run: bind("job_run"),
        binding_alloc: bind("binding_alloc"),
        binding_release: bind("binding_release"),
      },
      memory,
      instance,
    );
  }

  /** A block in linear memory holding `bytes`, handed to the call that takes it. */
  put(bytes: Uint8Array): number {
    const block = this.exports.binding_alloc(bytes.length);
    this.view(block + bytes.length).set(bytes, block);
    this.copied += bytes.length;
    return block;
  }

  /** The reply block at `block`, copied out and released; `undefined` for none. */
  take(block: number): Uint8Array | undefined {
    if (block === 0) return undefined;
    let heap = this.view(block + 4);
    const length =
      (heap[block] | (heap[block + 1] << 8) | (heap[block + 2] << 16) | (heap[block + 3] << 24)) >>>
      0;
    heap = this.view(block + 4 + length);
    const reply = heap.slice(block + 4, block + 4 + length);
    this.copied += length;
    this.exports.binding_release(block);
    return reply;
  }

  /**
   * Linear memory through `end`. Reading `memory.buffer` costs a call into the engine each time,
   * so the view is kept until the memory grows past it: a shared memory's old buffer stays valid
   * at its old length, and an unshared one's detaches to length 0.
   */
  private view(end: number): Uint8Array {
    if (end > this.heap.length) this.heap = new Uint8Array(this.memory.buffer);
    return this.heap;
  }

  /** The reply a call left at `block`, awaited through the host queue when it is pending. */
  reply(block: number): Uint8Array | Promise<Uint8Array> {
    const reply =
      this.take(block) ??
      Writer.failure(new EmbeddedInvariantError("browser WASM call left no reply"));
    if (reply[0] !== PENDING) return reply;
    const input = new Reader(reply);
    input.byte();
    const token = input.u32();
    input.finish();
    return new Promise((resolve) => this.waiting.set(token, resolve));
  }

  text(block: number): string {
    return Reader.reply(this.take(block) ?? new Uint8Array(), (input) => input.str());
  }

  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void {
    this.handler = handler;
  }

  /** The host queue has a message: drained once this turn's calls return. */
  notify(): void {
    if (this.scheduled) return;
    this.scheduled = true;
    queueMicrotask(() => {
      this.scheduled = false;
      this.drain();
    });
  }

  private drain(): void {
    for (;;) {
      const message = this.take(this.exports.host_next());
      if (message === undefined) return;
      const input = new Reader(message);
      const kind = input.byte();
      const token = input.u32();
      const bytes = input.bytes();
      input.finish();
      switch (kind) {
        case CALL:
          void this.answer(bytes).then((reply) => {
            this.exports.host_reply(token, this.put(reply), reply.length);
          });
          break;
        case POST:
          void this.answer(bytes);
          break;
        case JOB:
          this.exports.job_run(token);
          break;
        case SETTLED:
          this.waiting.get(token)?.(bytes);
          this.waiting.delete(token);
          break;
      }
    }
  }

  private async answer(request: Uint8Array): Promise<Uint8Array> {
    const handler = this.handler;
    if (handler === undefined)
      return Writer.failure(new EmbeddedInvariantError("no host is serving this store"));
    return handler(request);
  }
}
