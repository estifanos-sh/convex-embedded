import { Value } from "./value";
import { Signal } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, Stop } from "./core";
import type { RunOptions } from "./runner";
import { Answers } from "./answers";
import type { Decoded } from "./decoded";
import type { Lease } from "./lease";
import type { CallRequest } from "../storage/call";
import type { Released, WatchHandler } from "../storage/types";
import type { FunctionReference } from "./functions";
import { Functions } from "./described";
import { Patch, type WatchPatch } from "./patch";
import type { Shared, Unheld, Urls } from "../../../../docs/spec/queries/watches.yaml";
import type { Transition } from "../lib/transition";

/** The turn an answer was published in: its holder lands it now and tells its listeners at its end. */
export interface WatchUpdateInfo {
  patch?: undefined;
  transition?: Transition;
}
/** What a patched subscriber is handed in place of an answer: the edits that turn the one it was handed last into this one. */
export interface PatchedUpdateInfo {
  patch: WatchPatch;
  transition?: Transition;
}
/** A patched subscriber's delivery holds a patch and its value is `undefined`. */
export type OnUpdateCallback = (value: unknown, info: WatchUpdateInfo | PatchedUpdateInfo) => void;
export type OnUpdateErrorCallback = (
  error: unknown,
  info?: WatchUpdateInfo | PatchedUpdateInfo,
) => void;
export type StopOnUpdate = Stop;

type Shown =
  | { kind: "value"; value: unknown }
  | { kind: "loading" }
  | { kind: "error"; error: unknown }
  | { kind: "unlanded" };

/**
 * One answer the core released, decoded and its file URLs swapped once for every subscriber it
 * reaches. Its lease holds the URLs it names while any subscriber holds it, and while any of its
 * recipients is yet to be handed it: each recipient's hold is taken up by its delivery, or let go
 * when it closed first, so one that closes mid-batch revokes no URL a later one is handed, and
 * one that reaches no subscriber gives its URLs up.
 *
 * An answer landed over another holds only the files its edits added, and its files' counts are
 * the other's, moved on: the other's lease covers the rest while it is held, and is handed down to
 * the first answer landed after it that is still held when it is let go, less the files dropped on
 * the way. So a publish holds and releases the files its edits touched, not every file the answer
 * names ({@link Urls}).
 */
class Publication {
  private holders: number;
  private undelivered: number;
  /**
   * The containers of its answer no recipient was handed, which the answer landed over it writes
   * in place: none once a recipient that keeps the value was handed it.
   */
  owned: WeakSet<object> | undefined;
  /** A later answer was landed over this one, taking its files' counts: none lands over it again. */
  spent = false;
  /** The answer landed over this one. */
  successor: Publication | undefined;
  /** The lease of the answer being landed over this one, until it lands or fails. */
  heir: Lease | undefined;

  constructor(
    public shown: Shown,
    readonly patch: WatchPatch | undefined,
    readonly transition: Transition | undefined,
    private readonly lease: Lease | undefined,
    recipients: number,
    readonly files: Map<string, number> = new Map(),
    public held?: { value: unknown },
    /** The files the answer it was landed over named and it names no more. */
    readonly dropped: readonly string[] = [],
    /** Every recipient reads the patch alone, so none keeps its value once handed it. */
    private readonly forwarded = false,
  ) {
    this.holders = recipients;
    this.undelivered = recipients;
  }

  /** Every recipient was handed it. */
  get handed(): boolean {
    return this.undelivered === 0;
  }

  /** One recipient was handed it, keeping its value when `kept`. */
  delivered(kept: boolean): void {
    this.undelivered -= 1;
    if (kept) this.owned = undefined;
    if (this.forwarded && this.handed && this.shown.kind === "value")
      this.shown = { kind: "value", value: undefined };
  }

  release(): void {
    this.holders -= 1;
    if (this.holders > 0) return;
    this.held = undefined;
    callSafely(() => this.handOver());
  }

  private handOver(): void {
    const dropped: string[] = [];
    let heir = this.heir;
    for (let next = this.successor; next !== undefined; next = next.successor) {
      for (const local of next.dropped) dropped.push(local);
      heir = next.holders > 0 ? next.lease : next.heir;
      if (next.holders > 0) break;
    }
    if (heir === undefined || this.lease === undefined) return this.lease?.release();
    heir.adopt(this.lease, dropped);
  }
}

/** How often an answer names each file, as one landing moves the counts: what it added and dropped. */
class Files {
  private readonly before = new Map<string, number>();

  constructor(private readonly counts: Map<string, number>) {}

  get added(): string[] {
    return [...this.before].flatMap(([local, was]) =>
      was === 0 && this.counts.has(local) ? [local] : [],
    );
  }

  get dropped(): string[] {
    return [...this.before].flatMap(([local, was]) =>
      was > 0 && !this.counts.has(local) ? [local] : [],
    );
  }

  has(local: string): boolean {
    return this.counts.has(local);
  }

  add(local: string, by: number): void {
    const count = this.counts.get(local) ?? 0;
    if (!this.before.has(local)) this.before.set(local, count);
    if (count + by > 0) this.counts.set(local, count + by);
    else this.counts.delete(local);
  }
}

/** One subscriber of a watch: the core knows it by `id`, and hands it every answer in order. */
class Subscriber implements WatchHandler {
  id = 0;
  closed = false;
  /** It told the core it holds no answer, and waits for one whole ({@link Unheld}). */
  unheld = false;
  held: Publication | undefined;
  last: Publication | Promise<Publication> | undefined;

  constructor(
    private readonly watch: Watch,
    readonly callback: OnUpdateCallback,
    readonly onError: OnUpdateErrorCallback | undefined,
    /** It reads an answer handed with its patch as the patch alone ({@link RunOptions}). */
    readonly patched: boolean,
  ) {}

  publish(released: Released): Promise<void> | undefined {
    return this.watch.publish(this, released);
  }

  end(error: Error): void {
    void this.watch.hand(
      this,
      new Publication({ kind: "error", error }, undefined, undefined, undefined, 1),
    );
  }
}

/**
 * The watched queries of the host. The core keeps which commit reaches which watch, shares one
 * watch among the subscribers of a query, runs it, decides what it answers (online from the
 * deployment's copy of what it read, offline from the store) and releases each answer to its
 * subscribers in commit order, with the edits from the answer they hold; the host decodes it
 * once and hands it to each. Every change handed to `invalidate` is published on `changes` and
 * reported to the core, which has the watches it reaches run again.
 */
export class Watch {
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes = new Signal<Commit>({ change: new Change(), source: "local" });
  private subscribers = 0;
  /** The answer the core released last, decoded, which each of its subscribers is handed. */
  private current:
    | {
        released: Released;
        publication: Publication | Promise<Publication>;
        blind: boolean;
        handed: number;
      }
    | undefined;
  /** The deliveries waiting on a decode, in the order the core released them. */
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
    subscriber.id = this.core.store.watch.open(
      subscriber,
      options.provider ?? 0,
      this.request(ref, Value.object(args, 1), options),
      options.hosted ??
        (this.core.remoteEnabled &&
          this.core.functions.placement(Functions.address(ref)) !== "local"),
    );
    this.subscribers += 1;
    return () => {
      if (subscriber.closed) return;
      subscriber.closed = true;
      this.subscribers -= 1;
      this.core.store.watch.close(subscriber.id);
      subscriber.held?.release();
      subscriber.held = undefined;
    };
  }

  /** Reports a change the host made to the store to the core, which runs the watches it reaches. */
  invalidate(change: Change, source: CommitSource = "local"): void {
    if (change.empty) return;
    this.changes.write({ change, source });
    if (this.subscribers === 0) return;
    void this.core.store.watch.commit(change.wire()).catch(() => undefined);
  }

  /**
   * Hands `subscriber` the answer `released`. An answer naming files reaches it once their local
   * URLs are minted, and every answer after it waits behind it, so each subscriber is handed
   * every answer in the order the core released them; the settlements released behind it wait
   * for the promise answered.
   */
  publish(subscriber: Subscriber, released: Released): Promise<void> | undefined {
    const publication = this.decoded(released, subscriber.last);
    subscriber.last = publication;
    return this.hand(subscriber, publication);
  }

  /** Hands `subscriber` `publication` behind every delivery still waiting on a decode. */
  hand(
    subscriber: Subscriber,
    publication: Publication | Promise<Publication>,
  ): Promise<void> | undefined {
    if (!(publication instanceof Promise) && this.queue === undefined) {
      this.deliver(subscriber, publication);
      return undefined;
    }
    const queued = (this.queue ?? Promise.resolve()).then(async () => {
      this.deliver(subscriber, await publication);
    });
    this.queue = queued;
    void queued.then(() => {
      if (this.queue === queued) this.queue = undefined;
    });
    return queued;
  }

  /** `released` decoded once for every subscriber it reaches ({@link Shared}, {@link Unheld}). */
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

  /**
   * `released` as its recipients are handed it: one whose recipients all read the patch alone is
   * landed over no value, its files counted by what the core names it dropped ({@link Shared}).
   */
  private decode(
    { answer, dropped: removed, edits, patched, puts, transition }: Released,
    base: Publication | undefined,
    recipients: number,
  ): Publication | Promise<Publication> {
    const failed = (error: unknown) =>
      new Publication(
        edits === undefined ? { kind: "error", error } : { kind: "unlanded" },
        undefined,
        transition,
        undefined,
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
        return new Publication({ kind: "loading" }, undefined, transition, undefined, recipients);
      else decoded = this.answers.plain(answer);
    } catch (error) {
      return failed(error);
    }
    const over = patch === undefined ? undefined : base;
    if (over?.spent === true) return failed(undefined);
    const lease = this.core.objects.lease();
    if (over !== undefined) {
      over.spent = true;
      over.heir = lease;
    }
    const unlanded = (error: unknown): Publication => {
      if (over !== undefined) over.heir = undefined;
      callSafely(() => lease.release());
      return failed(error);
    };
    const shown = (value: unknown): Publication => {
      const files = over?.files ?? new Map<string, number>();
      const counted = new Files(files);
      const owned = (over?.handed === true ? over.owned : undefined) ?? new WeakSet<object>();
      if (over !== undefined) over.owned = undefined;
      try {
        for (const local of removed ?? []) if (counted.has(local)) counted.add(local, -1);
        const next =
          patch === undefined
            ? value
            : patched || held === undefined
              ? undefined
              : Patch.apply(held.value, patch, owned);
        for (const spot of decoded.spots) {
          const url = spot.holder === undefined ? value : Reflect.get(spot.holder, spot.key);
          if (typeof url === "string") counted.add(Answers.file(spot), 1);
        }
        const dropped = counted.dropped;
        lease.drop(dropped);
        for (const local of counted.added) lease.take(local);
        const publication = new Publication(
          { kind: "value", value: next },
          patch,
          transition,
          lease,
          recipients,
          files,
          patched ? undefined : { value: next },
          dropped,
          patched,
        );
        if (patch !== undefined) publication.owned = owned;
        if (over !== undefined) {
          over.successor = publication;
          over.heir = undefined;
        }
        return publication;
      } catch (error) {
        return unlanded(error);
      }
    };
    if (decoded.spots.length === 0) return shown(decoded.value);
    return this.answers.swapped(decoded, lease).then(shown, unlanded);
  }

  private deliver(subscriber: Subscriber, publication: Publication): void {
    if (subscriber.closed) {
      publication.delivered(false);
      return publication.release();
    }
    if (publication.shown.kind === "unlanded") {
      publication.delivered(false);
      publication.release();
      if (subscriber.unheld) return;
      subscriber.unheld = true;
      return this.core.store.watch.unheld(subscriber.id);
    }
    const whole = subscriber.unheld || subscriber.held?.shown.kind !== "value";
    subscriber.unheld = false;
    // The new answer's lease already holds what it names; the last one lets go after it.
    subscriber.held?.release();
    subscriber.held = publication;
    const { shown, transition } = publication;
    const patch = whole ? undefined : publication.patch;
    publication.delivered(patch === undefined || !subscriber.patched);
    if (shown.kind === "error") {
      if (subscriber.onError) callSafely(() => subscriber.onError?.(shown.error, { transition }));
      return;
    }
    if (patch !== undefined && subscriber.patched) {
      callSafely(() => subscriber.callback(undefined, { patch, transition }));
      return;
    }
    const value = shown.kind === "value" ? shown.value : undefined;
    callSafely(() => subscriber.callback(value, { transition }));
  }
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
