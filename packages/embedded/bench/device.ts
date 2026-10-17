import type { ReplicaPort } from "./linear/replica";
import { Verdict } from "./verdict";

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
    return Promise.race([
      waiting,
      new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error(`${what()} within ${this.settleMs} ms`)), this.settleMs),
      ),
    ]);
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
