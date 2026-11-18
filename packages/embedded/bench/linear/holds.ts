import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { threadId } from "node:worker_threads";

import type { WorkerRequest, WorkerResponse } from "../../src/worker/protocol";

/**
 * What a page's hold costs, as the store thread sees it (`EMBEDDED_HOLDS` names the directory):
 * each core turn's length, each page mutation's untaken window from its arrival to its `taken` or
 * result, and each `watches` post made while one is untaken, held until none is.
 */
export class Holds {
  private readonly turns: number[] = [];
  private readonly windows: number[] = [];
  private readonly holds: number[] = [];
  private readonly untaken = new Map<number, number>();
  private held: number[] = [];
  private posts = 0;
  private heldPosts = 0;
  private arrivedDuring = 0;
  private turning = false;

  constructor(private readonly dir: string) {}

  turn<T>(run: () => T): T {
    const started = performance.now();
    this.turning = true;
    try {
      return run();
    } finally {
      this.turning = false;
      this.turns.push(performance.now() - started);
    }
  }

  request(request: WorkerRequest): void {
    if (request.op !== "call" || request.path !== "mutation") return;
    if (this.turning) this.arrivedDuring += 1;
    this.untaken.set(request.id, performance.now());
  }

  response(response: WorkerResponse): void {
    const now = performance.now();
    if (response.op === "watches") {
      this.posts += 1;
      if (this.untaken.size > 0) {
        this.heldPosts += 1;
        this.held.push(now);
      }
      if (this.posts % 25 === 0) this.write();
      return;
    }
    if (response.op !== "taken" && response.op !== "result") return;
    const arrived = this.untaken.get(response.id);
    if (arrived === undefined) return;
    this.untaken.delete(response.id);
    this.windows.push(now - arrived);
    if (this.untaken.size > 0) return;
    for (const posted of this.held) this.holds.push(now - posted);
    this.held = [];
  }

  write(): void {
    const quantiles = (values: number[]) => {
      const sorted = [...values].sort((a, b) => a - b);
      const at = (q: number) =>
        Math.round((sorted[Math.floor(q * (sorted.length - 1))] ?? 0) * 10) / 10;
      const sum = sorted.reduce((a, b) => a + b, 0);
      return {
        count: sorted.length,
        p50: at(0.5),
        p90: at(0.9),
        p99: at(0.99),
        max: at(1),
        sum: Math.round(sum),
      };
    };
    writeFileSync(
      join(this.dir, `holds-${process.pid}-${threadId}.json`),
      JSON.stringify({
        posts: this.posts,
        heldPosts: this.heldPosts,
        arrivedDuringTurn: this.arrivedDuring,
        turns: quantiles(this.turns),
        untakenWindows: quantiles(this.windows),
        holds: quantiles(this.holds),
      }),
    );
  }
}
