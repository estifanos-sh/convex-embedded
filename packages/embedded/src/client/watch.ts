import { Value } from "./value";
import { Signal } from "../lib/signal";
import { callSafely } from "../lib/error";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, Stop } from "./core";
import type { RunOptions } from "./runner";
import { Answers } from "./answers";
import type { Decoded } from "./decoded";
import type { CallRequest } from "../storage/call";
import type { Released, WatchHandler } from "../storage/types";
import type { FunctionReference } from "./functions";
import { Functions } from "./described";
import { Patch, type WatchPatch } from "./patch";
import type {
  Fan,
  Publish,
  Shared,
  Transition as TransitionLaw,
  Unheld,
  Urls,
} from "../../../../docs/spec/queries/watches.yaml";
import type { Delivered, Patched } from "../../../../docs/spec/runtime/client.yaml";
import type { Transition } from "../lib/transition";

/** {@link TransitionLaw} */
export interface WatchUpdateInfo {
  patch?: undefined;
  transition?: Transition;
}
/** {@link Patched} {@link Shared} */
export interface PatchedUpdateInfo {
  patch: WatchPatch;
  transition?: Transition;
}
/** {@link Patched} */
export type OnUpdateCallback = (value: unknown, info: WatchUpdateInfo | PatchedUpdateInfo) => void;
export type OnUpdateErrorCallback = (
  error: unknown,
  info?: WatchUpdateInfo | PatchedUpdateInfo,
) => void;
export type StopOnUpdate = Stop;

type Shown =
  | { kind: "value"; value: unknown }
  | { kind: "unloaded" }
  | { kind: "error"; error: unknown }
  | { kind: "unlanded" };

/** {@link Patched} {@link Shared} */
type Base =
  | { kind: "owned"; owned: WeakSet<object> }
  | { kind: "shared" }
  | { kind: "landed"; owned: WeakSet<object> }
  | { kind: "spent" };

/** {@link Delivered} {@link Urls} */
class Publication {
  private undelivered: number;

  constructor(
    public shown: Shown,
    readonly patch: WatchPatch | undefined,
    readonly transition: Transition | undefined,
    recipients: number,
    public held?: { value: unknown },
    public base: Base = { kind: "shared" },
    /** {@link Patched} */
    private readonly forwarded = false,
  ) {
    this.undelivered = recipients;
  }

  /** {@link Patched} */
  get handed(): boolean {
    return this.undelivered === 0;
  }

  /** {@link Patched} */
  delivered(kept: boolean): void {
    this.undelivered -= 1;
    if (kept && this.base.kind === "owned") this.base = { kind: "shared" };
    if (kept && this.base.kind === "landed") this.base = { kind: "spent" };
    if (this.forwarded && this.handed && this.shown.kind === "value")
      this.shown = { kind: "value", value: undefined };
  }

  /** {@link Patched} */
  land(): boolean {
    switch (this.base.kind) {
      case "owned":
        this.base = { kind: "landed", owned: this.base.owned };
        return true;
      case "shared":
        this.base = { kind: "spent" };
        return true;
      case "landed":
      case "spent":
        return false;
    }
  }

  /** {@link Patched} */
  take(): WeakSet<object> {
    const owned =
      this.handed && this.base.kind === "landed" ? this.base.owned : new WeakSet<object>();
    this.base = { kind: "spent" };
    return owned;
  }
}

/** {@link Patched} {@link Unheld} */
type Hold = { kind: "empty" } | { kind: "value" } | { kind: "unheld" } | { kind: "closed" };

/** {@link Delivered} */
class Subscriber implements WatchHandler {
  id: number | undefined;
  hold: Hold = { kind: "empty" };
  last: Publication | Promise<Publication> | undefined;

  constructor(
    private readonly watch: Watch,
    readonly callback: OnUpdateCallback,
    readonly onError: OnUpdateErrorCallback | undefined,
    /** {@link Patched} */
    readonly patched: boolean,
  ) {}

  publish(released: Released): Promise<void> | undefined {
    return this.watch.publish(this, released);
  }

  end(error: Error): void {
    void this.watch.hand(this, new Publication({ kind: "error", error }, undefined, undefined, 1));
  }
}

/** {@link Delivered} {@link Fan} */
export class Watch {
  /** {@link Delivered} */
  readonly changes = new Signal<Commit>({ change: new Change(), source: "local" });
  private subscribers = 0;
  /** {@link Delivered} */
  private current:
    | {
        released: Released;
        publication: Publication | Promise<Publication>;
        blind: boolean;
        handed: number;
      }
    | undefined;
  /** {@link Delivered} */
  private queue: Promise<void> | undefined;

  constructor(
    private readonly core: Core,
    private readonly answers: Answers,
    private readonly request: (
      ref: FunctionReference,
      args: Record<string, unknown>,
      options: RunOptions,
    ) => CallRequest,
  ) {}

  open(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options: RunOptions = {},
  ): Stop {
    const subscriber = new Subscriber(this, callback, onError, options.patched === true);
    const id = this.core.store.watch.open(
      subscriber,
      options.provider ?? 0,
      this.request(ref, Value.object(args, 1), options),
      options.hosted ??
        (this.core.remoteEnabled &&
          this.core.functions.placement(Functions.address(ref)) !== "local"),
    );
    subscriber.id = id;
    this.subscribers += 1;
    return () => {
      if (subscriber.hold.kind === "closed") return;
      subscriber.hold = { kind: "closed" };
      this.subscribers -= 1;
      this.core.store.watch.close(id);
    };
  }

  /** {@link Delivered} */
  invalidate(change: Change, source: CommitSource = "local"): void {
    if (change.empty) return;
    this.changes.write({ change, source });
    if (this.subscribers === 0) return;
    void this.core.store.watch.commit(change.wire()).catch(() => undefined);
  }

  /** {@link Delivered} {@link Publish} */
  publish(subscriber: Subscriber, released: Released): Promise<void> | undefined {
    const publication = this.decoded(released, subscriber.last);
    subscriber.last = publication;
    return this.hand(subscriber, publication, released.owed);
  }

  /** {@link Delivered} {@link Urls} */
  hand(
    subscriber: Subscriber,
    publication: Publication | Promise<Publication>,
    owed?: number,
  ): Promise<void> | undefined {
    if (!(publication instanceof Promise) && this.queue === undefined) {
      this.deliver(subscriber, publication, owed);
      return undefined;
    }
    const queued = (this.queue ?? Promise.resolve()).then(async () => {
      this.deliver(subscriber, await publication, owed);
    });
    this.queue = queued;
    void queued.then(() => {
      if (this.queue === queued) this.queue = undefined;
    });
    return queued;
  }

  /** {@link Delivered} {@link Shared} {@link Unheld} */
  private decoded(
    released: Released,
    base: Publication | Promise<Publication> | undefined,
  ): Publication | Promise<Publication> {
    const blind =
      !released.patched &&
      released.edits !== undefined &&
      !(base instanceof Promise) &&
      base?.held === undefined;
    const current = this.current?.released === released ? this.current : undefined;
    if (current !== undefined && (blind || !current.blind)) {
      current.handed += 1;
      return current.publication;
    }
    const handed = current?.handed ?? 0;
    const recipients = released.recipients - handed;
    const publication =
      released.edits !== undefined && base instanceof Promise
        ? base.then((held) => this.decode(released, held, recipients))
        : this.decode(released, base instanceof Promise ? undefined : base, recipients);
    this.current = { released, publication, blind, handed: handed + 1 };
    return publication;
  }

  /** {@link Patched} {@link Shared} */
  private decode(
    { answer, edits, patched, puts, transition }: Released,
    base: Publication | undefined,
    recipients: number,
  ): Publication | Promise<Publication> {
    const failed = (error: unknown) =>
      new Publication(
        edits === undefined ? { kind: "error", error } : { kind: "unlanded" },
        undefined,
        transition,
        recipients,
      );
    const held = base?.held;
    let decoded: Decoded;
    let patch: WatchPatch | undefined;
    try {
      if (edits !== undefined) {
        if (held === undefined && !patched) return failed(undefined);
        ({ decoded, patch } = this.answers.edited(edits, puts));
      } else if (answer === undefined)
        return new Publication({ kind: "unloaded" }, undefined, transition, recipients);
      else decoded = this.answers.plain(answer);
    } catch (error) {
      return failed(error);
    }
    const over = patch === undefined ? undefined : base;
    if (over !== undefined && !over.land()) return failed(undefined);
    const shown = (value: unknown): Publication => {
      const owned = over?.take() ?? new WeakSet<object>();
      try {
        const next =
          patch === undefined
            ? value
            : patched || held === undefined
              ? undefined
              : Patch.apply(held.value, patch, owned);
        return new Publication(
          { kind: "value", value: next },
          patch,
          transition,
          recipients,
          patched ? undefined : { value: next },
          patch === undefined ? { kind: "shared" } : { kind: "owned", owned },
          patched,
        );
      } catch (error) {
        return failed(error);
      }
    };
    if (decoded.spots.length === 0) return shown(decoded.value);
    return this.answers.swapped(decoded, false).then(shown, failed);
  }

  private deliver(
    subscriber: Subscriber,
    publication: Publication,
    owed: number | undefined,
  ): void {
    if (subscriber.hold.kind === "closed") return publication.delivered(false);
    if (publication.shown.kind === "unlanded") {
      publication.delivered(false);
      if (subscriber.hold.kind === "unheld") return;
      subscriber.hold = { kind: "unheld" };
      if (subscriber.id !== undefined) this.core.store.watch.unheld(subscriber.id);
      return;
    }
    const whole = subscriber.hold.kind !== "value";
    const { shown, transition } = publication;
    subscriber.hold = shown.kind === "value" ? { kind: "value" } : { kind: "empty" };
    const patch = whole ? undefined : publication.patch;
    publication.delivered(patch === undefined || !subscriber.patched);
    if (shown.kind === "error") {
      if (subscriber.onError) callSafely(() => subscriber.onError?.(shown.error, { transition }));
    } else if (patch !== undefined && subscriber.patched) {
      callSafely(() => subscriber.callback(undefined, { patch, transition }));
    } else {
      const value = shown.kind === "value" ? shown.value : undefined;
      callSafely(() => subscriber.callback(value, { transition }));
    }
    if (owed !== undefined && subscriber.id !== undefined)
      this.core.store.watch.shown(subscriber.id, owed);
  }
}
