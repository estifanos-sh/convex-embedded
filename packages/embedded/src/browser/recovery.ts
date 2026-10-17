import { EmbeddedError } from "../lib/error";
import { record, text } from "../lib/record";
import { failed } from "../runtime/connection";
import type { Supervisor, Worker } from "../worker/runtime";

type RecoveryState = { kind: "open" } | { kind: "closed" };

interface TrapScope {
  addEventListener?: (type: string, listener: (event: unknown) => void) => void;
  removeEventListener?: (type: string, listener: (event: unknown) => void) => void;
}

/**
 * The wasm trap an error on the worker global is, if it is one: the engine throws a trap as
 * `WebAssembly.RuntimeError`, this realm's or, crossing from another, one named so. An
 * application's own error is not one, whatever its message says.
 */
function trap(candidate: unknown): Error | undefined {
  if (candidate instanceof WebAssembly.RuntimeError) return candidate;
  return candidate instanceof Error && candidate.name === "RuntimeError" ? candidate : undefined;
}

/**
 * The trap an `error` event on the worker global reports. An error thrown in this realm comes with
 * its object and is judged by it; an error event with none is an uncaught error of another realm,
 * one of the store's threads, whose panic aborts the module, so it fails the store too. Its
 * message is only shown, never read for a verdict.
 */
function trapped(event: unknown): Error | undefined {
  const fields = record(event);
  const error = fields?.error;
  if (error !== undefined && error !== null) return trap(error);
  return new EmbeddedError("EMBEDDED_RUNTIME", text(fields?.message) ?? "a store thread failed");
}

/**
 * One store instance's supervisor. Elapsed time never ends the instance. Only an event does: a
 * trap on the worker global, a thread's `error` or `messageerror`, which fail the page's local
 * connection, abandon the instance through `abandon` and close the recovery. A store slow by any
 * amount is waited for, and one that stops with no event (a deadlock) hangs, as a page's own
 * infinite loop would.
 *
 * It runs the store's maintenance as the store's own machine asks, with no timer: each step it
 * asks for is one store job, issued after the jobs already queued, so an author's job waits
 * behind at most one step. Every commit's wake, whatever committed (a write, an open, a pulled
 * page, the store's own bookkeeping), names the step its debt is owed, which the module hands
 * this worker as it returns; each step names the next; and once a run of steps ends, one idle
 * wake asks whether more work is worth a step.
 *
 * A Rust panic traps the wasm instance, and the job that panicked never reports back. The trap
 * surfaces on the worker global — on `error` or `unhandledrejection`, since the napi lane
 * delivers store jobs on either path — and is failed the moment it does, with the panic message
 * the artifact wrote to stderr.
 */
export class Recovery implements Supervisor {
  state: RecoveryState = { kind: "open" };
  /** Whether a run of maintenance steps is under way, and whether the store changed since. */
  private pacing = false;
  private changedSince = false;
  private readonly unwatch: () => void;

  constructor(
    private readonly worker: Worker,
    /** What the module last wrote to stderr: a panic's message, once one aborted it. */
    private readonly stderr: () => string,
    private readonly abandon: (error: Error) => void,
  ) {
    this.unwatch = this.watch();
  }

  private watch(): () => void {
    const scope: TrapScope = globalThis;
    if (scope.addEventListener === undefined) return () => undefined;
    const onError = (event: unknown) => {
      const error = trapped(event);
      if (error) this.trapped(error);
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

  /** Only a listener calls it, and closing removes the listeners first. */
  private trapped(error: Error): void {
    const stderr = this.stderr();
    this.fail(
      new EmbeddedError("EMBEDDED_RUNTIME", `embedded store panicked: ${stderr || error.message}`),
    );
  }

  /** A WASM thread died, by its own `error` or `messageerror`: the instance is ended. */
  crashed(): void {
    if (this.state.kind === "closed") return;
    const context = this.stderr();
    this.fail(
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `embedded store thread crashed${context ? `: ${context}` : ""}`,
      ),
    );
  }

  /**
   * The store changed: `step`, a commit's maintenance, is the budget in frames of the step it
   * asks for, or 0. A run of steps already under way takes the change in; otherwise one starts,
   * with that step or an idle wake.
   */
  changed(step = 0): void {
    if (this.pacing) {
      this.changedSince = true;
      return;
    }
    this.pacing = true;
    void this.pace(step);
  }

  close(): void {
    if (this.state.kind === "closed") return;
    this.state = { kind: "closed" };
    this.unwatch();
  }

  private fail(error: Error): void {
    this.worker.page?.frame(failed(error));
    this.close();
    this.abandon(error);
  }

  /**
   * Runs the steps the store's maintenance asks for, each its own store job and
   * `store.checkpoint` span, starting with `step` when a commit named one. Once a step names no
   * next, one idle wake asks whether the work left is worth another; a change during the run
   * asks once more before it ends. A failed step ends the run, and the next change starts one.
   */
  private async pace(step: number): Promise<void> {
    const { store, trace } = this.worker;
    try {
      let budget = step;
      for (;;) {
        if (this.state.kind === "closed") return;
        if (budget === 0) {
          this.changedSince = false;
          budget = await store.maintenance.wake("idle");
          if (budget === 0 && !this.changedSince) return;
          continue;
        }
        const frames = budget;
        const done = await trace.span("store.checkpoint", {}, async (live) => {
          const stepped = await store.maintenance.step(frames);
          live.set({ frames: stepped.frames, remaining: stepped.remaining });
          return stepped;
        });
        budget = done.next;
      }
    } catch (error) {
      trace.close(trace.open("store.maintenance", {}), error);
    } finally {
      this.pacing = false;
    }
  }
}
