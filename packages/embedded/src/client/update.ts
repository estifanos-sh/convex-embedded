import type { Watch } from "convex/react";

import { reportListenerError } from "../lib/error";

/** What `onUpdate` returns, as Convex's `ConvexClient`'s `Unsubscribe`. */
export type Unsubscribe<T> = {
  (): void;
  unsubscribe(): void;
  getCurrentValue(): T | undefined;
};

/**
 * One `onUpdate` listener of Convex's `ConvexClient` over a {@link Watch}: it hears every result
 * the watch lands, and a result already landed when it began, once, as Convex's does, when the
 * client is ready to read from. A query still loading is not heard.
 */
export class Update<Result> {
  private ran = false;
  private ended = false;
  private readonly stop: () => void;

  constructor(
    private readonly watch: Watch<Result>,
    ready: () => Promise<unknown>,
    private readonly callback: (result: Result) => unknown,
    private readonly onError: ((error: Error) => unknown) | undefined,
  ) {
    this.stop = watch.onUpdate(() => this.deliver());
    ready().then(
      () => {
        if (!this.ran) this.deliver();
      },
      () => undefined,
    );
  }

  get handle(): Unsubscribe<Result> {
    const unsubscribe = (): void => {
      if (this.ended) return;
      this.ended = true;
      this.stop();
    };
    return Object.assign(() => unsubscribe(), {
      unsubscribe,
      getCurrentValue: () => this.watch.localQueryResult(),
    });
  }

  private deliver(): void {
    if (this.ended) return;
    let result: Result | undefined;
    try {
      result = this.watch.localQueryResult();
    } catch (error) {
      if (!(error instanceof Error)) throw error;
      this.ran = true;
      if (this.onError === undefined) void Promise.reject(error);
      else this.call(() => this.onError?.(error));
      return;
    }
    if (result === undefined) return;
    this.ran = true;
    this.call(() => this.callback(result));
  }

  private call(run: () => unknown): void {
    try {
      run();
    } catch (error) {
      reportListenerError(error);
    }
  }
}
