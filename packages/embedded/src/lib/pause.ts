/**
 * Named rendezvous points for deterministic interleaving tests.
 *
 * @remarks
 * A race that reproduces once in a thousand stress runs is not a test. A hold turns it into an
 * interleaving the test chooses: production code runs until it reaches a named point and stops
 * there, the test does its concurrent work while that code is frozen, and then releases it — with
 * an injected failure if the point is one that must survive one.
 *
 * Nothing here is stripped from a production build; the call sites ship. What it costs when no
 * test is holding is one `Map` size read and a branch. {@link pause} deliberately returns
 * `undefined` rather than a resolved promise so a caller can skip the `await` entirely: awaiting a
 * no-op still costs a microtask, which would perturb the orderings this exists to pin down.
 *
 * @internal
 */

interface Arrival {
  release: (fault?: Error) => void;
}

interface Hold {
  /** Arrived and not yet handed to a guard. */
  arrived: Arrival[];
  /**
   * Every arrival that has not been released, whether or not a guard holds it. `arrived` alone is
   * not enough: `waitForBlocked` takes an arrival out of that queue, so a hold released while a
   * guard was outstanding would strand its caller forever.
   */
  outstanding: Set<Arrival>;
  waiting: Array<(guard: PauseGuard | undefined) => void>;
  closed: boolean;
}

/** Control over one arrival at a held label. @internal */
export interface PauseGuard {
  /** Makes the held call reject instead of proceeding. Apply before {@link PauseGuard.unpause}. */
  injectError(error: Error): void;
  /** Lets the held call continue. Safe to call more than once. */
  unpause(): void;
}

/** A label this test is holding. @internal */
export interface HoldGuard {
  /**
   * Resolves once production code reaches the label, or `undefined` if the hold was released
   * first — which is how a caller distinguishes "the code never got there" from "it is waiting".
   */
  waitForBlocked(): Promise<PauseGuard | undefined>;
  /** Stops holding and frees anything already blocked. Always run this in a `finally`. */
  release(): void;
}

const holds = new Map<string, Hold>();

function createGuard(arrival: Arrival): PauseGuard {
  let fault: Error | undefined;
  let released = false;
  return {
    injectError(error) {
      fault = error;
    },
    unpause() {
      if (released) return;
      released = true;
      arrival.release(fault);
    },
  };
}

/**
 * Starts holding `label`.
 *
 * @throws when the label is already held — two tests sharing one label would each release the
 * other's arrivals, which reads as a flake rather than as the collision it is.
 * @internal
 */
export function hold(label: string): HoldGuard {
  if (holds.has(label)) throw new Error(`Already holding ${label}`);
  const state: Hold = { arrived: [], outstanding: new Set(), waiting: [], closed: false };
  holds.set(label, state);
  return {
    async waitForBlocked() {
      if (state.closed) return undefined;
      const arrival = state.arrived.shift();
      if (arrival !== undefined) return createGuard(arrival);
      return new Promise<PauseGuard | undefined>((resolve) => state.waiting.push(resolve));
    },
    release() {
      if (state.closed) return;
      state.closed = true;
      holds.delete(label);
      // Snapshot first: each release removes itself from the set it is being read from.
      const stranded = [...state.outstanding];
      state.outstanding.clear();
      for (const arrival of stranded) arrival.release();
      state.arrived.length = 0;
      for (const waiter of state.waiting) waiter(undefined);
      state.waiting.length = 0;
    },
  };
}

/**
 * Blocks at `label` when a test is holding it, otherwise returns `undefined`.
 *
 * Call it as `const gate = pause("label"); if (gate) await gate;` so the production path takes no
 * microtask.
 *
 * @internal
 */
export function pause(label: string): Promise<void> | undefined {
  if (holds.size === 0) return undefined;
  const state = holds.get(label);
  if (state === undefined || state.closed) return undefined;
  return new Promise<void>((resolve, reject) => {
    let settled = false;
    const arrival: Arrival = {
      release: (fault) => {
        // A release can reach one arrival twice — unpause() and then the hold's own cleanup.
        if (settled) return;
        settled = true;
        state.outstanding.delete(arrival);
        if (fault === undefined) resolve();
        else reject(fault);
      },
    };
    state.outstanding.add(arrival);
    const waiter = state.waiting.shift();
    if (waiter !== undefined) waiter(createGuard(arrival));
    else state.arrived.push(arrival);
  });
}
