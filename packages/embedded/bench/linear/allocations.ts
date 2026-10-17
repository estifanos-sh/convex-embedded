import { GCProfiler, getHeapStatistics } from "node:v8";

/**
 * The bytes this thread's JavaScript heap has allocated since the counter started: the heap's
 * growth between collections, summed over every collection the GC profiler saw, plus its growth
 * since the last one. V8 and JavaScriptCore keep no allocation total of their own.
 */
export class Allocations {
  private profiler = new GCProfiler();
  private total = 0;
  /** The heap's used bytes after the last collection counted, or at the start. */
  private since = getHeapStatistics().used_heap_size;

  constructor() {
    this.profiler.start();
  }

  read(): number {
    const { statistics } = this.profiler.stop();
    for (const collection of statistics) {
      this.total += collection.beforeGC.heapStatistics.usedHeapSize - this.since;
      this.since = collection.afterGC.heapStatistics.usedHeapSize;
    }
    this.profiler = new GCProfiler();
    this.profiler.start();
    return this.total + getHeapStatistics().used_heap_size - this.since;
  }
}
