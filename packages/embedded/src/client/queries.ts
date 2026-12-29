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
import { EMBEDDED_LOCAL_REFERENCE, Registration } from "../local/registration";
import type { FunctionReference } from "./functions";
import { functionName, pinned } from "./service";
import { Value as RuntimeValue } from "./value";
import { type Args, QueryWatch } from "./query-watch";
import type { StopOnUpdate } from "./watch";
import type { Transition } from "../lib/transition";
import type { Placed } from "../../../../docs/spec/patterns.yaml";
import type { Journal } from "../../../../docs/spec/queries/pagination.yaml";
import type { Mutated, Watched } from "../../../../docs/spec/runtime/client.yaml";
import type { Transition as TransitionLaw } from "../../../../docs/spec/queries/watches.yaml";
import type { Plain } from "../../../../docs/spec/mutations/optimistic.yaml";

/** {@link Watched} */
export interface QuerySource {
  subscribe(
    watch: QueryWatch,
    query: FunctionReference,
    args: Record<string, unknown>,
    publish: (value: unknown, error: unknown, transition: Transition | undefined) => void,
  ): Promise<StopOnUpdate>;
}

type QueryRef = ConvexReference<"query"> | FunctionReference_future<"query">;

/** {@link Plain} */
interface Update {
  readonly run: (store: OptimisticLocalStore) => void;
  lift: { kind: "laid" } | { kind: "due"; readonly transition: Transition };
}

/** {@link Watched} */
interface Result {
  readonly name: string;
  readonly args: Args;
  readonly value: unknown;
}

/** {@link Watched} */
export class Queries {
  private readonly entries = new Map<string, QueryWatch>();
  /** {@link Watched} */
  private readonly names = new Map<string, Map<string, QueryWatch>>();
  private readonly updates: Update[] = [];
  /** {@link Watched} */
  private overlay = new Map<string, Result>();
  /** {@link Watched} {@link TransitionLaw} */
  private readonly landing = new Map<Transition, Set<string>>();

  constructor(private readonly source: QuerySource) {}

  /** {@link Watched} */
  watch(query: FunctionReference, args: Args): Watch<unknown> {
    return new QueryHandle(this, pinned(query), RuntimeValue.object(args, 1, "freeze"));
  }

  /** {@link Watched} */
  listen(query: FunctionReference, args: Args, callback: () => void): () => void {
    const key = Queries.key(query, args);
    let entry = this.entries.get(key);
    if (entry === undefined) {
      entry = new QueryWatch(this.source, query, args, Queries.name(query), (transition) =>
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

  /** {@link Watched} */
  result(query: FunctionReference, args: Record<string, unknown>): unknown {
    const key = Queries.key(query, args);
    const laid = this.overlay.get(key);
    if (laid !== undefined) return laid.value;
    return this.entries.get(key)?.localQueryResult();
  }

  /** {@link Watched} {@link Mutated} {@link Plain} */
  apply(
    update: OptimisticUpdate<Record<string, Value>>,
    args: Record<string, Value>,
  ): (transition?: Transition) => void {
    const entry: Update = {
      run: (store) => update(store, args),
      lift: { kind: "laid" },
    };
    this.updates.push(entry);
    this.lay();
    return (transition) => this.lift(entry, transition);
  }

  /** {@link Plain} {@link TransitionLaw} */
  private lift(entry: Update, transition: Transition | undefined): void {
    if (entry.lift.kind === "due") return;
    if (transition === undefined) {
      const at = this.updates.indexOf(entry);
      if (at === -1) return;
      this.updates.splice(at, 1);
      return this.lay();
    }
    entry.lift = { kind: "due", transition };
    transition.stage(() => {
      const at = this.updates.indexOf(entry);
      if (at !== -1) this.updates.splice(at, 1);
    });
    this.reach(transition, []);
  }

  /** {@link Watched} {@link TransitionLaw} */
  private landed(key: string, transition: Transition | undefined): void {
    if (transition === undefined) {
      for (const keys of this.landing.values()) keys.delete(key);
      return this.tell([key]);
    }
    this.reach(transition, [key]);
  }

  /** {@link TransitionLaw} */
  private reach(transition: Transition, keys: readonly string[]): void {
    const reached = this.landing.get(transition);
    if (reached !== undefined) {
      for (const key of keys) reached.add(key);
      return;
    }
    const landing = new Set(keys);
    this.landing.set(transition, landing);
    transition.defer(() => {
      this.landing.delete(transition);
      this.tell(landing);
    });
  }

  private tell(keys: Iterable<string>): void {
    if (this.updates.length > 0 || this.overlay.size > 0) this.lay(keys);
    else for (const key of keys) this.entries.get(key)?.notify();
  }

  /** {@link Watched} */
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

  /** {@link Watched} */
  static key(query: FunctionReference, args: Record<string, unknown>): string {
    return JSON.stringify([Queries.name(query), RuntimeValue.json(args)]);
  }

  /** {@link Placed} */
  static name(query: FunctionReference): string {
    const local = Registration.decode(query);
    return local !== undefined && local[EMBEDDED_LOCAL_REFERENCE] === undefined
      ? ""
      : functionName(query);
  }
}

/** {@link Watched} */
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

  /** {@link Watched} */
  localQueryLogs(): string[] | undefined {
    return undefined;
  }

  /** {@link Watched} {@link Journal} */
  journal(): undefined {
    return undefined;
  }
}

/** {@link Watched} */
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
    const key = Queries.key(pinned(query), args ?? {});
    const set = this.set.get(key);
    return set === undefined ? this.entries.get(key)?.settled : set.value;
  }

  getAllQueries<Query extends QueryRef>(
    query: Query,
  ): { args: FunctionArgs<Query>; value: undefined | FunctionReturnType<Query> }[];
  getAllQueries(query: FunctionReference): { args: Args; value: unknown }[] {
    const name = functionName(query);
    const all = new Map<string, Result>();
    for (const [key, entry] of this.names.get(name) ?? []) {
      const value = entry.settled;
      if (value !== undefined) all.set(key, { name, args: entry.args, value });
    }
    for (const [key, result] of this.set) if (result.name === name) all.set(key, result);
    return [...all.values()].map(({ args, value }) => ({ args, value }));
  }

  setQuery(query: FunctionReference, args: Record<string, Value>, value: unknown): void {
    const target = pinned(query);
    const frozen = RuntimeValue.object(args, 1, "freeze");
    const key = Queries.key(target, frozen);
    this.set.set(key, { name: Queries.name(target), args: frozen, value });
  }
}
