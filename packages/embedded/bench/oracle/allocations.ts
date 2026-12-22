/**
 * docs/spec/principles.yaml, Cost: the bytes a run allocates, garbage included, counted by V8's
 * heap sampler at a fixed step, so one input counts alike on every run.
 */
import { Session } from "node:inspector/promises";
import { setFlagsFromString } from "node:v8";

/** The step, in bytes, between two counted allocations. */
const STEP = 256;

export class Allocations {
  private constructor(readonly session: Session) {}

  static async open(this: void): Promise<Allocations> {
    setFlagsFromString("--sampling-heap-profiler-suppress-randomness");
    const session = new Session();
    session.connect();
    await session.post("HeapProfiler.enable");
    return new Allocations(session);
  }

  /** The bytes `run` allocates. */
  async counted(run: () => Promise<unknown>): Promise<number> {
    await this.session.post("HeapProfiler.startSampling", {
      samplingInterval: STEP,
      includeObjectsCollectedByMajorGC: true,
      includeObjectsCollectedByMinorGC: true,
    });
    try {
      await run();
    } catch (error) {
      await this.session.post("HeapProfiler.stopSampling");
      throw error;
    }
    const { profile } = await this.session.post("HeapProfiler.stopSampling");
    let bytes = 0;
    const nodes = [profile.head];
    for (let node = nodes.pop(); node !== undefined; node = nodes.pop()) {
      bytes += node.selfSize;
      nodes.push(...node.children);
    }
    return bytes;
  }

  close(): void {
    this.session.disconnect();
  }
}
