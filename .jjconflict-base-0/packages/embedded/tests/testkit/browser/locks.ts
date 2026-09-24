import type { PageLockManager } from "../../../src/browser/proxy";

/**
 * The page's lock manager over a test's fake: the fake answers the storage-owner claim, while a
 * worker's own lock stays held — as a live worker holds it — until the test says the worker died.
 */
export class PageLocks implements PageLockManager {
  private readonly parked = new Map<string, () => void>();

  constructor(private readonly fake: PageLockManager) {}

  request<T>(
    name: string,
    options: { ifAvailable: true } | { signal: AbortSignal },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T> {
    if (!name.includes(":worker:")) return this.fake.request(name, options, callback);
    return new Promise<T>((resolve, reject) => {
      this.parked.set(name, () => {
        this.parked.delete(name);
        Promise.resolve(callback({})).then(resolve, reject);
      });
      if ("signal" in options) {
        options.signal.addEventListener("abort", () => {
          this.parked.delete(name);
          reject(new Error("aborted"));
        });
      }
    });
  }

  /** Every worker lock a page waits on is granted: the workers holding them are gone. */
  died(): void {
    for (const grant of [...this.parked.values()]) grant();
  }
}

export const locks = (fake: PageLockManager): PageLocks => new PageLocks(fake);
