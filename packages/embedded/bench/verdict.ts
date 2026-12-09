import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { inspect } from "node:util";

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

  /** The error's own stack, then each cause's: a bundled check's frames name no `/bench/` file. */
  static message(error: unknown): string {
    const lines: string[] = [];
    for (let at: unknown = error; at !== undefined; at = at instanceof Error ? at.cause : undefined)
      lines.push(at instanceof Error ? (at.stack ?? `${at.name}: ${at.message}`) : inspect(at));
    return lines.join("\ncaused by: ");
  }
}
