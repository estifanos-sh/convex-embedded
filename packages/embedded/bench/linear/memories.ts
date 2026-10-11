/**
 * The WebAssembly memories created on the page, kept from before any subject's module loads: a
 * subject whose engine runs on the main thread (Turso's) holds its linear memory here, where no
 * worker probe sees it. A memory is created by the constructor, or by a module that defines its
 * own, which instantiation hands back as an export.
 */
export class PageMemories {
  private readonly memories = new Set<WebAssembly.Memory>();

  constructor() {
    const memories = this.memories;
    const NativeMemory = WebAssembly.Memory;
    WebAssembly.Memory = class extends NativeMemory {
      constructor(descriptor: WebAssembly.MemoryDescriptor) {
        super(descriptor);
        memories.add(this);
      }
    };
    const kept = (result: unknown): void => {
      const instance =
        result instanceof WebAssembly.Instance ? result : Reflect.get(Object(result), "instance");
      if (!(instance instanceof WebAssembly.Instance)) return;
      for (const exported of Object.values(instance.exports)) {
        if (exported instanceof NativeMemory) memories.add(exported);
      }
    };
    const instantiate = WebAssembly.instantiate.bind(WebAssembly);
    WebAssembly.instantiate = (async (...args: Parameters<typeof WebAssembly.instantiate>) => {
      const result = await instantiate(...args);
      kept(result);
      return result;
    }) as typeof WebAssembly.instantiate;
    const streaming = WebAssembly.instantiateStreaming.bind(WebAssembly);
    WebAssembly.instantiateStreaming = async (...args) => {
      const result = await streaming(...args);
      kept(result);
      return result;
    };
  }

  /** The bytes every page memory holds: each one's high-water, since WASM memory never shrinks. */
  bytes(): number | undefined {
    if (this.memories.size === 0) return undefined;
    let total = 0;
    for (const memory of this.memories) total += memory.buffer.byteLength;
    return total;
  }
}
