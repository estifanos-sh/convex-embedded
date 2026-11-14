import { Scan } from "../../src/server/scan";

export class Scans {
  static async visited(n: number): Promise<number> {
    const scan = new Scan();
    const written = new Set<string>();
    const prepared = new Set<number>();
    for (let at = 0; at < n; at += 1) {
      if (!prepared.has(at)) {
        const { run } = await scan.take<number>(at, n, async (next) =>
          written.has("note") ? { stop: "written" } : { entry: next },
        );
        if (run.length < 2) scan.barren(at + run.length);
        else for (const held of run) prepared.add(held);
      }
      written.add("note");
      if (prepared.has(at) && prepared.has(at + 1)) {
        prepared.clear();
        continue;
      }
      prepared.delete(at);
    }
    return scan.visited / n;
  }
}
