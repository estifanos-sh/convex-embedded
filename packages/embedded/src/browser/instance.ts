import { EmbeddedError, EmbeddedInvariantError, StoreEndedError, errorMessage } from "../lib/error";
import { reply } from "../storage/call";
import { Writer } from "../lib/writer";
import type { Instantiated, Roomed } from "../../../../docs/spec/runtime/browser.yaml";
import type { Room } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Instantiated} */
type Export = (...args: number[]) => number;

interface Exports {
  binding_contract_id: Export;
  contract_id: Export;
  core_open: Export;
  core_call: Export;
  core_exchange: Export;
  core_close: Export;
  store_delete: Export;
  dial: Export;
  endpoint_open: Export;
  endpoint_exchange: Export;
  endpoint_counts: Export;
  endpoint_close: Export;
  pack_verifier_open: Export;
  pack_verifier_update: Export;
  pack_verifier_finish: Export;
  binding_alloc: Export;
  binding_free: Export;
  binding_realloc: Export;
  binding_release: Export;
}

/** {@link Instantiated} {@link Roomed} */
export class WasmInstance {
  readonly exports: Exports;
  /** {@link Instantiated} */
  private state: { kind: "live" } | { kind: "trapped"; fault: string } = { kind: "live" };
  /** {@link Instantiated} */
  private broken: ((error: Error) => void) | undefined;
  /** {@link Instantiated} */
  private heap: Uint8Array<ArrayBuffer> = new Uint8Array(0);

  private constructor(
    bind: (owner: WasmInstance) => Exports,
    readonly memory: WebAssembly.Memory,
    /** {@link Instantiated} */
    private readonly stderr: () => string,
  ) {
    this.exports = bind(this);
  }

  /** {@link Instantiated} */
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
        store_delete: bind("store_delete"),
        dial: bind("dial"),
        endpoint_open: bind("endpoint_open"),
        endpoint_exchange: bind("endpoint_exchange"),
        endpoint_counts: bind("endpoint_counts"),
        endpoint_close: bind("endpoint_close"),
        pack_verifier_open: bind("pack_verifier_open"),
        pack_verifier_update: bind("pack_verifier_update"),
        pack_verifier_finish: bind("pack_verifier_finish"),
        binding_alloc: bind("binding_alloc"),
        binding_free: bind("binding_free"),
        binding_realloc: bind("binding_realloc"),
        binding_release: bind("binding_release"),
      };
    };
    return new WasmInstance(exports, memory, stderr);
  }

  /** {@link Instantiated} */
  private invoke(found: Function, args: number[]): number {
    if (this.state.kind === "trapped") throw this.ended(this.state.fault);
    try {
      const result: unknown = Reflect.apply(found, undefined, args);
      return typeof result === "number" ? result : 0;
    } catch (error) {
      const fault = this.end(errorMessage(error));
      throw new EmbeddedInvariantError(`the browser store module trapped: ${fault}`, {
        cause: error,
      });
    }
  }

  /** {@link Instantiated} */
  private end(message: string): string {
    if (this.state.kind === "trapped") return this.state.fault;
    const stderr = this.stderr();
    const fault = stderr === "" ? message : `${message}\n${stderr}`;
    this.state = { kind: "trapped", fault };
    this.broken?.(new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${fault}`));
    return fault;
  }

  /** {@link Instantiated} */
  watch(broken: (error: Error) => void): void {
    this.broken = broken;
    if (this.state.kind === "trapped")
      broken(new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${this.state.fault}`));
  }

  private ended(fault: string): StoreEndedError {
    return new StoreEndedError(`the browser store module trapped: ${fault}`);
  }

  /** {@link Instantiated} */
  put(bytes: Uint8Array, tail?: Uint8Array): number {
    const length = bytes.length + (tail?.length ?? 0);
    const block = this.exports.binding_alloc(length);
    const heap = this.view(block + length);
    heap.set(bytes, block);
    if (tail !== undefined) heap.set(tail, block + bytes.length);
    return block;
  }

  /** {@link Instantiated} {@link Room} */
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

  private word(at: number): number {
    const heap = this.view(at + 4);
    return (heap[at] | (heap[at + 1] << 8) | (heap[at + 2] << 16) | (heap[at + 3] << 24)) >>> 0;
  }

  /** {@link Instantiated} */
  view(end: number): Uint8Array<ArrayBuffer> {
    if (end > this.heap.length) this.heap = new Uint8Array(this.memory.buffer);
    return this.heap;
  }

  /** {@link Instantiated} */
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
