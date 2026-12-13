import type { Value } from "convex/values";

import { reportListenerError } from "../lib/error";
import { Subscription } from "../lib/subscription";
import type { Transition } from "../lib/transition";
import type { FunctionReference } from "./functions";
import type { QuerySource } from "./queries";
import type { StopOnUpdate } from "./watch";
import type { Held } from "../../../../docs/spec/sync/pages.yaml";
import type { Detached, Watched } from "../../../../docs/spec/runtime/client.yaml";
import type { Transition as TransitionLaw } from "../../../../docs/spec/queries/watches.yaml";

export type Args = Record<string, Value | undefined>;

type WatchState =
  | { kind: "idle" }
  | { kind: "subscribed"; subscription: Promise<StopOnUpdate> }
  | { kind: "detached" };

// docs/engineering/shape.yaml, Machines
/** {@link Watched} */
export class QueryWatch {
  private value: unknown;
  private error: unknown;
  private readonly callbacks = new Set<() => void>();
  private state: WatchState = { kind: "idle" };
  private generation = 0;
  private direct = 0;

  constructor(
    private readonly source: QuerySource,
    private readonly query: FunctionReference,
    readonly args: Args,
    readonly name: string,
    private readonly landed: (transition: Transition | undefined) => void,
  ) {}

  get idle(): boolean {
    return this.callbacks.size === 0;
  }

  /** {@link Watched} */
  get settled(): unknown {
    return this.error === undefined ? this.value : undefined;
  }

  onUpdate(callback: () => void): () => void {
    if (this.state.kind === "idle") this.state = { kind: "subscribed", subscription: this.open() };
    this.callbacks.add(callback);
    return new Subscription(() => {
      this.callbacks.delete(callback);
      if (this.callbacks.size === 0) this.stop();
    }).stop;
  }

  /** docs/spec/queries/pagination.yaml, Thrown */
  localQueryResult(): unknown {
    if (this.error !== undefined) throw this.error;
    return this.value;
  }

  /** {@link Detached} */
  async detach(): Promise<void> {
    if (this.state.kind !== "subscribed") return;
    const { subscription } = this.state;
    this.state = { kind: "detached" };
    this.generation += 1;
    await subscription.then((stop) => stop()).catch(() => undefined);
  }

  /** {@link Detached} */
  attach(): void {
    if (this.state.kind !== "detached") return;
    this.state = { kind: "idle" };
    this.value = undefined;
    this.error = undefined;
    if (this.callbacks.size === 0) return;
    this.state = { kind: "subscribed", subscription: this.open() };
  }

  // docs/spec/runtime/client.yaml, Detached
  private open(): Promise<StopOnUpdate> {
    const generation = ++this.generation;
    const publish = (value: unknown, error: unknown, transition: Transition | undefined) => {
      if (generation === this.generation) this.publish(value, error, transition);
    };
    return this.source.subscribe(this, this.query, this.args, publish).catch((error: unknown) => {
      publish(undefined, error, undefined);
      return () => undefined;
    });
  }

  /** {@link Detached} {@link Held} */
  end(): void {
    if (this.state.kind === "subscribed") this.state = { kind: "idle" };
    this.generation += 1;
    this.callbacks.clear();
  }

  /** {@link Detached} */
  stop(): void {
    const { state } = this;
    if (state.kind === "subscribed") this.state = { kind: "idle" };
    this.generation += 1;
    this.callbacks.clear();
    if (state.kind === "subscribed") void state.subscription.then((stop) => stop());
  }

  /** {@link Watched} {@link TransitionLaw} */
  private publish(value: unknown, error: unknown, transition: Transition | undefined): void {
    if (this.state.kind !== "subscribed") return;
    if (transition === undefined) {
      this.direct += 1;
      this.value = value;
      this.error = error;
      return this.landed(undefined);
    }
    const { generation, direct } = this;
    transition.stage(() => {
      if (generation !== this.generation || direct !== this.direct) return;
      this.value = value;
      this.error = error;
    });
    this.landed(transition);
  }

  notify(): void {
    for (const callback of Array.from(this.callbacks)) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
    }
  }
}
