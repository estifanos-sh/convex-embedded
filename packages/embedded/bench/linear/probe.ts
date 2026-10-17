/**
 * Installed in the store's worker before the package's worker entry: counts every OPFS sync
 * access handle call with its bytes and the time spent inside it, and times WASM compilation and
 * instantiation, answering `{ op: "bench-probe" }` with the totals since the last read. It keeps
 * the module's memory and, in a module built with `scripts/build.ts wasm --heap`, its heap
 * counters, answering `{ op: "bench-memory" }` with what the workload since the last `bench-probe` held.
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

/** What a module built with the counting allocator did over one workload. */
export interface HeapCount {
  /** Bytes allocated (each reallocation its new size) during the workload. */
  allocated: number;
  /** Allocations and reallocations during the workload. */
  blocks: number;
  /** Bytes live at its end. */
  live: number;
  /** The most bytes live at once during it. */
  peak: number;
}

/** A store worker's memory at the end of a workload; reported, never gated. */
export interface Memory {
  /**
   * The module's linear memory: the high-water of everything it ever held, since WASM memory
   * never shrinks.
   */
  wasmBytes?: number;
  /** The page's agent cluster as `performance.measureUserAgentSpecificMemory` measures it. */
  jsBytes?: number;
  /** The same, measured before the subject's module loaded: the harness's own share. */
  jsBaseline?: number;
  /** WASM memories on the page's main thread (a subject whose engine runs there). */
  pageWasmBytes?: number;
  heap?: HeapCount;
  /** The Node process running the addon, as `process.memoryUsage` and `resourceUsage` read it. */
  process?: ProcessMemory;
  /** The app's process on iOS or Android, as the Expo module's diagnostics read it. */
  device?: DeviceMemory;
}

/**
 * A mobile app's memory after a workload, in bytes: on iOS `phys_footprint` (what the system's
 * memory limit acts on) and its peak, on Android `VmRSS` and its peak `VmHWM`.
 */
export interface DeviceMemory {
  measure: string;
  current: number;
  peak: number;
}

/** A Node process's memory after a workload, in bytes. */
export interface ProcessMemory {
  /** macOS: the kernel's `phys_footprint`, what the process itself holds. */
  footprint?: number;
  /** macOS: the most `phys_footprint` the process has held since it started. */
  footprintPeak?: number;
  /** Linux: the proportional set size, each shared page split among its sharers. */
  pss?: number;
  /** Linux: the unique set size, the pages no other process maps. */
  uss?: number;
  heapTotal: number;
  heapUsed: number;
  /** Counts every mapped shared library page, so it overstates what the process holds. */
  rss: number;
  /** Memory outside V8's heap that its objects hold: the addon's replies among it. */
  external: number;
  arrayBuffers: number;
  /** The most resident memory the process has held since it started. */
  maxRss: number;
}

interface HeapExports {
  heap_read(): number;
  heap_peak_reset(): void;
  binding_release(reply: number): void;
}

declare const FileSystemSyncAccessHandle: {
  prototype: Record<"read" | "write" | "flush" | "truncate", (...args: unknown[]) => unknown>;
};

class Probe {
  private count: IoCount = Probe.zero();
  private memory: WebAssembly.Memory | undefined;
  private heap: HeapExports | undefined;
  private baseline = { allocated: 0, blocks: 0 };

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
    const NativeMemory = WebAssembly.Memory;
    const kept = (memory: WebAssembly.Memory): void => {
      this.memory = memory;
    };
    WebAssembly.Memory = class extends NativeMemory {
      constructor(descriptor: WebAssembly.MemoryDescriptor) {
        super(descriptor);
        kept(this);
      }
    };
    const instantiate = WebAssembly.instantiate.bind(WebAssembly);
    WebAssembly.instantiate = (async (...args: Parameters<typeof WebAssembly.instantiate>) => {
      const started = performance.now();
      try {
        const result = await instantiate(...args);
        this.counted(result);
        return result;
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
      const op: unknown = event.data?.op;
      if (op === "bench-probe") {
        event.stopImmediatePropagation();
        self.postMessage({ op, count: this.count });
        this.count = Probe.zero();
        this.restart();
      } else if (op === "bench-memory") {
        event.stopImmediatePropagation();
        self.postMessage({ op, memory: this.read() });
      }
    });
  }

  /** Keeps the counting allocator's exports, when the module was built with them. */
  private counted(result: unknown): void {
    const instance =
      result instanceof WebAssembly.Instance ? result : Reflect.get(Object(result), "instance");
    if (!(instance instanceof WebAssembly.Instance)) return;
    const { heap_read, heap_peak_reset, binding_release } = instance.exports;
    if (
      typeof heap_read === "function" &&
      typeof heap_peak_reset === "function" &&
      typeof binding_release === "function"
    ) {
      this.heap = instance.exports as unknown as HeapExports;
    }
  }

  /** Starts a workload: its peak from the bytes live now, its totals from zero. */
  private restart(): void {
    const totals = this.totals();
    if (totals === undefined) return;
    this.baseline = { allocated: totals.allocated, blocks: totals.blocks };
    this.heap?.heap_peak_reset();
  }

  private read(): Memory {
    const totals = this.totals();
    return {
      wasmBytes: this.memory?.buffer.byteLength,
      heap:
        totals === undefined
          ? undefined
          : {
              allocated: totals.allocated - this.baseline.allocated,
              blocks: totals.blocks - this.baseline.blocks,
              live: totals.live,
              peak: totals.peak,
            },
    };
  }

  /** The counting allocator's totals since the module started, read from its reply. */
  private totals(): HeapCount | undefined {
    const heap = this.heap;
    const memory = this.memory;
    if (heap === undefined || memory === undefined) return undefined;
    const reply = heap.heap_read() >>> 0;
    // The reply's table names its one run, at its third four-byte number: four eight-byte
    // counters. A grown shared memory's older buffer keeps its old length, so the view is taken
    // afresh.
    const view = new DataView(memory.buffer);
    const at = view.getUint32(reply + 8, true);
    const totals = {
      allocated: Number(view.getBigUint64(at, true)),
      blocks: Number(view.getBigUint64(at + 8, true)),
      live: Number(view.getBigInt64(at + 16, true)),
      peak: Number(view.getBigUint64(at + 24, true)),
    };
    heap.binding_release(reply);
    return totals;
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
