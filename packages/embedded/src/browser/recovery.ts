import type { RemoteTick } from "../storage/types";

export const WATCHDOG_IDLE_MS = 20_000;
export const WATCHDOG_POLL_MS = 1_000;
export const WAL_WRITE_IDLE_MS = 30_000;

export type WatchdogLane = "push" | "pull" | "remote-start" | "wal-write";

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

/** What a watchdog tells when an armed lane has gone idle past its deadline. */
export interface WatchdogHost {
  suspect(lane: WatchdogLane): void;
}

type WatchdogState =
  | { kind: "idle" }
  | { kind: "armed"; stop: () => void }
  | { kind: "suspect"; stop: () => void }
  | { kind: "closed" };

interface ArmedLane {
  armedAt: number;
  lane: WatchdogLane;
  lastProgressAt: number;
}

/**
 * Supervises armed lanes: one poll while any lane is armed, one suspicion per wedge. A suspect
 * watchdog stays quiet until the host retries the lane or resets it, so one wedge is told once.
 */
export class Watchdog {
  state: WatchdogState = { kind: "idle" };
  private nextToken = 1;
  private readonly lanes = new Map<number, ArmedLane>();

  constructor(
    private readonly host: WatchdogHost,
    private readonly idleMs: number = WATCHDOG_IDLE_MS,
    private readonly timer: RecoveryTimer = defaultTimer,
    private readonly pollMs: number = WATCHDOG_POLL_MS,
  ) {}

  progress(lane?: WatchdogLane): void {
    const at = this.timer.now();
    for (const entry of this.lanes.values()) {
      if (lane === undefined || entry.lane === lane) entry.lastProgressAt = at;
    }
  }

  arm(lane: WatchdogLane): () => void {
    if (this.state.kind === "closed") return () => undefined;
    const token = this.nextToken++;
    const armedAt = this.timer.now();
    this.lanes.set(token, { armedAt, lane, lastProgressAt: armedAt });
    if (this.state.kind === "idle") {
      this.state = { kind: "armed", stop: this.timer.interval(() => this.check(), this.pollMs) };
    }
    return () => {
      this.lanes.delete(token);
      this.settle();
    };
  }

  get suspected(): boolean {
    return this.state.kind === "suspect";
  }

  reset(): void {
    if (this.state.kind === "suspect") this.state = { kind: "armed", stop: this.state.stop };
    this.lanes.clear();
    this.settle();
  }

  retry(lane: WatchdogLane): void {
    const at = this.timer.now();
    for (const entry of this.lanes.values()) {
      if (entry.lane !== lane) continue;
      entry.armedAt = at;
      entry.lastProgressAt = at;
    }
    if (this.state.kind === "suspect") this.state = { kind: "armed", stop: this.state.stop };
  }

  close(): void {
    this.lanes.clear();
    if (this.state.kind === "armed" || this.state.kind === "suspect") this.state.stop();
    this.state = { kind: "closed" };
  }

  /** Stops polling once no lane is armed; a suspicion with no lane left has nothing to retry. */
  private settle(): void {
    if (this.lanes.size > 0 || this.state.kind === "idle" || this.state.kind === "closed") return;
    this.state.stop();
    this.state = { kind: "idle" };
  }

  private check(): void {
    if (this.state.kind !== "armed") return;
    const cutoff = this.timer.now() - this.idleMs;
    for (const entry of this.lanes.values()) {
      if (Math.max(entry.armedAt, entry.lastProgressAt) <= cutoff) {
        this.state = { kind: "suspect", stop: this.state.stop };
        this.host.suspect(entry.lane);
        return;
      }
    }
  }
}

/** Keeps one lane armed for exactly as long as work is owed on it. */
export class LaneWork {
  state: { kind: "idle" } | { kind: "owed"; disarm: () => void } = { kind: "idle" };

  constructor(
    private readonly host: { readonly recovery?: StoreRecovery },
    private readonly lane: WatchdogLane,
  ) {}

  sync(owed: boolean): void {
    if (owed) {
      if (this.state.kind === "idle") {
        const disarm = this.host.recovery?.arm(this.lane);
        if (disarm !== undefined) this.state = { kind: "owed", disarm };
      }
      return;
    }
    if (this.state.kind === "owed") this.state.disarm();
    this.state = { kind: "idle" };
  }
}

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

/** The runtime a recovery drives: what it degrades, reconnects, abandons, and checkpoints. */
export interface RecoveryHost {
  degrade(error: string): void;
  reconnect(error: string): void;
  abandon(error: Error): void;
  checkpoint(): Promise<void>;
}

export interface StoreRecoveryOptions {
  idleMs?: number;
  pollMs?: number;
  walWriteIdleMs?: number;
  walWritePollMs?: number;
  timer?: RecoveryTimer;
}

/**
 * One store instance's supervisor. Live, it arms lanes on the watchdog and paces WAL checkpoints
 * behind local activity; a wedge behind a silent transport reconnects once, any other wedge
 * abandons the instance, after which the recovery is dead and then closed.
 */
export class StoreRecovery implements WatchdogHost {
  state: "live" | "dead" | "closed" = "live";
  readonly watchdog: Watchdog;
  private readonly timer: RecoveryTimer;
  private readonly walWriteIdleMs: number;
  private readonly walWritePollMs: number;
  private readonly idleMs: number;
  private walTicker: (() => void) | undefined;
  private walWriteInFlight = false;
  private remoteBusy = false;
  private generation = 0;
  private activityGeneration = 0;
  private lastActivityAt: number;
  private lastWalWriteAt: number;
  private lastTransportActivityAt: number;
  private readonly silentRetries = new Map<WatchdogLane, number>();

  constructor(
    private readonly host: RecoveryHost,
    options: StoreRecoveryOptions = {},
  ) {
    this.timer = options.timer ?? defaultTimer;
    this.walWriteIdleMs = options.walWriteIdleMs ?? WAL_WRITE_IDLE_MS;
    this.walWritePollMs = options.walWritePollMs ?? this.walWriteIdleMs;
    this.idleMs = options.idleMs ?? WATCHDOG_IDLE_MS;
    this.lastTransportActivityAt = this.timer.now();
    this.watchdog = new Watchdog(this, this.idleMs, this.timer, options.pollMs ?? WATCHDOG_POLL_MS);
    this.lastActivityAt = this.timer.now();
    this.lastWalWriteAt = this.timer.now();
  }

  arm(lane: WatchdogLane): () => void {
    const disarm = this.watchdog.arm(lane);
    let armed = true;
    return () => {
      if (!armed) return;
      armed = false;
      disarm();
      this.silentRetries.delete(lane);
    };
  }

  get remoteGeneration(): number {
    return this.generation;
  }

  progress(generation?: number, lane?: WatchdogLane): void {
    if (generation !== undefined && generation !== this.generation) return;
    if (lane !== undefined) this.watchdog.progress(lane);
    this.lastTransportActivityAt = this.timer.now();
  }

  transportActive(generation?: number): void {
    if (generation !== undefined && generation !== this.generation) return;
    this.lastTransportActivityAt = this.timer.now();
  }

  reportThreadError(generation?: number): void {
    if (generation !== undefined && generation !== this.generation) return;
    this.suspect("wal-write");
  }

  onRemoteActive(): void {
    this.remoteBusy = true;
  }

  onRemoteSettled(): void {
    this.remoteBusy = false;
  }

  /**
   * A local commit landed. When the store reports its WAL past the checkpoint bound, the
   * checkpoint runs as the next store job — no timer, and never inside the commit.
   */
  onStoreChange(walCheckpointDue = false): void {
    this.lastActivityAt = this.timer.now();
    this.activityGeneration += 1;
    this.armWalTicker();
    if (walCheckpointDue) void this.checkpoint(true);
  }

  suspect(lane: WatchdogLane): void {
    if (this.state !== "live") return;
    if ((lane === "push" || lane === "pull" || lane === "remote-start") && this.transportSilent()) {
      const retries = (this.silentRetries.get(lane) ?? 0) + 1;
      this.silentRetries.set(lane, retries);
      if (retries === 1) {
        this.host.reconnect("embedded remote replication offline; reconnecting");
        this.watchdog.retry(lane);
        return;
      }
    }
    this.state = "dead";
    this.host.degrade(`embedded store instance wedged on ${lane} lane`);
    this.generation += 1;
    this.silentRetries.clear();
    this.host.abandon(new Error(`embedded store instance wedged on ${lane} lane`));
    this.close();
  }

  close(): void {
    if (this.state === "closed") return;
    this.state = "closed";
    this.watchdog.close();
    this.stopWalTicker();
  }

  private transportSilent(): boolean {
    return this.timer.now() - this.lastTransportActivityAt >= this.idleMs;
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
    if (this.state !== "live" || this.walWriteInFlight) return;
    if (!forced && !this.walWriteDue()) return;
    this.walWriteInFlight = true;
    this.lastWalWriteAt = this.timer.now();
    const activityGeneration = this.activityGeneration;
    const disarm = this.watchdog.arm("wal-write");
    let succeeded = false;
    try {
      await this.host.checkpoint();
      succeeded = true;
    } catch {
    } finally {
      disarm();
      this.walWriteInFlight = false;
      if (succeeded && activityGeneration === this.activityGeneration) {
        this.stopWalTicker();
      } else {
        this.armWalTicker();
      }
    }
  }

  private armWalTicker(): void {
    if (this.state === "closed" || this.walTicker !== undefined) return;
    this.walTicker = this.timer.interval(() => void this.checkpoint(), this.walWritePollMs);
  }

  private stopWalTicker(): void {
    if (this.walTicker === undefined) return;
    this.walTicker();
    this.walTicker = undefined;
  }
}
