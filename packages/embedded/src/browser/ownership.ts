import { deferred } from "../lib/promise";
import { Signal } from "../lib/signal";
import { storageOwnerLockName } from "./coordinator/protocol";
import type { RuntimeIdentity } from "./protocol";

export interface PageLockManager {
  request<T>(
    name: string,
    options: { ifAvailable: true },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T>;
  request<T>(
    name: string,
    options: { signal: AbortSignal },
    callback: (lock: object) => T | Promise<T>,
  ): Promise<T>;
}

declare const navigator: { locks?: PageLockManager } | undefined;

export type OwnershipState = "idle" | "held" | "follower" | "released";

/**
 * The page's claim on its storage-owner lock. The first answer opens the worker as owner or
 * follower; a follower keeps a request queued and holds the lock once it arrives, until `close`.
 */
export class Ownership {
  readonly state = new Signal<OwnershipState>("idle");
  /** Whether the page owned storage when it first asked. */
  readonly initial: Promise<boolean>;
  /** What ended the claim, when it was not `close`. */
  error: unknown;
  private readonly answer = deferred<boolean>();
  private readonly queued = new AbortController();
  private release: (() => void) | undefined;

  constructor(
    identity: RuntimeIdentity,
    locks: PageLockManager | undefined = typeof navigator === "undefined"
      ? undefined
      : navigator.locks,
  ) {
    this.initial = this.answer.promise;
    if (!locks) {
      this.fail(new Error("ConvexEmbeddedClient browser runtime requires Web Locks support."));
      return;
    }
    const name = storageOwnerLockName(identity);
    void locks
      .request(name, { ifAvailable: true }, async (lock) => {
        if (lock === null) return this.follow();
        await this.hold();
      })
      .then(() => {
        if (this.state.get() !== "follower") return;
        void locks
          .request(name, { signal: this.queued.signal }, () => this.hold())
          .catch((error) => this.fail(error));
      })
      .catch((error) => this.fail(error));
  }

  close(error?: unknown): void {
    if (this.state.get() === "released") return;
    this.answer.reject(
      error ?? new Error("ConvexEmbeddedClient browser storage ownership closed."),
    );
    this.state.write("released");
    this.queued.abort();
    this.release?.();
  }

  private follow(): void {
    if (this.state.get() === "released") return;
    this.answer.resolve(false);
    this.state.write("follower");
  }

  private async hold(): Promise<void> {
    if (this.state.get() === "released") return;
    const held = new Promise<void>((resolve) => {
      this.release = resolve;
    });
    this.answer.resolve(true);
    this.state.write("held");
    await held;
    this.release = undefined;
  }

  private fail(error: unknown): void {
    if (this.state.get() === "released") return;
    this.error = error;
    this.answer.reject(error);
    this.state.write("released");
  }
}
