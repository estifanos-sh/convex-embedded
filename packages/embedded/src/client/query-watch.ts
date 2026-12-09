import type { Value } from "convex/values";

import { reportListenerError } from "../lib/error";
import { Subscription } from "../lib/subscription";
import type { Transition } from "../lib/transition";
import type { FunctionReference } from "./functions";
import type { QuerySource } from "./queries";
import type { StopOnUpdate } from "./watch";
import type { Held } from "../../../../docs/spec/sync/pages.yaml";
import type { Transition as TransitionLaw } from "../../../../docs/spec/queries/watches.yaml";

export type Args = Record<string, Value | undefined>;

type WatchState =
  | { kind: "idle" }
  | { kind: "subscribed"; subscription: Promise<StopOnUpdate> }
  | { kind: "detached" };

/**
 * One query's subscription on the runner or the hosted session while anyone listens, and the
 * latest value or error it delivered.
 */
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

  /** The value it last delivered, which an optimistic update reads; an error reads as loading. */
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

  localQueryResult(): unknown {
    if (this.error !== undefined) throw this.error;
    return this.value;
  }

  /**
   * Takes the subscription off the runner that is about to close, keeping its listeners. Nothing
   * is delivered until `attach` subscribes it on the runner the client reopened.
   */
  async detach(): Promise<void> {
    if (this.state.kind !== "subscribed") return;
    const { subscription } = this.state;
    this.state = { kind: "detached" };
    this.generation += 1;
    await subscription.then((stop) => stop()).catch(() => undefined);
  }

  /**
   * Subscribes a detached watch on the client's current runner. It reads as loading until that
   * runner answers: what the runner it left delivered, an error among it, is never handed out.
   */
  attach(): void {
    if (this.state.kind !== "detached") return;
    this.state = { kind: "idle" };
    this.value = undefined;
    this.error = undefined;
    if (this.callbacks.size === 0) return;
    this.state = { kind: "subscribed", subscription: this.open() };
  }

  // Each subscription publishes under its own generation, so a runner that is closing cannot
  // deliver a late result into the subscription that replaced it.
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

  /**
   * Ends delivery as the client closes, leaving the subscription to the runner's close, which ends
   * it with the store: an unsubscribe would reach the core first as the app dropping the query,
   * and release its pages ({@link Held}).
   */
  end(): void {
    if (this.state.kind === "subscribed") this.state = { kind: "idle" };
    this.generation += 1;
    this.callbacks.clear();
  }

  /** Ends the subscription; a value that lands afterwards is not delivered. */
  stop(): void {
    const { state } = this;
    if (state.kind === "subscribed") this.state = { kind: "idle" };
    this.generation += 1;
    this.callbacks.clear();
    if (state.kind === "subscribed") void state.subscription.then((stop) => stop());
  }

  /**
   * Lands the result in the query set at its transition's end, where every query the transition
   * reached takes its own before any listener hears ({@link TransitionLaw}): until then a read
   * answers the result before it, though a later transition's answer arrived meanwhile. A result
   * handed with no transition, the store's end, supersedes what is still staged.
   */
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
