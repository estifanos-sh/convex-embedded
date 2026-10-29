import type { OptimisticLocalStore, OptimisticUpdate } from "convex/browser";
import type { Watch } from "convex/react";
import type {
  FunctionArgs,
  FunctionReference as ConvexReference,
  FunctionReference_future,
  FunctionReturnType,
  OptionalRestArgs,
} from "convex/server";
import type { Value } from "convex/values";

import { reportListenerError } from "../lib/error";
import type { FunctionReference } from "./functions";
import { functionName } from "./service";
import { Value as RuntimeValue } from "./value";
import type { StopOnUpdate } from "./watch";
import type { Transition } from "../lib/transition";
import type { Journal } from "../../../../docs/spec/queries/pagination.yaml";
import type { Held } from "../../../../docs/spec/sync/pages.yaml";
import type { Transition as TransitionLaw } from "../../../../docs/spec/queries/watches.yaml";

/** What subscribes a query on the client's runner or its hosted session. */
export interface QuerySource {
  subscribe(
    watch: QueryWatch,
    query: FunctionReference,
    args: Record<string, unknown>,
    publish: (value: unknown, error: unknown, transition: Transition | undefined) => void,
  ): Promise<StopOnUpdate>;
}

type Args = Record<string, Value | undefined>;
type QueryRef = ConvexReference<"query"> | FunctionReference_future<"query">;

/** A query's result as an optimistic update reads and writes it; `undefined` reads as loading. */
interface Result {
  readonly name: string;
  readonly args: Args;
  readonly value: unknown;
}

/**
 * The client's queries by name and arguments, as Convex's client keeps its query set
 * (convex-js `browser/sync/local_state.ts`, `optimistic_updates_impl.ts`): one subscription per
 * query however many watches listen, its latest result readable by any watch of the same query
 * while one listens, and the optimistic updates of the mutations still in flight laid over the
 * results, run again in order whenever a result lands. An update reads the results it asks for
 * and nothing else: an answer costs what the updates touch, however many queries are watched.
 */
export class Queries {
  private readonly entries = new Map<string, QueryWatch>();
  /** The same watches under their function's name, which `getAllQueries` reads. */
  private readonly names = new Map<string, Map<string, QueryWatch>>();
  private readonly updates: Array<{ id: number; run: (store: OptimisticLocalStore) => void }> = [];
  /** The results the updates set, by key: what each watch reads instead of its own. */
  private overlay = new Map<string, Result>();
  /** The queries each transition still landing reached, told together at its end. */
  private readonly landing = new Map<Transition, Set<string>>();
  private nextUpdate = 0;

  constructor(private readonly source: QuerySource) {}

  /** A stateless watch of `query` at `args`: what it reads is the query set's. */
  watch(query: FunctionReference, args: Args): Watch<unknown> {
    return new QueryHandle(this, query, RuntimeValue.object(args, 1, "freeze"));
  }

  /** Adds `callback` to the query's listeners, subscribing it first if none listened. */
  listen(query: FunctionReference, args: Args, callback: () => void): () => void {
    const key = Queries.key(query, args);
    let entry = this.entries.get(key);
    if (entry === undefined) {
      entry = new QueryWatch(this.source, query, args, (transition) =>
        this.landed(key, transition),
      );
      this.entries.set(key, entry);
      let named = this.names.get(entry.name);
      if (named === undefined) {
        named = new Map();
        this.names.set(entry.name, named);
      }
      named.set(key, entry);
    }
    const stop = entry.onUpdate(callback);
    const listened = entry;
    return () => {
      stop();
      if (listened.idle && this.entries.get(key) === listened) {
        this.entries.delete(key);
        const named = this.names.get(listened.name);
        named?.delete(key);
        if (named?.size === 0) this.names.delete(listened.name);
      }
    };
  }

  /** The query's result with the updates in flight laid over it; it throws the query's error. */
  result(query: FunctionReference, args: Record<string, unknown>): unknown {
    const key = Queries.key(query, args);
    const laid = this.overlay.get(key);
    if (laid !== undefined) return laid.value;
    return this.entries.get(key)?.localQueryResult();
  }

  /**
   * Lays `update` over the results until the returned function takes it off, as Convex's client
   * does for a mutation until its result reaches the queries.
   */
  apply(update: OptimisticUpdate<Record<string, Value>>, args: Record<string, Value>): () => void {
    const id = ++this.nextUpdate;
    this.updates.push({ id, run: (store) => update(store, args) });
    this.lay();
    return () => {
      const at = this.updates.findIndex((entry) => entry.id === id);
      if (at === -1) return;
      this.updates.splice(at, 1);
      this.lay();
    };
  }

  /**
   * Tells the listeners of the query `key` names that its result landed: at once without a
   * transition, else at its end with every other query it reached, the updates run once for all.
   * A result with no transition, the store's end, supersedes what a transition still landing
   * staged for the query, whose end then tells it nothing more.
   */
  private landed(key: string, transition: Transition | undefined): void {
    if (transition === undefined) {
      for (const keys of this.landing.values()) keys.delete(key);
      return this.tell([key]);
    }
    const reached = this.landing.get(transition);
    if (reached !== undefined) {
      reached.add(key);
      return;
    }
    const keys = new Set([key]);
    this.landing.set(transition, keys);
    transition.defer(() => {
      this.landing.delete(transition);
      this.tell(keys);
    });
  }

  private tell(keys: Iterable<string>): void {
    if (this.updates.length > 0) this.lay(keys);
    else for (const key of keys) this.entries.get(key)?.notify();
  }

  /**
   * Runs every update in order over the results as they landed and notifies each query whose
   * overlaid result moved, and those `landed` names, whose own results did.
   */
  private lay(landed: Iterable<string> = []): void {
    const set = new Map<string, Result>();
    const store = new LocalStore(this.entries, this.names, set);
    for (const { run } of this.updates) {
      try {
        run(store);
      } catch (error) {
        reportListenerError(error);
      }
    }
    const before = this.overlay;
    this.overlay = set;
    const moved = new Set<string>(landed);
    for (const [key, result] of set) {
      if (before.get(key)?.value !== result.value) moved.add(key);
    }
    for (const key of before.keys()) if (!set.has(key)) moved.add(key);
    for (const key of moved) this.entries.get(key)?.notify();
  }

  /** Convex's query token: the function's name and its arguments' Convex JSON. */
  static key(query: FunctionReference, args: Record<string, unknown>): string {
    return JSON.stringify([Queries.name(query), RuntimeValue.json(args)]);
  }

  /** The name a query is subscribed under; a device-only one not yet registered has none. */
  static name(query: FunctionReference): string {
    try {
      return functionName(query);
    } catch {
      return "";
    }
  }
}

/** Convex's `Watch`: it holds nothing, and reads and listens through the query set. */
class QueryHandle implements Watch<unknown> {
  constructor(
    private readonly queries: Queries,
    private readonly query: FunctionReference,
    private readonly args: Args,
  ) {}

  onUpdate(callback: () => void): () => void {
    return this.queries.listen(this.query, this.args, callback);
  }

  localQueryResult(): unknown {
    return this.queries.result(this.query, this.args);
  }

  /** The device keeps no log lines of a query's run, so none are read back. */
  localQueryLogs(): string[] | undefined {
    return undefined;
  }

  /**
   * The device keeps no query journal: a page watch's end is pinned by the core for as long as
   * its query is subscribed ({@link Journal}), which is what Convex's journal carries.
   */
  journal(): undefined {
    return undefined;
  }
}

/** Convex's `OptimisticLocalStore` over the results as they landed and the ones updates set. */
class LocalStore implements OptimisticLocalStore {
  constructor(
    private readonly entries: ReadonlyMap<string, QueryWatch>,
    private readonly names: ReadonlyMap<string, ReadonlyMap<string, QueryWatch>>,
    private readonly set: Map<string, Result>,
  ) {}

  getQuery<Query extends QueryRef>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): undefined | FunctionReturnType<Query>;
  getQuery(query: FunctionReference, args?: Record<string, Value>): unknown {
    const key = Queries.key(query, args ?? {});
    const set = this.set.get(key);
    return set === undefined ? this.entries.get(key)?.settled : set.value;
  }

  getAllQueries<Query extends QueryRef>(
    query: Query,
  ): { args: FunctionArgs<Query>; value: undefined | FunctionReturnType<Query> }[];
  getAllQueries(query: FunctionReference): { args: Args; value: unknown }[] {
    const name = Queries.name(query);
    const all = new Map<string, Result>();
    for (const [key, entry] of this.names.get(name) ?? []) {
      const value = entry.settled;
      if (value !== undefined) all.set(key, { name, args: entry.args, value });
    }
    for (const [key, result] of this.set) if (result.name === name) all.set(key, result);
    return [...all.values()].map(({ args, value }) => ({ args, value }));
  }

  setQuery(query: FunctionReference, args: Record<string, Value>, value: unknown): void {
    const frozen = RuntimeValue.object(args, 1, "freeze");
    const key = Queries.key(query, frozen);
    this.set.set(key, { name: Queries.name(query), args: frozen, value });
  }
}

/**
 * One query's subscription on the runner or the hosted session while anyone listens, and the
 * latest value or error it delivered.
 */
export class QueryWatch {
  private value: unknown;
  private error: unknown;
  private readonly callbacks = new Set<() => void>();
  private subscription: Promise<StopOnUpdate> | undefined;
  private detached = false;
  private generation = 0;
  private direct = 0;
  readonly name: string;

  constructor(
    private readonly source: QuerySource,
    private readonly query: FunctionReference,
    readonly args: Args,
    private readonly landed: (transition: Transition | undefined) => void,
  ) {
    this.name = Queries.name(query);
  }

  get idle(): boolean {
    return this.callbacks.size === 0;
  }

  /** The value it last delivered, which an optimistic update reads; an error reads as loading. */
  get settled(): unknown {
    return this.error === undefined ? this.value : undefined;
  }

  onUpdate(callback: () => void): () => void {
    if (!this.detached) this.subscription ??= this.open();
    this.callbacks.add(callback);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.callbacks.delete(callback);
      if (this.callbacks.size === 0) this.stop();
    };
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
    const previous = this.subscription;
    if (previous === undefined) return;
    this.subscription = undefined;
    this.detached = true;
    this.generation += 1;
    await previous.then((stop) => stop()).catch(() => undefined);
  }

  /**
   * Subscribes a detached watch on the client's current runner. It reads as loading until that
   * runner answers: what the runner it left delivered, an error among it, is never handed out.
   */
  attach(): void {
    if (!this.detached) return;
    this.detached = false;
    this.value = undefined;
    this.error = undefined;
    if (this.callbacks.size === 0) return;
    this.subscription = this.open();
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
    this.subscription = undefined;
    this.generation += 1;
    this.callbacks.clear();
  }

  /** Ends the subscription; a value that lands afterwards is not delivered. */
  stop(): void {
    const { subscription } = this;
    this.subscription = undefined;
    this.generation += 1;
    this.callbacks.clear();
    void subscription?.then((stop) => stop());
  }

  /**
   * Lands the result in the query set at its transition's end, where every query the transition
   * reached takes its own before any listener hears ({@link TransitionLaw}): until then a read
   * answers the result before it, though a later transition's answer arrived meanwhile. A result
   * handed with no transition, the store's end, supersedes what is still staged.
   */
  private publish(value: unknown, error: unknown, transition: Transition | undefined): void {
    if (this.subscription === undefined) return;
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
