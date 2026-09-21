import { failed } from "../runtime/connection";
import type { RemoteTick } from "../storage/types";
import type { Worker } from "./runtime";

export const RECOVERY_IDLE_MS = 20_000;
export const RECOVERY_POLL_MS = 1_000;
export const WAL_WRITE_IDLE_MS = 30_000;

export type RecoveryLane = "pull" | "remote-start" | "wal-write";

export interface RecoveryTimer {
  now(): number;
  /** Starts a repeating callback and returns what stops it. */
  interval(callback: () => void, ms: number): () => void;
}

const defaultTimer: RecoveryTimer = {
  now: () => performance.now(),
  interval: (callback, ms) => {
    const handle = setInterval(callback, ms);
    return () => clearInterval(handle);
  },
};

export interface RecoveryOptions {
  idleMs?: number;
  pollMs?: number;
  walWriteIdleMs?: number;
  walWritePollMs?: number;
  timer?: RecoveryTimer;
}

interface Lane {
  armedAt: number;
  progressAt: number;
  /** Whether a silent transport already reconnected once for this hold; the next wedge is terminal. */
  reconnected: boolean;
}

type RecoveryState =
  | { kind: "idle" }
  | { kind: "armed"; stop: () => void }
  | { kind: "suspect"; stop: () => void }
  | { kind: "closed" };

const LANES: readonly RecoveryLane[] = ["pull", "remote-start", "wal-write"];

export function remoteTickChangesStore(tick: RemoteTick): boolean {
  return (
    tick.pullSnapshots > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.rowsApplied > 0 ||
    tick.pushAccepted > 0 ||
    tick.pushed > 0 ||
    tick.settlements.length > 0 ||
    tick.changedResults.length > 0 ||
    tick.retainedRevisions.length > 0
  );
}

/**
 * One store instance's supervisor. `idle` holds no lane; `armed` polls while any lane is held;
 * `suspect` has told one wedge and stays quiet until that lane retries. A wedge behind a silent
 * transport reconnects once; any other wedge fails the page's local connection, abandons the
 * instance through `abandon`, and closes the recovery. WAL checkpoints pace behind local
 * activity while the remote is quiet.
 */
export class Recovery {
  state: RecoveryState = { kind: "idle" };
  private readonly lanes: { [L in RecoveryLane]?: Lane } = {};
  private readonly timer: RecoveryTimer;
  private readonly idleMs: number;
  private readonly pollMs: number;
  private readonly walWriteIdleMs: number;
  private readonly walWritePollMs: number;
  private walTicker: (() => void) | undefined;
  private walWriteInFlight = false;
  private remoteBusy = false;
  private activityGeneration = 0;
  private lastActivityAt: number;
  private lastWalWriteAt: number;
  private lastTransportActivityAt: number;

  constructor(
    private readonly worker: Worker,
    private readonly abandon: (error: Error) => void,
    options: RecoveryOptions = {},
  ) {
    this.timer = options.timer ?? defaultTimer;
    this.idleMs = options.idleMs ?? RECOVERY_IDLE_MS;
    this.pollMs = options.pollMs ?? RECOVERY_POLL_MS;
    this.walWriteIdleMs = options.walWriteIdleMs ?? WAL_WRITE_IDLE_MS;
    this.walWritePollMs = options.walWritePollMs ?? this.walWriteIdleMs;
    this.lastActivityAt = this.timer.now();
    this.lastWalWriteAt = this.lastActivityAt;
    this.lastTransportActivityAt = this.lastActivityAt;
  }

  /** Holds `lane` until the returned disarm runs; a lane already held keeps its older deadline. */
  arm(lane: RecoveryLane): () => void {
    if (this.state.kind === "closed" || this.lanes[lane] !== undefined) return () => undefined;
    const at = this.timer.now();
    const held: Lane = { armedAt: at, progressAt: at, reconnected: false };
    this.lanes[lane] = held;
    if (this.state.kind === "idle") {
      this.state = { kind: "armed", stop: this.timer.interval(() => this.check(), this.pollMs) };
    }
    return () => {
      if (this.lanes[lane] !== held) return;
      this.lanes[lane] = undefined;
      this.settle();
    };
  }

  /** Ingress on `lane`: its deadline and the transport's liveness both move. */
  progress(lane: RecoveryLane): void {
    const held = this.lanes[lane];
    if (held !== undefined) held.progressAt = this.timer.now();
    this.active();
  }

  /** The socket opened, spoke, or was spoken to. */
  active(): void {
    this.lastTransportActivityAt = this.timer.now();
  }

  /** A WASM thread died: the instance is wedged wherever it was. */
  crashed(): void {
    this.suspect("wal-write");
  }

  busy(remote: boolean): void {
    this.remoteBusy = remote;
  }

  /**
   * A local commit landed. When the store reports its WAL past the checkpoint bound, the
   * checkpoint runs as the next store job — no timer, and never inside the commit.
   */
  changed(walCheckpointDue = false): void {
    this.lastActivityAt = this.timer.now();
    this.activityGeneration += 1;
    this.armWalTicker();
    if (walCheckpointDue) void this.checkpoint(true);
  }

  close(): void {
    if (this.state.kind === "closed") return;
    if (this.state.kind !== "idle") this.state.stop();
    this.state = { kind: "closed" };
    for (const lane of LANES) this.lanes[lane] = undefined;
    this.stopWalTicker();
  }

  private suspect(lane: RecoveryLane): void {
    if (this.state.kind === "closed") return;
    const held = this.lanes[lane];
    if (
      lane !== "wal-write" &&
      held !== undefined &&
      !held.reconnected &&
      this.timer.now() - this.lastTransportActivityAt >= this.idleMs
    ) {
      held.reconnected = true;
      held.armedAt = held.progressAt = this.timer.now();
      if (this.state.kind === "suspect") this.state = { kind: "armed", stop: this.state.stop };
      this.worker.remote.error("embedded remote replication offline; reconnecting");
      void this.worker.remote.transport.close();
      return;
    }
    const error = new Error(`embedded store instance wedged on ${lane} lane`);
    this.worker.page?.frame(failed(error));
    this.close();
    this.abandon(error);
  }

  /** Stops polling once no lane is held; a suspicion with no lane left has nothing to retry. */
  private settle(): void {
    if (this.state.kind === "idle" || this.state.kind === "closed") return;
    if (LANES.some((lane) => this.lanes[lane] !== undefined)) return;
    this.state.stop();
    this.state = { kind: "idle" };
  }

  private check(): void {
    if (this.state.kind !== "armed") return;
    const cutoff = this.timer.now() - this.idleMs;
    for (const lane of LANES) {
      const held = this.lanes[lane];
      if (held !== undefined && Math.max(held.armedAt, held.progressAt) <= cutoff) {
        this.state = { kind: "suspect", stop: this.state.stop };
        this.suspect(lane);
        return;
      }
    }
  }

  private walWriteDue(): boolean {
    if (this.remoteBusy) return false;
    const now = this.timer.now();
    return (
      now - this.lastActivityAt >= this.walWriteIdleMs &&
      now - this.lastWalWriteAt >= this.walWriteIdleMs
    );
  }

  private async checkpoint(forced = false): Promise<void> {
    if (this.state.kind === "closed" || this.walWriteInFlight) return;
    if (!forced && !this.walWriteDue()) return;
    this.walWriteInFlight = true;
    this.lastWalWriteAt = this.timer.now();
    const activityGeneration = this.activityGeneration;
    const disarm = this.arm("wal-write");
    let succeeded = false;
    try {
      await this.worker.store.wal.write();
      succeeded = true;
    } catch {
    } finally {
      disarm();
      this.walWriteInFlight = false;
      if (succeeded && activityGeneration === this.activityGeneration) this.stopWalTicker();
      else this.armWalTicker();
    }
  }

  private armWalTicker(): void {
    if (this.state.kind === "closed" || this.walTicker !== undefined) return;
    this.walTicker = this.timer.interval(() => void this.checkpoint(), this.walWritePollMs);
  }

  private stopWalTicker(): void {
    if (this.walTicker === undefined) return;
    this.walTicker();
    this.walTicker = undefined;
  }
}
