import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";

const METHODS = ["log", "info", "warn", "error", "debug"] as const;

/** What a replayed record's run writes to the console, tagged with its mutation ({@link Logs}). */
export class Tagged {
  static readonly PREFIX = "embedded-record:";

  static async run<T>(mutationId: string, work: () => Promise<T>): Promise<T> {
    const tag = `${Tagged.PREFIX}${mutationId}`;
    const plain = METHODS.map((method) => [method, console[method]] as const);
    for (const [method, write] of plain)
      console[method] = (...args: unknown[]) => write.call(console, tag, ...args);
    try {
      return await work();
    } finally {
      for (const [method, write] of plain) console[method] = write;
    }
  }
}
