import type { HeapCount } from "./probe";

/** The exports an addon built with `scripts/build.ts native --heap` adds. */
interface HeapExports {
  heapRead(): number[];
  heapPeakReset(): void;
}

/**
 * The counting allocator of an addon built with `scripts/build.ts native --heap`, read as the
 * browser probe reads the module's: a workload's allocations and blocks from zero, its peak from the bytes
 * live as it starts.
 */
export class HeapCounter {
  private baseline = { allocated: 0, blocks: 0 };

  private constructor(private readonly addon: HeapExports) {}

  /** The counter of the addon at `path`, the one the process loads its store through. */
  static open(path: string): HeapCounter {
    const require = process.getBuiltinModule("module").createRequire(import.meta.url);
    const loaded: unknown = require(path);
    const heapRead: unknown = Reflect.get(Object(loaded), "heapRead");
    const heapPeakReset: unknown = Reflect.get(Object(loaded), "heapPeakReset");
    if (typeof heapRead !== "function" || typeof heapPeakReset !== "function") {
      throw new Error(`${path} was not built with the heap feature`);
    }
    return new HeapCounter({
      heapRead: () => Reflect.apply(heapRead, loaded, []) as number[],
      heapPeakReset: () => Reflect.apply(heapPeakReset, loaded, []),
    });
  }

  /** Starts a workload: its peak from the bytes live now, its totals from zero. */
  start(): void {
    const [allocated = 0, blocks = 0] = this.addon.heapRead();
    this.baseline = { allocated, blocks };
    this.addon.heapPeakReset();
  }

  read(): HeapCount {
    const [allocated = 0, blocks = 0, live = 0, peak = 0] = this.addon.heapRead();
    return {
      allocated: allocated - this.baseline.allocated,
      blocks: blocks - this.baseline.blocks,
      live,
      peak,
    };
  }
}
