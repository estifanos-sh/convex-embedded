import type { Watch } from "convex/react";

import { reportListenerError } from "../lib/error";
import type { Watched } from "../../../../docs/spec/runtime/client.yaml";

/** {@link Watched} */
export type Unsubscribe<T> = {
  (): void;
  unsubscribe(): void;
  getCurrentValue(): T | undefined;
};

/** {@link Watched} */
export class Update<Result> {
  private state: { kind: "unheard" } | { kind: "heard" } | { kind: "ended" } = { kind: "unheard" };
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
        if (this.state.kind === "unheard") this.deliver();
      },
      () => undefined,
    );
  }

  get handle(): Unsubscribe<Result> {
    const unsubscribe = (): void => {
      if (this.state.kind === "ended") return;
      this.state = { kind: "ended" };
      this.stop();
    };
    return Object.assign(() => unsubscribe(), {
      unsubscribe,
      getCurrentValue: () => this.watch.localQueryResult(),
    });
  }

  private deliver(): void {
    if (this.state.kind === "ended") return;
    let result: Result | undefined;
    try {
      result = this.watch.localQueryResult();
    } catch (error) {
      if (!(error instanceof Error)) throw error;
      this.state = { kind: "heard" };
      if (this.onError === undefined) void Promise.reject(error);
      else this.call(() => this.onError?.(error));
      return;
    }
    if (result === undefined) return;
    this.state = { kind: "heard" };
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
