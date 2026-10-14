import type { Subject } from "./subject";
import type { Patch } from "./trace";

/** The C ABI `crates/race/src/wasm.rs` exports. */
interface Exports {
  memory: WebAssembly.Memory;
  race_alloc(length: number): number;
  race_free(pointer: number, length: number): void;
  race_result(): number;
  race_open(): void;
  race_close(): void;
  race_apply(index: number, remove: number, pointer: number, length: number): number;
  race_save(): number;
  race_load(pointer: number, length: number): number;
  race_text(): number;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/**
 * The sequenced protocol's merge in Rust (`crates/sequence`), built as the browser store's module
 * is (`release-wasm`): each patch an event standing on the one before, merged into the field's
 * branch by Eg-walker's partial replay as the deployment sequences a record (`crates/race`). Its
 * update is the feed entry a reader applies.
 */
export class OursSubject implements Subject {
  readonly name = "ours";
  readonly encodes = true;

  private constructor(private readonly exports: Exports) {
    exports.race_open();
  }

  static async open(): Promise<OursSubject> {
    let memory: WebAssembly.Memory | undefined;
    const { instance } = await WebAssembly.instantiateStreaming(
      fetch(new URL("../../dist/race/race.wasm", import.meta.url)),
      {
        env: {
          race_entropy(pointer: number, length: number): void {
            if (memory === undefined) throw new Error("ours asked for entropy before it opened");
            crypto.getRandomValues(new Uint8Array(memory.buffer, pointer, length));
          },
        },
      },
    );
    const exports = instance.exports as unknown as Exports;
    memory = exports.memory;
    return new OursSubject(exports);
  }

  reset(): void {
    this.exports.race_close();
    this.exports.race_open();
  }

  apply(patch: Patch): void {
    this.update(patch);
  }

  update([index, remove, insert]: Patch): number {
    const written = this.call(encoder.encode(insert), (pointer, length) =>
      this.exports.race_apply(index, remove, pointer, length),
    );
    if (written < 0) throw new Error(`ours refused the patch at ${index}`);
    return written;
  }

  save(): Uint8Array {
    return this.result(this.exports.race_save()).slice();
  }

  load(saved: Uint8Array): void {
    const loaded = this.call(saved, (pointer, length) => this.exports.race_load(pointer, length));
    if (loaded < 0) throw new Error("ours refused its save");
  }

  text(): string {
    return decoder.decode(this.result(this.exports.race_text()));
  }

  private call(bytes: Uint8Array, run: (pointer: number, length: number) => number): number {
    const pointer = this.exports.race_alloc(bytes.length);
    new Uint8Array(this.exports.memory.buffer, pointer, bytes.length).set(bytes);
    try {
      return run(pointer, bytes.length);
    } finally {
      this.exports.race_free(pointer, bytes.length);
    }
  }

  private result(length: number): Uint8Array {
    if (length < 0) throw new Error("ours holds no field");
    return new Uint8Array(this.exports.memory.buffer, this.exports.race_result(), length);
  }
}
