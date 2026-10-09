/**
 * Installed in the store's worker before the package's worker entry: counts every OPFS sync
 * access handle call with its bytes and the time spent inside it, and times WASM compilation and
 * instantiation, answering `{ op: "bench-probe" }` with the totals since the last read.
 */

export interface IoCount {
  reads: number;
  readBytes: number;
  readMs: number;
  writes: number;
  writeBytes: number;
  writeMs: number;
  flushes: number;
  flushMs: number;
  truncates: number;
  wasmMs: number;
}

declare const FileSystemSyncAccessHandle: {
  prototype: Record<"read" | "write" | "flush" | "truncate", (...args: unknown[]) => unknown>;
};

class Probe {
  private count: IoCount = Probe.zero();

  constructor() {
    const proto = FileSystemSyncAccessHandle.prototype;
    const count = () => this.count;
    const read = proto.read;
    const write = proto.write;
    const flush = proto.flush;
    const truncate = proto.truncate;
    proto.read = function (...args: unknown[]) {
      const started = performance.now();
      const result = read.apply(this, args) as number;
      const total = count();
      total.reads += 1;
      total.readBytes += result;
      total.readMs += performance.now() - started;
      return result;
    };
    proto.write = function (...args: unknown[]) {
      const started = performance.now();
      const result = write.apply(this, args) as number;
      const total = count();
      total.writes += 1;
      total.writeBytes += result;
      total.writeMs += performance.now() - started;
      return result;
    };
    proto.flush = function (...args: unknown[]) {
      const started = performance.now();
      const result = flush.apply(this, args);
      const total = count();
      total.flushes += 1;
      total.flushMs += performance.now() - started;
      return result;
    };
    proto.truncate = function (...args: unknown[]) {
      count().truncates += 1;
      return truncate.apply(this, args);
    };
    const instantiate = WebAssembly.instantiate.bind(WebAssembly);
    WebAssembly.instantiate = (async (...args: Parameters<typeof WebAssembly.instantiate>) => {
      const started = performance.now();
      try {
        return await instantiate(...args);
      } finally {
        this.count.wasmMs += performance.now() - started;
      }
    }) as typeof WebAssembly.instantiate;
    const compile = WebAssembly.compileStreaming?.bind(WebAssembly);
    if (compile !== undefined) {
      WebAssembly.compileStreaming = async (...args) => {
        const started = performance.now();
        try {
          return await compile(...args);
        } finally {
          this.count.wasmMs += performance.now() - started;
        }
      };
    }
    self.addEventListener("message", (event: MessageEvent) => {
      if (event.data?.op !== "bench-probe") return;
      event.stopImmediatePropagation();
      self.postMessage({ op: "bench-probe", count: this.count });
      this.count = Probe.zero();
    });
  }

  static zero(): IoCount {
    return {
      reads: 0,
      readBytes: 0,
      readMs: 0,
      writes: 0,
      writeBytes: 0,
      writeMs: 0,
      flushes: 0,
      flushMs: 0,
      truncates: 0,
      wasmMs: 0,
    };
  }
}

new Probe();
