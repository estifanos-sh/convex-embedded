interface Arrival {
  release: (fault?: Error) => void;
}

interface Hold {
  arrived: Arrival[];
  outstanding: Set<Arrival>;
  waiting: Array<(guard: PauseGuard | undefined) => void>;
  closed: boolean;
}

export interface PauseGuard {
  injectError(error: Error): void;
  unpause(): void;
}

export interface HoldGuard {
  waitForBlocked(): Promise<PauseGuard | undefined>;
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
      const stranded = [...state.outstanding];
      state.outstanding.clear();
      for (const arrival of stranded) arrival.release();
      state.arrived.length = 0;
      for (const waiter of state.waiting) waiter(undefined);
      state.waiting.length = 0;
    },
  };
}

export function pause(label: string): Promise<void> | undefined {
  if (holds.size === 0) return undefined;
  const state = holds.get(label);
  if (state === undefined || state.closed) return undefined;
  return new Promise<void>((resolve, reject) => {
    let settled = false;
    const arrival: Arrival = {
      release: (fault) => {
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
