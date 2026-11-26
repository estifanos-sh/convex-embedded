import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

/** What a product check's report names its run by. */
export interface Row {
  /** Where the check ran: a browser, or `node` for the Node addon. */
  browser: string;
  scale: number;
  workload: string;
  ops: number;
}

/**
 * A product check's red when it cannot finish: the report it owes, written in place of the one its
 * run never reached, so a check that stalled, threw, or lost a device reads red with the reason
 * and never as an earlier run's verdict. Writing is synchronous, since its callers are on their
 * way out of the process.
 */
export class Verdict {
  constructor(
    private readonly out: string | undefined,
    private readonly scale: number,
    private readonly workload: string,
    /** The host its devices ran on: `node`, or the browser. */
    private readonly host = "node",
  ) {}

  /** Ends the check red on any throw the run did not catch. */
  watch(): void {
    process.on("uncaughtException", (error) => this.fail(Verdict.message(error)));
    process.on("unhandledRejection", (error) => this.fail(Verdict.message(error)));
  }

  /** Writes the check's red report naming `failure` and exits 1. */
  fail(failure: string): never {
    console.error(`check ${this.workload}: ${failure}`);
    if (this.out !== undefined) {
      const row: Row = {
        browser: this.host,
        scale: this.scale,
        workload: this.workload,
        ops: 0,
      };
      const path = `${this.out}.backend.${this.scale}.${this.workload}.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(
        path,
        JSON.stringify(
          {
            browser: this.host,
            rows: [row],
            check: {
              pass: false,
              failures: [failure],
              lost: 0,
              intended: { heads: 0, rejected: 0 },
              happened: { heads: 0, rejected: 0 },
              cascade: { count: 0, records: 0, fraction: 0 },
              devices: [],
            },
          },
          null,
          2,
        ),
      );
    }
    process.exit(1);
  }

  static message(error: unknown): string {
    if (!(error instanceof Error)) return String(error).slice(0, 600);
    const frame = error.stack?.split("\n").find((line) => line.includes("/bench/"));
    return `${error.message.slice(0, 600)}${frame === undefined ? "" : ` (${frame.trim()})`}`;
  }
}
