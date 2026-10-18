import { EmbeddedError, EmbeddedInvariantError, StoreEndedError, errorMessage } from "../lib/error";
import { Reader } from "../lib/reader";
import { Writer } from "../lib/writer";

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
  transport_retry: Export;
  host_next: Export;
  host_reply: Export;
  job_run: Export;
  binding_alloc: Export;
  binding_release: Export;
}

const PENDING = 2;
const CALL = 0;
const JOB = 2;
const SETTLED = 3;
const DUE = 4;

/**
 * The browser module instantiated on this worker, reached through its own exports. A request is
 * written into a block the module allocates and takes; a reply is left in the buffers it was built
 * in, copied out once and released. A reply the module answers off this worker is pending under a token, settled
 * through the host queue, which this worker drains when a thread rings it: host calls go to the
 * host, store jobs run here, since only this worker reaches the store's files.
 */
export class WasmInstance {
  readonly exports: Exports;
  private handler: ((request: Uint8Array) => Promise<Uint8Array>) | undefined;
  /** Who queues the maintenance step a commit's wake handed out, and a step owed before one. */
  private owing: ((frames: number) => void) | undefined;
  private owed = 0;
  /**
   * What broke the module, once a call into it threw: a Rust panic aborts there, as a trap, and
   * leaves its memory however the panic found it, so nothing enters the module again.
   */
  private fault: string | undefined;
  private readonly waiting = new Map<number, (reply: Uint8Array) => void>();
  private scheduled = false;
  /** A view of linear memory, replaced once the memory grows past it. */
  private heap = new Uint8Array(0);
  private readonly encoder = new TextEncoder();

  private constructor(
    bind: (owner: WasmInstance) => Exports,
    readonly memory: WebAssembly.Memory,
    /** What the module last wrote to stderr: a panic's message, when one aborted it. */
    private readonly stderr: () => string,
  ) {
    this.exports = bind(this);
  }

  /** The instance's exports, or the first one the artifact lacks. */
  static decode(
    instance: WebAssembly.Instance,
    memory: WebAssembly.Memory,
    stderr: () => string = () => "",
  ): WasmInstance {
    const exports = (owner: WasmInstance): Exports => {
      const bind = (name: keyof Exports): Export => {
        const found = instance.exports[name];
        if (typeof found !== "function") {
          throw new EmbeddedError(
            "EMBEDDED_RUNTIME",
            `browser WASM artifact did not export ${name}`,
          );
        }
        return (...args) => owner.invoke(found, args);
      };
      return {
        binding_contract_id: bind("binding_contract_id"),
        contract_id: bind("contract_id"),
        store_open: bind("store_open"),
        store_call: bind("store_call"),
        store_close: bind("store_close"),
        remote_run: bind("remote_run"),
        transport_frame: bind("transport_frame"),
        transport_closed: bind("transport_closed"),
        transport_retry: bind("transport_retry"),
        host_next: bind("host_next"),
        host_reply: bind("host_reply"),
        job_run: bind("job_run"),
        binding_alloc: bind("binding_alloc"),
        binding_release: bind("binding_release"),
      };
    };
    return new WasmInstance(exports, memory, stderr);
  }

  /**
   * One call into the module. The call that finds it broken is the module's invariant failing;
   * every later one is answered here as ended, never entering it, until its owner reopens.
   */
  private invoke(found: Function, args: number[]): number {
    if (this.fault !== undefined) throw this.ended();
    try {
      const result: unknown = Reflect.apply(found, undefined, args);
      return typeof result === "number" ? result : 0;
    } catch (error) {
      this.end(errorMessage(error));
      throw new EmbeddedInvariantError(`the browser store module trapped: ${this.fault}`, {
        cause: error,
      });
    }
  }

  /**
   * Breaks the module for good: its thread or one of its calls trapped. Every call still waiting
   * on it settles as ended, since the module that would settle it is gone.
   */
  end(message: string): void {
    if (this.fault !== undefined) return;
    const stderr = this.stderr();
    this.fault = stderr === "" ? message : `${message}\n${stderr}`;
    const ended = Writer.failure(this.ended());
    for (const settle of this.waiting.values()) settle(ended);
    this.waiting.clear();
  }

  private ended(): StoreEndedError {
    return new StoreEndedError(
      `[convex-embedded:EMBEDDED_STORE_ENDED] the browser store module trapped: ${this.fault}`,
    );
  }

  /**
   * A block in linear memory holding `bytes` and then `tail`, handed to the call that takes it.
   * Every byte of the block is written here: the module hands it out uninitialized.
   */
  put(bytes: Uint8Array, tail?: Uint8Array): number {
    const length = bytes.length + (tail?.length ?? 0);
    const block = this.exports.binding_alloc(length);
    const heap = this.view(block + length);
    heap.set(bytes, block);
    if (tail !== undefined) heap.set(tail, block + bytes.length);
    return block;
  }

  /**
   * A block in linear memory holding `text` as UTF-8, and its length. Encoded apart and copied in:
   * Chromium refuses `TextEncoder.encodeInto` on a view of shared memory.
   */
  putText(text: string): { block: number; length: number } {
    const bytes = this.encoder.encode(text);
    return { block: this.put(bytes), length: bytes.length };
  }

  /**
   * The reply whose table is at `block`, its runs copied out into one buffer, once, and released;
   * `undefined` for none (`crates/node/src/web/memory.rs`).
   */
  take(block: number): Uint8Array | undefined {
    if (block === 0) return undefined;
    const runs = this.word(block + 4);
    const reply = new Uint8Array(this.word(block));
    let at = 0;
    for (let run = block + 8; run < block + 8 + 8 * runs; run += 8) {
      const start = this.word(run);
      const end = start + this.word(run + 4);
      reply.set(this.view(end).subarray(start, end), at);
      at += end - start;
    }
    this.exports.binding_release(block);
    return reply;
  }

  /** The four-byte little-endian number at `at`. */
  private word(at: number): number {
    const heap = this.view(at + 4);
    return (heap[at] | (heap[at + 1] << 8) | (heap[at + 2] << 16) | (heap[at + 3] << 24)) >>> 0;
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

  /**
   * Hands `owing` the budget in frames of each maintenance step a commit's wake hands out, from
   * whatever committed, and at once the one owed before it was given.
   */
  due(owing: (frames: number) => void): void {
    this.owing = owing;
    const owed = this.owed;
    this.owed = 0;
    if (owed > 0) owing(owed);
  }

  /** The host queue has a message: drained once this turn's calls return. */
  notify(): void {
    if (this.scheduled || this.fault !== undefined) return;
    this.scheduled = true;
    queueMicrotask(() => {
      this.scheduled = false;
      this.drain();
    });
  }

  private drain(): void {
    while (this.fault === undefined) {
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
            if (this.fault === undefined)
              this.exports.host_reply(token, this.put(reply), reply.length);
          });
          break;
        case JOB:
          try {
            this.exports.job_run(token);
          } catch {
            // The job's trap ended the module; what waited on it was settled as ended.
            return;
          }
          break;
        case SETTLED:
          this.waiting.get(token)?.(bytes);
          this.waiting.delete(token);
          break;
        case DUE:
          if (this.owing === undefined) this.owed = Math.max(this.owed, token);
          else this.owing(token);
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
