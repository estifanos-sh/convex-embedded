import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

import type { ProcessMemory } from "./probe";

/**
 * A Node process's memory after a workload. RSS counts every shared library page the process maps
 * (about 195 MiB of clean pages on macOS), so what the process itself holds is its physical
 * footprint: on macOS the kernel's `phys_footprint` and its peak, as `footprint` reads them through
 * `proc_pid_rusage`; on Linux the proportional and unique set sizes of `/proc/self/smaps_rollup`.
 */
export class Footprint {
  static read(): ProcessMemory {
    const { rss, heapTotal, heapUsed, external, arrayBuffers } = process.memoryUsage();
    return {
      ...Footprint.physical(),
      heapTotal,
      heapUsed,
      rss,
      external,
      arrayBuffers,
      maxRss: process.resourceUsage().maxRSS * 1024,
    };
  }

  private static physical(): Partial<ProcessMemory> {
    if (process.platform === "darwin") {
      const text = execFileSync(
        "/usr/bin/footprint",
        ["--noCategories", "-f", "bytes", String(process.pid)],
        { encoding: "utf8" },
      );
      return {
        footprint: Footprint.field(text, /phys_footprint: (\d+) B/),
        footprintPeak: Footprint.field(text, /phys_footprint_peak: (\d+) B/),
      };
    }
    if (process.platform === "linux") {
      const text = readFileSync("/proc/self/smaps_rollup", "utf8");
      const kib = (name: string) =>
        (Footprint.field(text, new RegExp(`^${name}:\\s+(\\d+) kB`, "m")) ?? 0) * 1024;
      return { pss: kib("Pss"), uss: kib("Private_Clean") + kib("Private_Dirty") };
    }
    return {};
  }

  private static field(text: string, pattern: RegExp): number | undefined {
    const found = pattern.exec(text)?.[1];
    return found === undefined ? undefined : Number(found);
  }
}
