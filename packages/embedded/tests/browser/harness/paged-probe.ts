class PagedProbe {
  private readonly NativeMemory = WebAssembly.Memory;
  private readonly stringify = JSON.stringify;
  private memory: WebAssembly.Memory | undefined;
  private initialKiB = 0;
  private maximumKiB = 0;
  private largestString = 0;

  constructor() {
    WebAssembly.Memory = new Proxy(this.NativeMemory, {
      construct: (target, args) => {
        const descriptor = args[0] as WebAssembly.MemoryDescriptor;
        this.memory = Reflect.construct(target, args, target) as WebAssembly.Memory;
        this.initialKiB = descriptor.initial * 64;
        this.maximumKiB = (descriptor.maximum ?? descriptor.initial) * 64;
        return this.memory;
      },
    });
    JSON.stringify = ((value: unknown, replacer?: unknown, space?: string | number) => {
      this.inspect(value);
      return Reflect.apply(this.stringify, JSON, [value, replacer, space]);
    }) as typeof JSON.stringify;
    self.addEventListener("message", (event: MessageEvent) => {
      if (event.data?.op !== "paged-memory") return;
      event.stopImmediatePropagation();
      self.postMessage({
        op: "paged-memory",
        initialKiB: this.initialKiB,
        maximumKiB: this.maximumKiB,
        committedKiB: (this.memory?.buffer.byteLength ?? 0) / 1024,
        largestString: this.largestString,
      });
    });
  }

  private inspect(item: unknown): void {
    if (typeof item === "string") {
      this.largestString = Math.max(this.largestString, item.length);
      if (item.length > 256 * 1024) throw new Error("paged path serialized a whole value");
    } else if (Array.isArray(item)) {
      for (const entry of item) this.inspect(entry);
    } else if (
      item !== null &&
      typeof item === "object" &&
      !(item instanceof ArrayBuffer) &&
      !ArrayBuffer.isView(item)
    ) {
      for (const entry of Object.values(item)) this.inspect(entry);
    }
  }
}

new PagedProbe();
