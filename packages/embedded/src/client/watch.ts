import { Value } from "./value";
import { Signal } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import type { Core, Stop } from "./core";
import type { RunOptions } from "./runner";
import { Answers, type Decoded } from "./answers";
import type { Lease } from "./objects";
import type { CallRequest } from "../storage/call";
import type { Released, WatchHandler } from "../storage/types";
import type { FunctionReference } from "./functions";
import { Functions } from "./described";
import { LOCAL_FUNCTION_PREFIX } from "../local/registration";
import { Patch, type WatchPatch } from "./patch";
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
  | { kind: "error"; error: unknown };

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
  held: Publication | undefined;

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
    | { released: Released; publication: Publication | Promise<Publication> }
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
        (this.core.remoteEnabled && !Functions.address(ref).startsWith(LOCAL_FUNCTION_PREFIX)),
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
    return this.hand(subscriber, this.decoded(released));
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

  /** `released` decoded once: the host hands one answer to its subscribers one after another. */
  private decoded(released: Released): Publication | Promise<Publication> {
    if (this.current?.released === released) return this.current.publication;
    const publication = this.decode(released);
    this.current = { released, publication };
    return publication;
  }

  private decode({
    answer,
    edits,
    transition,
    recipients,
  }: Released): Publication | Promise<Publication> {
    const failed = (error: unknown) =>
      new Publication({ kind: "error", error }, undefined, transition, undefined, recipients);
    if (answer === undefined)
      return new Publication({ kind: "loading" }, undefined, transition, undefined, recipients);
    let decoded: Decoded;
    try {
      decoded = Answers.plain(answer);
    } catch (error) {
      return failed(error);
    }
    const lease = this.core.objects.lease();
    const shown = (value: unknown) =>
      new Publication(
        { kind: "value", value },
        Watch.patch(edits, value),
        transition,
        lease,
        recipients,
      );
    if (decoded.spots.length === 0) return shown(decoded.value);
    return this.answers.swapped(decoded, lease).then(shown, (error: unknown) => {
      callSafely(() => lease.release());
      return failed(error);
    });
  }

  /** The patch the core's edits make, or none when they do not fit: the answer goes whole. */
  private static patch(edits: Released["edits"], value: unknown): WatchPatch | undefined {
    if (edits === undefined) return undefined;
    try {
      return Patch.resolve(edits, value);
    } catch {
      return undefined;
    }
  }

  private deliver(subscriber: Subscriber, publication: Publication): void {
    if (subscriber.closed) return publication.release();
    // The new answer's lease already holds what it names; the last one lets go after it.
    subscriber.held?.release();
    subscriber.held = publication;
    const { shown, patch, transition } = publication;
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
