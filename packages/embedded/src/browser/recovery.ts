export const WATCHDOG_IDLE_MS = 20_000;
export const WATCHDOG_POLL_MS = 1_000;
export const WAL_WRITE_IDLE_MS = 30_000;

export type WatchdogLane = "push" | "pull" | "remote-start" | "wal-write";

export interface RecoveryTimer {
  now(): number;
  setInterval(callback: () => void, ms: number): unknown;
  clearInterval(handle: unknown): void;
}

const defaultTimer: RecoveryTimer = {
  now: () => performance.now(),
  setInterval: (callback, ms) => setInterval(callback, ms),
  clearInterval: (handle) => clearInterval(handle as ReturnType<typeof setInterval>),
};

export class Watchdog {
  private nextToken = 1;
  private ticker: unknown;
  private suspected = false;
  private disposed = false;
  private readonly active = new Map<
    number,
    { armedAt: number; lane: WatchdogLane; lastProgressAt: number }
  >();

  constructor(
    private readonly onSuspect: (lane: WatchdogLane) => void,
    private readonly idleMs: number = WATCHDOG_IDLE_MS,
    private readonly timer: RecoveryTimer = defaultTimer,
    private readonly pollMs: number = WATCHDOG_POLL_MS,
  ) {}

  progress(lane?: WatchdogLane): void {
    const at = this.timer.now();
    for (const entry of this.active.values()) {
      if (lane === undefined || entry.lane === lane) entry.lastProgressAt = at;
    }
  }

  arm(lane: WatchdogLane): () => void {
    if (this.disposed) return () => undefined;
    const token = this.nextToken++;
    const armedAt = this.timer.now();
    this.active.set(token, { armedAt, lane, lastProgressAt: armedAt });
    if (this.ticker === undefined) {
      this.ticker = this.timer.setInterval(() => this.check(), this.pollMs);
    }
    return () => {
      this.active.delete(token);
      this.stopTickingIfIdle();
    };
  }

  get isSuspect(): boolean {
    return this.suspected;
  }

  reset(): void {
    this.suspected = false;
    this.active.clear();
    this.stopTickingIfIdle();
  }

  retry(lane: WatchdogLane): void {
    const at = this.timer.now();
    for (const entry of this.active.values()) {
      if (entry.lane !== lane) continue;
      entry.armedAt = at;
      entry.lastProgressAt = at;
    }
    this.suspected = false;
  }

  dispose(): void {
    this.disposed = true;
    this.suspected = false;
    this.active.clear();
    this.stopTickingIfIdle();
  }

  private stopTickingIfIdle(): void {
    if (this.active.size > 0 || this.ticker === undefined) return;
    this.timer.clearInterval(this.ticker);
    this.ticker = undefined;
  }

  private check(): void {
    if (this.suspected) return;
    const cutoff = this.timer.now() - this.idleMs;
    for (const entry of this.active.values()) {
      if (Math.max(entry.armedAt, entry.lastProgressAt) <= cutoff) {
        this.suspected = true;
        this.onSuspect(entry.lane);
        return;
      }
    }
  }
}

export class LaneWork {
  private disarm: (() => void) | undefined;

  constructor(
    private readonly recovery: () => StoreRecovery | undefined,
    private readonly lane: WatchdogLane,
  ) {}

  sync(owed: boolean): void {
    if (owed) {
      this.disarm ??= this.recovery()?.arm(this.lane);
      return;
    }
    this.disarm?.();
    this.disarm = undefined;
  }
}

export interface WalWriteDecision {
  now: number;
  lastActivityAt: number;
  lastWalWriteAt: number;
  remoteBusy: boolean;
  idleMs?: number;
}

export function walWriteDue(decision: WalWriteDecision): boolean {
  if (decision.remoteBusy) return false;
  const idleMs = decision.idleMs ?? WAL_WRITE_IDLE_MS;
  if (decision.now - decision.lastActivityAt < idleMs) return false;
  if (decision.now - decision.lastWalWriteAt < idleMs) return false;
  return true;
}

export function rebuildIndeterminateMutationError(): Error {
  const error = new Error(
    "The mutation was accepted but its result is indeterminate after a store-instance rebuild.",
  );
  error.name = "ConvexEmbeddedMutationIndeterminateError";
  return error;
}

export interface RebuildableMutation {
  reject(error: unknown): void;
}

export function rejectMutationsForRebuild(
  mutations: Map<string, RebuildableMutation>,
  error: Error = rebuildIndeterminateMutationError(),
): void {
  for (const mutation of mutations.values()) mutation.reject(error);
  mutations.clear();
}

export interface RecoveryHost {
  now(): number;
  emitDegraded(error: string): void;
  emitRemoteError(error: string): void;
  closeRemoteSocket?(): void;
  deadInstance(error: Error): void;
  walWrite(): Promise<void>;
}

export interface StoreRecoveryOptions {
  idleMs?: number;
  pollMs?: number;
  walWriteIdleMs?: number;
  walWritePollMs?: number;
  timer?: RecoveryTimer;
}

export class StoreRecovery {
  readonly watchdog: Watchdog;
  private readonly timer: RecoveryTimer;
  private readonly walWriteIdleMs: number;
  private readonly idleMs: number;
  private readonly walWriteTicker: unknown;
  private terminating = false;
  private remoteBusy = false;
  private disposed = false;
  private generation = 0;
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
    this.idleMs = options.idleMs ?? WATCHDOG_IDLE_MS;
    this.lastTransportActivityAt = this.timer.now();
    this.watchdog = new Watchdog(
      (lane) => this.onSuspect(lane),
      options.idleMs ?? WATCHDOG_IDLE_MS,
      this.timer,
      options.pollMs ?? WATCHDOG_POLL_MS,
    );
    this.lastActivityAt = this.timer.now();
    this.lastWalWriteAt = this.timer.now();
    this.walWriteTicker = this.timer.setInterval(
      () => void this.walWrite(),
      options.walWritePollMs ?? this.walWriteIdleMs,
    );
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
    this.onSuspect("wal-write");
  }

  onRemoteActive(): void {
    this.remoteBusy = true;
    this.lastActivityAt = this.timer.now();
  }

  onRemoteSettled(): void {
    this.remoteBusy = false;
  }

  onRemoteIdle(): void {
    this.remoteBusy = false;
    this.lastActivityAt = this.timer.now();
  }

  onLocalCommit(): void {
    this.lastActivityAt = this.timer.now();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.watchdog.dispose();
    this.timer.clearInterval(this.walWriteTicker);
  }

  private onSuspect(lane: WatchdogLane): void {
    if (this.terminating || this.disposed) return;
    if ((lane === "push" || lane === "pull" || lane === "remote-start") && this.transportSilent()) {
      const retries = (this.silentRetries.get(lane) ?? 0) + 1;
      this.silentRetries.set(lane, retries);
      if (retries === 1) {
        this.host.emitRemoteError("embedded remote replication offline; reconnecting");
        this.host.closeRemoteSocket?.();
        this.watchdog.retry(lane);
        return;
      }
    }
    this.terminating = true;
    this.host.emitDegraded(`embedded store instance wedged on ${lane} lane`);
    this.generation += 1;
    this.silentRetries.clear();
    this.host.deadInstance(new Error(`embedded store instance wedged on ${lane} lane`));
    this.dispose();
  }

  private transportSilent(): boolean {
    return this.timer.now() - this.lastTransportActivityAt >= this.idleMs;
  }

  private async walWrite(): Promise<void> {
    if (this.terminating || this.disposed) return;
    if (
      !walWriteDue({
        idleMs: this.walWriteIdleMs,
        lastActivityAt: this.lastActivityAt,
        lastWalWriteAt: this.lastWalWriteAt,
        now: this.timer.now(),
        remoteBusy: this.remoteBusy,
      })
    ) {
      return;
    }
    this.lastWalWriteAt = this.timer.now();
    const disarm = this.watchdog.arm("wal-write");
    try {
      await this.host.walWrite();
    } catch {
    } finally {
      disarm();
    }
  }
}
