import { Recovery, type RecoveryLane } from "../../../src/browser/recovery";
import type { Worker } from "../../../src/browser/runtime";

type Lanes = Pick<
  Recovery,
  "arm" | "progress" | "active" | "crashed" | "busy" | "changed" | "close"
>;

/** A recovery that holds no lane and runs no timer; a test draws only the signals it asserts on. */
export class FakeRecovery extends Recovery {
  constructor(
    worker: Worker,
    private readonly drawn: Partial<Lanes> = {},
  ) {
    super(worker, () => undefined);
  }

  override arm(lane: RecoveryLane): () => void {
    return this.drawn.arm ? this.drawn.arm(lane) : () => undefined;
  }

  override progress(lane: RecoveryLane): void {
    this.drawn.progress?.(lane);
  }

  override active(): void {
    this.drawn.active?.();
  }

  override crashed(): void {
    this.drawn.crashed?.();
  }

  override busy(remote: boolean): void {
    this.drawn.busy?.(remote);
  }

  override changed(walCheckpointDue?: boolean): void {
    this.drawn.changed?.(walCheckpointDue);
  }

  override close(): void {
    this.drawn.close?.();
  }
}
