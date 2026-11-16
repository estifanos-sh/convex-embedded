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
import type { Shared, Unheld } from "../../../../docs/spec/queries/watches.yaml";
import type { Transition } from "../lib/transition";

export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;
export interface WatchUpdateInfo {
  /** The edits that turn the answer the subscriber was handed last into this one. */
  patch?: WatchPatch;
  /** The turn the answer was published in: its holder lands it now and tells its listeners at its end. */
  transition?: Transition;
}
export type OnUpdateErrorCallback = (error: unknown, info?: WatchUpdateInfo) => void;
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
 */
class Publication {
  private holders: number;

  constructor(
    readonly shown: Shown,
    readonly patch: WatchPatch | undefined,
    readonly transition: Transition | undefined,
    private readonly lease: Lease | undefined,
    recipients: number,
    readonly files: ReadonlyMap<string, number> = new Map(),
    readonly held?: { value: unknown },
  ) {
    this.holders = recipients;
  }

  release(): void {
    this.holders -= 1;
    if (this.holders === 0) callSafely(() => this.lease?.release());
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
    const subscriber = new Subscriber(this, callback, onError);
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
      released.edits !== undefined && !(base instanceof Promise) && base?.held === undefined;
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

  private decode(
    { answer, edits, puts, transition }: Released,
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
        if (held === undefined) return failed(undefined);
        ({ decoded, patch } = Answers.edited(edits, puts));
      } else if (answer === undefined)
        return new Publication({ kind: "loading" }, undefined, transition, undefined, recipients);
      else decoded = Answers.plain(answer);
    } catch (error) {
      return failed(error);
    }
    const lease = this.core.objects.lease();
    const landed = (value: unknown, files: Map<string, number>): unknown =>
      patch === undefined || held === undefined
        ? value
        : Patch.apply(held.value, patch, (old) => this.forget(old, files));
    const shown = (value: unknown): Publication => {
      const files = new Map(patch === undefined ? undefined : base?.files);
      try {
        const next = landed(value, files);
        for (const spot of decoded.spots) {
          const url = spot.holder === undefined ? value : Reflect.get(spot.holder, spot.key);
          const local = Answers.file(spot);
          if (typeof url === "string") files.set(local, (files.get(local) ?? 0) + 1);
        }
        for (const local of files.keys()) lease.take(local);
        return new Publication(
          { kind: "value", value: next },
          patch,
          transition,
          lease,
          recipients,
          files,
          { value: next },
        );
      } catch (error) {
        callSafely(() => lease.release());
        return failed(error);
      }
    };
    if (decoded.spots.length === 0) return shown(decoded.value);
    return this.answers.swapped(decoded, lease).then(shown, (error: unknown) => {
      callSafely(() => lease.release());
      return failed(error);
    });
  }

  private forget(old: unknown, files: Map<string, number>): void {
    if (typeof old === "string") {
      const local = this.core.objects.named(old);
      const count = local === undefined ? undefined : files.get(local);
      if (local === undefined || count === undefined) return;
      if (count > 1) files.set(local, count - 1);
      else files.delete(local);
    } else if (Array.isArray(old)) for (const item of old) this.forget(item, files);
    else {
      const fields = Value.plain(old);
      if (fields !== undefined)
        for (const field of Object.values(fields)) this.forget(field, files);
    }
  }

  private deliver(subscriber: Subscriber, publication: Publication): void {
    if (subscriber.closed) return publication.release();
    if (publication.shown.kind === "unlanded") {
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
    if (shown.kind === "error") {
      if (subscriber.onError) callSafely(() => subscriber.onError?.(shown.error, { transition }));
      return;
    }
    const value = shown.kind === "value" ? shown.value : undefined;
    callSafely(() => subscriber.callback(value, { patch, transition }));
  }
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
