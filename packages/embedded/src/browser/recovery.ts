import { EmbeddedError } from "../lib/error";
import { record } from "../lib/record";
import { getTimerTime } from "../lib/time";
import { failed } from "../runtime/connection";
import { Calls } from "./calls";
import type { Worker } from "./runtime";

export const RECOVERY_IDLE_MS = 20_000;
/** The actor's own deadline for one hosted call, unless its remote client names another. */
export const RECOVERY_CALL_MS = 30_000;
export const RECOVERY_POLL_MS = 1_000;
export const WAL_WRITE_IDLE_MS = 30_000;
/**
 * The most WAL frames one checkpoint store job backfills. A checkpoint of a log past its bound
 * runs as a sequence of these jobs, so author work queued behind it waits for one step, not the
 * whole log: on OPFS each backfilled frame is a synchronous page write.
 */
export const WAL_WRITE_STEP_FRAMES = 256;
/**
 * How long a draining checkpoint waits for the next local commit before its next step. A step
 * runs after each commit or after this quiet period, so an author's store jobs queue behind at
 * most the one step already running, while a quiet store still drains at once.
 */
export const WAL_WRITE_STEP_QUIET_MS = 16;

export type RecoveryLane = "pull" | "remote-start" | "wal-write";

export interface RecoveryOptions {
  idleMs?: number;
  callMs?: number;
  pollMs?: number;
  walWriteIdleMs?: number;
  walWritePollMs?: number;
}

interface Lane {
  armedAt: number;
  progressAt: number;
  /** Whether a silent transport already reconnected once for this hold; the next wedge is terminal. */
  reconnected: boolean;
}

type Interval = ReturnType<typeof setInterval>;

type RecoveryState =
  | { kind: "idle" }
  | { kind: "armed"; poll: Interval }
  | { kind: "suspect"; poll: Interval }
  | { kind: "closed" };

const LANES: readonly RecoveryLane[] = ["pull", "remote-start", "wal-write"];

const WASM_TRAP = /unreachable|out of bounds|null function|indirect call|panicked|RuntimeError/i;

interface TrapScope {
  addEventListener?: (type: string, listener: (event: unknown) => void) => void;
  removeEventListener?: (type: string, listener: (event: unknown) => void) => void;
}

/** The wasm trap an event on the worker global carries, if it is one. */
function trap(candidate: unknown): Error | undefined {
  const error =
    candidate instanceof Error
      ? candidate
      : typeof candidate === "string"
        ? new EmbeddedError("EMBEDDED_RUNTIME", candidate)
        : undefined;
  if (error === undefined) return undefined;
  const runtimeError = record(Reflect.get(globalThis, "WebAssembly"))?.RuntimeError;
  const isRuntimeError = typeof runtimeError === "function" && error instanceof runtimeError;
  return isRuntimeError || WASM_TRAP.test(error.message) ? error : undefined;
}

/**
 * One store instance's supervisor. `idle` holds no lane; `armed` polls while any lane is held;
 * `suspect` has told one wedge and stays quiet until that lane retries. A wedge behind a silent
 * transport reconnects once; any other wedge fails the page's local connection, abandons the
 * instance through `abandon`, and closes the recovery. WAL checkpoints pace behind local
 * activity while the remote is quiet.
 *
 * A Rust panic traps the wasm instance: the job that panicked never reports back, and the lanes
 * would read the silence as a wedge twenty seconds later. The trap surfaces on the worker global
 * first — on `error` or `unhandledrejection`, since the napi lane delivers store jobs on either
 * path — and is failed the moment it does, with the panic message the artifact wrote to stderr.
 */
export class Recovery {
  state: RecoveryState = { kind: "idle" };
  /** The hosted calls in flight: transport, which a lane waits on without being wedged. */
  readonly calls = new Calls();
  private readonly lanes: { [L in RecoveryLane]?: Lane } = {};
  private readonly idleMs: number;
  private callMs: number;
  private readonly pollMs: number;
  private readonly walWriteIdleMs: number;
  private readonly walWritePollMs: number;
  private walTicker: Interval | undefined;
  private walWriteInFlight = false;
  /** Releases a draining checkpoint's wait for its next step; a local commit calls it. */
  private stepTurn: (() => void) | undefined;
  private remoteBusy = false;
  private activityGeneration = 0;
  private lastActivityAt: number;
  private lastWalWriteAt: number;
  private lastTransportActivityAt: number;
  private readonly unwatch: () => void;

  constructor(
    private readonly worker: Worker,
    private readonly abandon: (error: Error) => void,
    options: RecoveryOptions = {},
  ) {
    this.idleMs = options.idleMs ?? RECOVERY_IDLE_MS;
    this.callMs = options.callMs ?? RECOVERY_CALL_MS;
    this.pollMs = options.pollMs ?? RECOVERY_POLL_MS;
    this.walWriteIdleMs = options.walWriteIdleMs ?? WAL_WRITE_IDLE_MS;
    this.walWritePollMs = options.walWritePollMs ?? this.walWriteIdleMs;
    this.lastActivityAt = getTimerTime();
    this.lastWalWriteAt = this.lastActivityAt;
    this.lastTransportActivityAt = this.lastActivityAt;
    this.unwatch = this.watch();
  }

  private watch(): () => void {
    const scope: TrapScope = globalThis;
    if (scope.addEventListener === undefined) return () => undefined;
    const onError = (event: unknown) => {
      const { error, message } = record(event) ?? {};
      const trapped = trap(error) ?? trap(message);
      if (trapped) this.trapped(trapped);
    };
    const onRejection = (event: unknown) => {
      const trapped = trap(record(event)?.reason);
      if (trapped) this.trapped(trapped);
    };
    scope.addEventListener("error", onError);
    scope.addEventListener("unhandledrejection", onRejection);
    return () => {
      scope.removeEventListener?.("error", onError);
      scope.removeEventListener?.("unhandledrejection", onRejection);
    };
  }

  private trapped(error: Error): void {
    if (this.state.kind === "closed") return;
    const stderr = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${stderr || error.message}`),
    );
  }

  /** Holds `lane` until the returned disarm runs; a lane already held keeps its older deadline. */
  arm(lane: RecoveryLane): () => void {
    if (this.state.kind === "closed" || this.lanes[lane] !== undefined) return () => undefined;
    const at = getTimerTime();
    const held: Lane = { armedAt: at, progressAt: at, reconnected: false };
    this.lanes[lane] = held;
    if (this.state.kind === "idle") {
      this.state = { kind: "armed", poll: setInterval(() => this.check(), this.pollMs) };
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
    if (held !== undefined) held.progressAt = getTimerTime();
    this.active();
  }

  /** The socket opened, spoke, or was spoken to. */
  active(): void {
    this.lastTransportActivityAt = getTimerTime();
  }

  /** The actor sent `message`; a call it opens ends by the actor's own deadline for it. */
  sent(message: string): void {
    this.calls.sent(message, getTimerTime() + this.callMs);
    this.active();
  }

  /** The deployment sent `message`. */
  received(message: string): void {
    this.calls.received(message);
    this.active();
  }

  /** The socket went away with every call on it. */
  dropped(): void {
    this.calls.reset();
  }

  /** The actor's deadline for one hosted call, as its remote client was started with. */
  bound(callMs: number): void {
    this.callMs = callMs;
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
    this.lastActivityAt = getTimerTime();
    this.activityGeneration += 1;
    this.stepTurn?.();
    this.armWalTicker();
    if (walCheckpointDue) void this.checkpoint(true);
  }

  close(): void {
    if (this.state.kind === "closed") return;
    if (this.state.kind !== "idle") clearInterval(this.state.poll);
    this.state = { kind: "closed" };
    this.stepTurn?.();
    for (const lane of LANES) this.lanes[lane] = undefined;
    this.stopWalTicker();
    this.unwatch();
  }

  private suspect(lane: RecoveryLane): void {
    if (this.state.kind === "closed") return;
    const held = this.lanes[lane];
    if (
      lane !== "wal-write" &&
      held !== undefined &&
      !held.reconnected &&
      getTimerTime() - this.lastTransportActivityAt >= this.idleMs
    ) {
      this.reconnect(held);
      return;
    }
    const context = this.worker.wasm?.stderr;
    this.fail(
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `embedded store instance wedged on ${lane} lane${context ? `: ${context}` : ""}`,
      ),
    );
  }

  /** Closes a silent socket once for `held`; the actor reconnects, and the lane starts afresh. */
  private reconnect(held: Lane): void {
    held.reconnected = true;
    held.armedAt = held.progressAt = getTimerTime();
    if (this.state.kind === "suspect") this.state = { kind: "armed", poll: this.state.poll };
    this.worker.remote.error("embedded remote replication offline; reconnecting");
    void this.worker.remote.transport.close();
  }

  private fail(error: Error): void {
    this.worker.page?.frame(failed(error));
    this.close();
    this.abandon(error);
  }

  /** Stops polling once no lane is held; a suspicion with no lane left has nothing to retry. */
  private settle(): void {
    if (this.state.kind === "idle" || this.state.kind === "closed") return;
    if (LANES.some((lane) => this.lanes[lane] !== undefined)) return;
    clearInterval(this.state.poll);
    this.state = { kind: "idle" };
  }

  /**
   * Tells a wedge on a lane that made no local progress for the idle deadline. A lane waiting on
   * a hosted call is waiting on the transport, which the actor's own deadline for the call bounds
   * and the connection reports; its idle deadline counts from the call's end. A call the actor
   * keeps past its own deadline is a dead actor's, and the lane is judged from that deadline.
   */
  private check(): void {
    if (this.state.kind !== "armed") return;
    const now = getTimerTime();
    const cutoff = now - this.idleMs;
    const due = this.calls.due;
    const waiting = due !== undefined && now < due;
    for (const lane of LANES) {
      const held = this.lanes[lane];
      if (held !== undefined && lane !== "wal-write" && waiting) {
        // A call waits on the transport, but a socket silent for the idle deadline is dead
        // whatever it carries: it reconnects, as a silent socket under any lane does.
        if (now - this.lastTransportActivityAt >= this.idleMs && !held.reconnected) {
          this.reconnect(held);
          return;
        }
        held.progressAt = now;
        continue;
      }
      if (held !== undefined && Math.max(held.armedAt, held.progressAt) <= cutoff) {
        this.state = { kind: "suspect", poll: this.state.poll };
        this.suspect(lane);
        return;
      }
    }
  }

  private walWriteDue(): boolean {
    if (this.remoteBusy) return false;
    const now = getTimerTime();
    return (
      now - this.lastActivityAt >= this.walWriteIdleMs &&
      now - this.lastWalWriteAt >= this.walWriteIdleMs
    );
  }

  private async checkpoint(forced = false): Promise<void> {
    if (this.state.kind === "closed" || this.walWriteInFlight) return;
    if (!forced && !this.walWriteDue()) return;
    this.walWriteInFlight = true;
    this.lastWalWriteAt = getTimerTime();
    const activityGeneration = this.activityGeneration;
    const disarm = this.arm("wal-write");
    let succeeded = false;
    try {
      await this.drain();
      succeeded = true;
    } catch {
    } finally {
      disarm();
      this.walWriteInFlight = false;
      if (succeeded && activityGeneration === this.activityGeneration) this.stopWalTicker();
      else this.armWalTicker();
    }
  }

  /** Checkpoints the whole log in bounded steps, each its own store job and `store.checkpoint` span. */
  private async drain(): Promise<void> {
    const { store, trace } = this.worker;
    let remaining = 1;
    while (remaining > 0 && this.state.kind !== "closed") {
      const step = await trace.span("store.checkpoint", {}, async (live) => {
        const written = await store.wal.bounded.write(WAL_WRITE_STEP_FRAMES);
        live.set({ frames: written.frames, remaining: written.remaining });
        return written;
      });
      this.progress("wal-write");
      remaining = step.remaining;
      if (remaining > 0) await this.turn();
    }
  }

  /** The next step's turn: the next local commit, or a quiet period without one. */
  private turn(): Promise<void> {
    return new Promise((resolve) => {
      const release = () => {
        clearTimeout(quiet);
        this.stepTurn = undefined;
        resolve();
      };
      const quiet = setTimeout(release, WAL_WRITE_STEP_QUIET_MS);
      this.stepTurn = release;
    });
  }

  private armWalTicker(): void {
    if (this.state.kind === "closed" || this.walTicker !== undefined) return;
    this.walTicker = setInterval(() => void this.checkpoint(), this.walWritePollMs);
  }

  private stopWalTicker(): void {
    clearInterval(this.walTicker);
    this.walTicker = undefined;
  }
}
