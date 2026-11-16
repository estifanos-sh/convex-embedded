import type { ReplicaPort } from "./linear/replica";
import { Verdict } from "./verdict";

const POLL_MS = 1000;
const FAULT_MS = 10_000;

/**
 * A product check's device process when it cannot go on: it reports why, with what its replica
 * says of its replication, and ends, so its parent writes a red naming the device's reason rather
 * than waiting out the run's guard.
 */
export class Device {
  constructor(
    private readonly replica: ReplicaPort,
    private readonly settleMs: number,
  ) {}

  /** Reports any throw the device did not catch as its failure. */
  watch(): void {
    process.on("uncaughtException", (error) => this.fail(error));
    process.on("unhandledRejection", (error) => this.fail(error));
  }

  /** `waiting`, or a throw naming `what` once the settle bound passes without it. */
  within<T>(what: () => string, waiting: Promise<T>): Promise<T> {
    let timer: ReturnType<typeof setTimeout> | undefined;
    return Promise.race([
      waiting,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => {
          const state = JSON.stringify(this.replica.state());
          void this.stall().then((said) =>
            reject(new Error(`${what()} within ${this.settleMs} ms: ${state}; ${said}`)),
          );
        }, this.settleMs);
      }),
    ]).finally(() => clearTimeout(timer));
  }

  /** `idle`, or a throw naming what the driver waits on once its state stands still. */
  async settled(): Promise<void> {
    let idle = false;
    const reached = this.replica.idle().then(() => {
      idle = true;
    });
    let seen = "";
    let since = Date.now();
    while (!idle) {
      await Promise.race([reached, new Promise((resolve) => setTimeout(resolve, POLL_MS))]);
      const state = JSON.stringify(this.replica.state());
      if (state !== seen) {
        seen = state;
        since = Date.now();
      }
      const bound = /"status":"(error|blocked)"/.test(state) ? FAULT_MS : this.settleMs;
      if (!idle && Date.now() - since > bound)
        throw new Error(`stalled at settle: ${state}; ${await this.stall()}`);
    }
  }

  async stall(): Promise<string> {
    const said = (await this.replica.stall()) ?? "the addon says nothing: built without --heap";
    console.error(`[${process.pid}] ${said}`);
    return said;
  }

  /** What the device's replica says of why it is not replicating, if anything. */
  get reason(): string | undefined {
    const { fault, refused } = this.replica;
    const said = [
      ...(fault === undefined ? [] : [`replication: ${fault}`]),
      ...(refused === undefined ? [] : [`its watch was refused: ${refused}`]),
    ];
    return said.length === 0 ? undefined : said.join("; ");
  }

  /** Sends the parent `{ done: "failed", error }` and ends the process. */
  fail(error: unknown): void {
    const { reason } = this;
    const failed = `${Verdict.message(error)}${reason === undefined ? "" : `; ${reason}`}`;
    process.send!({ done: "failed", error: failed }, () => process.exit(1));
  }
}
