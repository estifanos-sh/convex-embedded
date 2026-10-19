import { EmbeddedError, EmbeddedInvariantError, StoreEndedError, errorMessage } from "../lib/error";
import { reply } from "../storage/call";
import { Writer } from "../lib/writer";

/** A function the module exports: every argument and result is an `i32`. */
type Export = (...args: number[]) => number;

interface Exports {
  binding_contract_id: Export;
  contract_id: Export;
  core_open: Export;
  core_call: Export;
  core_exchange: Export;
  core_close: Export;
  pack_verify: Export;
  binding_alloc: Export;
  binding_release: Export;
}

/**
 * The browser module instantiated on this worker, reached through its own exports, every one
 * answered before it returns. A request is written into a block the module allocates and takes; a
 * reply is left in the buffers it was built in, copied out once and released.
 */
export class WasmInstance {
  readonly exports: Exports;
  /**
   * What broke the module, once a call into it threw: a Rust panic aborts there, as a trap, and
   * leaves its memory however the panic found it, so nothing enters the module again.
   */
  private fault: string | undefined;
  /** Who is told once the module breaks: the supervisor that abandons its store. */
  private broken: ((error: Error) => void) | undefined;
  /** A view of linear memory, replaced once the memory grows past it. */
  private heap = new Uint8Array(0);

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
        core_open: bind("core_open"),
        core_call: bind("core_call"),
        core_exchange: bind("core_exchange"),
        core_close: bind("core_close"),
        pack_verify: bind("pack_verify"),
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

  /** Breaks the module for good: one of its calls trapped. Its supervisor is told once. */
  private end(message: string): void {
    if (this.fault !== undefined) return;
    const stderr = this.stderr();
    this.fault = stderr === "" ? message : `${message}\n${stderr}`;
    this.broken?.(new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${this.fault}`));
  }

  /** Tells `broken` once the module breaks; a module already broken tells it at once. */
  watch(broken: (error: Error) => void): void {
    this.broken = broken;
    if (this.fault !== undefined)
      broken(new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${this.fault}`));
  }

  private ended(): StoreEndedError {
    return new StoreEndedError(`the browser store module trapped: ${this.fault}`);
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
   * so the view is kept until the memory grows past it, which detaches the old buffer to length 0.
   */
  private view(end: number): Uint8Array {
    if (end > this.heap.length) this.heap = new Uint8Array(this.memory.buffer);
    return this.heap;
  }

  /** Has the module hash the placed file `file` against the digest its name spells, once. */
  verify(file: string): void {
    const name = new TextEncoder().encode(file);
    reply(this.reply(this.exports.pack_verify(this.put(name), name.length)), () => undefined);
  }

  /** The reply a call left at `block`. */
  reply(block: number): Uint8Array {
    return (
      this.take(block) ??
      Writer.failure(new EmbeddedInvariantError("browser WASM call left no reply"))
    );
  }

  text(block: number): string {
    return reply(this.take(block) ?? new Uint8Array(), (input) => input.str());
  }
}
