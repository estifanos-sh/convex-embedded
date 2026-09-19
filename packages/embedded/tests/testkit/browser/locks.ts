import type { createBrowserStorageOwnership } from "../../../src/browser/client";

type PageLocks = NonNullable<Parameters<typeof createBrowserStorageOwnership>[1]>;

/** One signature serving both Web Locks request overloads, the way a test fakes them. */
export interface Locks {
  request<T>(
    name: string,
    options: { ifAvailable: true } | { signal: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T>;
}

export const locks = (fake: Locks): PageLocks => fake as PageLocks;
