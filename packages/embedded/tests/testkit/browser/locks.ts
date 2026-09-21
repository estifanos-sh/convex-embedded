import type { PageLockManager } from "../../../src/browser/ownership";

/** One signature serving both Web Locks request overloads, the way a test fakes them. */
export interface Locks {
  request<T>(
    name: string,
    options: { ifAvailable: true } | { signal: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T>;
}

export const locks = (fake: Locks): PageLockManager => fake as PageLockManager;
