import { ADOPT } from "./adopt";
import { Convert } from "./convert";
import { Descriptor } from "./descriptor";
import { Store } from "./store";

/** V8's limit on a 32-bit memory's pages (`kSpecMaxMemory32Pages`), 4 GiB. */
const MAX_PAGES = 65_536;

/**
 * `WebAssembly.Memory`: a linear memory, whose `buffer` is an `ArrayBuffer` over the engine's own
 * bytes, detached and replaced whenever the memory grows (`src/native/wasm/view.rs`).
 */
export class Memory {
  readonly #handle: number;

  constructor(descriptor: unknown, ...adopted: unknown[]) {
    const [handle] = adopted;
    const store = Store.current;
    if (descriptor === ADOPT && typeof handle === "number") {
      this.#handle = handle;
    } else {
      const api = "WebAssembly.Memory()";
      if (!Convert.object(descriptor)) {
        throw new TypeError(`${api}: Argument 0 must be a memory descriptor`);
      }
      const read = new Descriptor(descriptor, api);
      read.address();
      const initial = read.initial(MAX_PAGES);
      const maximum = read.maximum(initial, MAX_PAGES);
      if (Reflect.get(descriptor, "shared")) {
        throw new TypeError(`${api}: shared memory is not supported on a device`);
      }
      this.#handle = store.natives.memory(initial, maximum ?? -1);
    }
    store.memories.set(this.#handle, this);
  }

  /** The memory of a handle, the same object each time. */
  static of(handle: number): Memory {
    const known = Store.current.memories.get(handle);
    return known instanceof Memory ? known : new Memory(ADOPT, handle);
  }

  /** A memory's handle, or `undefined` for any other value. */
  static decode(value: unknown): number | undefined {
    return value instanceof Object && #handle in value ? value.#handle : undefined;
  }

  grow(delta: unknown): number {
    const handle = Memory.receiver(this, "WebAssembly.Memory.grow()");
    const pages = Descriptor.unsigned(delta, "WebAssembly.Memory.grow(): Argument 0");
    const old = Store.current.natives.grow(handle, pages);
    if (old === -2) throw new RangeError("WebAssembly.Memory.grow(): Maximum memory size exceeded");
    if (old < 0) throw new RangeError("WebAssembly.Memory.grow(): Unable to grow instance memory");
    return old;
  }

  get buffer(): ArrayBuffer {
    const handle = Memory.receiver(this, "WebAssembly.Memory.buffer");
    return Store.current.natives.buffer(handle);
  }

  toFixedLengthBuffer(): ArrayBuffer {
    const handle = Memory.receiver(this, "WebAssembly.Memory.toFixedLengthBuffer()");
    return Store.current.natives.buffer(handle);
  }

  toResizableBuffer(): ArrayBuffer {
    Memory.receiver(this, "WebAssembly.Memory.toResizableBuffer()");
    throw new TypeError(
      "WebAssembly.Memory.toResizableBuffer(): a resizable buffer over a memory is not supported on a device",
    );
  }

  static receiver(value: unknown, api: string): number {
    const handle = Memory.decode(value);
    if (handle === undefined) throw new TypeError(`${api}: Receiver is not a WebAssembly.Memory`);
    return handle;
  }
}
