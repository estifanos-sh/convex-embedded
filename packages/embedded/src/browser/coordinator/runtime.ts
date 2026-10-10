import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
  storeReopen,
} from "../../lib/error";
import { record } from "../../lib/record";
import { REPLAY_SAFE } from "../../runtime/runner";
import { BundleIdentity, runtimeScope } from "../identity";
import {
  deserializeError,
  serializeError,
  type InitRequest,
  type ProgramImage,
  type RuntimeIdentity,
  type WorkerRequest,
  type WorkerResponse,
} from "../protocol";
import type { Worker } from "../runtime";
import { Opfs } from "../opfs";
import { Program } from "../program";
import { Leader, type RunnerState } from "./leader";
import { Peer } from "./peer";
import {
  compareFence,
  channelName,
  fence as canonicalFence,
  sameTerm,
  workerName,
  type BroadcastChannelLike,
  type LockManagerLike,
  type Message,
  type Term,
  type Timer,
} from "./protocol";

const SEEK_PROBE_MS = 1_000;

export interface WorkerGlobalLike {
  close?: () => void;
  onmessage?: ((event: { data: WorkerRequest }) => void) | null;
  postMessage?: (message: WorkerResponse) => void;
}

export interface Channels {
  open(name: string): BroadcastChannelLike;
}

export type OpenRuntime = (
  request: InitRequest,
  post: (response: WorkerResponse) => void,
  program: Promise<ProgramImage | undefined>,
) => Promise<Worker>;

type State =
  | { kind: "seeking" }
  | { kind: "attaching"; term: Term }
  | { kind: "follower"; term: Term }
  | { kind: "promoting" }
  | { kind: "leader"; leader: Leader }
  | { kind: "closed" };

interface Inflight {
  accepted: boolean;
  request: WorkerRequest;
  sent: boolean;
}

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;

declare const self: WorkerGlobalLike | undefined;
declare const navigator: { locks?: LockManagerLike } | undefined;

/**
 * One worker's coordination: it seeks the leader of its storage scope, follows it or is promoted
 * to it, and carries every page request to whichever runtime owns the store. The page's runner
 * id names the worker across the scope, since one worker serves one runner.
 */
export class Coordinator {
  state: State = { kind: "seeking" };
  private readonly identity: RuntimeIdentity;
  private readonly scope: string;
  private readonly workerId: string;
  private readonly runner: RunnerState;
  private readonly inflight = new Map<number, Inflight>();
  /**
   * Mutations whose answer the page was handed and whose receipt no leader has yet confirmed
   * deleted: acknowledged again under every term this worker attaches to or leads.
   */
  private readonly unconfirmed = new Set<string>();
  private readonly desired = new Map<number, WatchOpen>();
  private readonly ready = Promise.withResolvers<void>();
  private readonly lease = Promise.withResolvers<void>();
  /** The module the owner page compiled, once its `program` frame arrives. */
  private readonly program = Promise.withResolvers<ProgramImage | undefined>();
  /** Whether the page compiles the module: it said so in its init, or once it came to own storage. */
  private compiling: boolean;
  /** Settles once this worker holds its own lock, which its followers watch for its death. */
  private leased: Promise<void> | undefined;
  private highest: Term | undefined;
  private answered = false;
  /** The one `seek` a worker that has heard no term sends on the control channel. */
  private probe: Timer | undefined;
  private control: Peer | undefined;
  /** This worker's pair with its leader. */
  private inbox: Peer | undefined;
  /** The door a leader listens on for `seek` and `attach`. */
  private door: Peer | undefined;
  private promotion: Promise<void> | undefined;
  private reopening: Promise<void> | undefined;
  private erasing: Promise<void> | undefined;
  /** The fence a reset left behind: the deleted store counts its fences from zero again. */
  private floor: string | undefined;
  /** Set by the leader's `resetting` frame: requests wait for the next term's attach. */
  private paused = false;
  /** Resets this worker's page asked for that the leader's reset in progress answers. */
  private readonly joined = new Set<number>();
  private closing: Promise<void> | undefined;
  private closeRequestId: number | undefined;

  /** The worker's entry: the page's `init` frame opens the coordinator, every later one reaches it. */
  static open(bundle: BundleIdentity): void {
    const global: WorkerGlobalLike = typeof self === "undefined" ? {} : self;
    // A shared chunk imports back into the worker entry, so a dev server that serves the entry
    // under a worker query evaluates it twice; the handler that opened first keeps the realm.
    if (global.onmessage) return;
    let runtime: Coordinator | undefined;
    const answer = (id: number, error: Error) =>
      global.postMessage?.({ error: serializeError(error), id, op: "result" });
    global.onmessage = ({ data: request }) => {
      if (request.op === "init") {
        if (runtime)
          return answer(
            request.id,
            new EmbeddedInvariantError("Convex embedded worker is already initialized."),
          );
        try {
          assertRuntimeCapabilities();
          runtime = new Coordinator(request, bundle, global, requiredLockManager(), {
            open: (name) => new BroadcastChannel(name),
          });
          void runtime.start();
        } catch (error) {
          answer(request.id, toError(error));
        }
        return;
      }
      if (!runtime) {
        return answer(
          request.id,
          new EmbeddedInvariantError(
            `Convex embedded worker has not been initialized for ${request.op}.`,
          ),
        );
      }
      runtime.handle(request);
    };
  }

  constructor(
    private readonly init: InitRequest,
    bundle: BundleIdentity,
    private readonly global: WorkerGlobalLike,
    private readonly locks: LockManagerLike,
    private readonly channels: Channels,
    private readonly runtime: OpenRuntime = openBundledRuntime,
    /** Deletes the scope's store once no worker holds it: its OPFS files in a browser. */
    private readonly remove: (path: string) => Promise<void> = (path) => new Opfs().delete(path),
  ) {
    if (!init.identity)
      throw new EmbeddedInvariantError("ConvexEmbeddedClient did not send runtime identity.");
    bundle.admit(init.identity);
    this.identity = init.identity;
    this.scope = runtimeScope(init.identity);
    this.workerId = init.runnerId;
    this.compiling = init.compiling === true;
    this.runner = {
      activeMutations: 0,
      confirm: (mutationIds) => this.confirmed(mutationIds),
      id: this.workerId,
      observed: false,
      pending: new Set(),
      post: (response) => this.answer(response),
      remoteConfigured: init.remote !== undefined,
      watches: new Map(),
    };
    this.ready.promise.catch(() => undefined);
  }

  /** Resolves once the page's init is answered, either way. */
  async start(): Promise<void> {
    try {
      this.control = this.listen(channelName(this.scope, "control"));
      this.inbox = this.listen(this.pair(this.workerId));
      this.leased = this.hold(this.workerId, () => this.lease.promise);
      if (this.init.storageOwner !== false) void this.promote().catch((error) => this.fail(error));
      await this.leased;
      this.post({ op: "leased" });
      this.seek();
      await this.ready.promise;
    } catch (error) {
      this.fail(error);
    }
  }

  handle(request: WorkerRequest): void {
    switch (request.op) {
      case "close":
        // A teardown under way answers it with its own outcome: it reads the id and closes the
        // worker in one task, so a close handled here is always one it has yet to answer.
        this.closeRequestId = request.id;
        void this.shutdown();
        return;
      case "owner":
        if (request.compiling === true) this.compiling = true;
        void this.promote().then(
          () => this.post({ id: request.id, op: "result" }),
          (error) => {
            this.post({ error: serializeError(error), id: request.id, op: "result" });
            this.fail(error);
          },
        );
        return;
      case "init":
        return this.refuse(
          request.id,
          new EmbeddedInvariantError("Convex embedded worker is already initialized."),
        );
      case "program":
        return this.program.resolve(request.program);
    }
    if (this.closing) return this.refuse(request.id, new EmbeddedClosedError());
    if (request.op === "reset") return this.reset(request);
    // A follower's page asks the leader it follows; the runner this worker leads with must
    // remember the answer, since a promotion attaches it to a leader that never heard it.
    if (request.op === "observe") this.runner.observed = request.spans;
    // A reopen or failover hands the next leader every watch the page holds.
    if (request.op === "watch.open") this.desired.set(request.watchId, request);
    if (request.op === "watch.close") this.desired.delete(request.watchId);
    if (this.state.kind === "leader") {
      void this.state.leader.handle(this.runner, request);
      return;
    }
    if (request.op === "watch.close") {
      for (const [id, entry] of this.inflight) {
        if (entry.request.op !== "watch.open" || entry.request.watchId !== request.watchId)
          continue;
        this.inflight.delete(id);
        this.post({ id, op: "result" });
      }
    }
    this.inflight.set(request.id, { accepted: false, request, sent: false });
    if (this.state.kind === "follower" && !this.paused) this.forward(request);
  }

  /**
   * A reset this worker's page asked for. The leader runs it; a follower forwards it, and is
   * answered once it attaches to the term the reset opens.
   */
  private reset(request: Extract<WorkerRequest, { op: "reset" }>): void {
    if (this.erasing !== undefined || this.state.kind === "leader") {
      void this.erase().then(
        () => this.post({ id: request.id, op: "result" }),
        (error: unknown) => this.refuse(request.id, toError(error)),
      );
      return;
    }
    this.inflight.set(request.id, { accepted: false, request, sent: false });
    if (this.paused) this.joined.add(request.id);
    else if (this.state.kind === "follower") this.forward(request);
  }

  /**
   * Deletes the store and opens it again under a new term. Followers hold their requests from
   * the `resetting` frame until they attach to that term, and a reset asked meanwhile joins this
   * one. Closing the leader releases its OPFS handles, the only ones any worker of the scope holds.
   */
  private erase(): Promise<void> {
    this.erasing ??= this.wipe().finally(() => {
      this.erasing = undefined;
    });
    return this.erasing;
  }

  private async wipe(): Promise<void> {
    await this.reopening;
    if (this.state.kind !== "leader") {
      throw new EmbeddedInvariantError("Only the leader of a storage scope resets its store.");
    }
    const { leader } = this.state;
    this.control?.send({ op: "resetting", term: leader.term });
    this.floor = leader.term.fence;
    this.unlead();
    this.state = { kind: "promoting" };
    this.promotion = undefined;
    try {
      await leader.close().catch((error: unknown) => {
        if (!storeReopen(error)) throw error;
      });
      await this.remove(this.init.storagePath);
      await this.promote();
    } catch (error) {
      this.dead(toError(error));
      throw error;
    }
  }

  private post(response: WorkerResponse): void {
    this.global.postMessage?.(response);
  }

  private refuse(id: number, error: Error): void {
    this.post({ error: serializeError(error), id, op: "result" });
  }

  /** A response for the local runner, from this leader or the followed one. */
  private answer(response: WorkerResponse): void {
    if (response.op === "accepted") {
      const entry = this.inflight.get(response.id);
      if (entry) entry.accepted = true;
    }
    const answered = response.op === "result" ? this.inflight.get(response.id) : undefined;
    if (response.op === "result") {
      this.inflight.delete(response.id);
    }
    this.post(response);
    if (answered) this.acknowledge(answered.request);
  }

  /**
   * A mutation this worker could replay has its answer on the way to the page, so it is never
   * replayed: the leader deletes the receipt a replay would have read.
   */
  private acknowledge(request: WorkerRequest): void {
    if (request.op !== "call" || request.path !== "mutation") return;
    const mutationId = record(request.args[2])?.mutationId;
    if (typeof mutationId !== "string") return;
    this.unconfirmed.add(mutationId);
    this.acknowledged([mutationId]);
  }

  /** Hands `mutationIds` to the term this worker leads or follows; a later one gets them again. */
  private acknowledged(mutationIds: readonly string[]): void {
    if (mutationIds.length === 0) return;
    if (this.state.kind === "leader") {
      this.state.leader.acknowledge(this.workerId, mutationIds);
    } else if (this.state.kind === "follower") {
      const term = this.state.term;
      this.inbox?.send({ mutationIds, op: "ack", term, workerId: this.workerId });
    }
  }

  private confirmed(mutationIds: readonly string[]): void {
    for (const mutationId of mutationIds) this.unconfirmed.delete(mutationId);
  }

  private forward(request: WorkerRequest): void {
    if (this.state.kind !== "follower") return;
    const entry = this.inflight.get(request.id);
    if (entry) entry.sent = true;
    this.inbox?.send({
      op: "request",
      request,
      term: this.state.term,
      workerId: this.workerId,
    });
  }

  /** What a new leader must see: every wanted watch, and every request whose replay is safe. */
  private replay(): void {
    const requests: WorkerRequest[] = [...this.desired.values()];
    for (const [id, entry] of this.inflight) {
      const { request } = entry;
      if (request.op === "watch.open" && this.desired.has(request.watchId)) continue;
      if (entry.sent && !replaySafe(request)) {
        this.inflight.delete(id);
        this.post({ error: serializeError(indeterminate()), id, op: "result" });
        continue;
      }
      requests.push(request);
    }
    for (const request of requests) {
      if (request.op === "reset") {
        this.inflight.delete(request.id);
        this.reset(request);
      } else if (this.state.kind === "leader") {
        void this.state.leader.handle(this.runner, request, true);
      } else this.forward(request);
    }
  }

  private rejectAll(error: unknown): void {
    for (const [id, entry] of this.inflight) {
      const mutation = entry.request.op === "call" && entry.request.path === "mutation";
      const settle = entry.accepted && mutation ? indeterminateMutation() : error;
      this.post({ error: serializeError(settle), id, op: "result" });
    }
    this.inflight.clear();
    for (const request of this.desired.values()) {
      this.post({ error: serializeError(error), op: "watch.error", watchId: request.watchId });
    }
    this.desired.clear();
  }

  private readonly message = (message: Message): void => {
    if (this.closing) return;
    switch (message.op) {
      case "seek": {
        if (message.workerId === this.workerId || this.state.kind !== "leader") return;
        const { leader } = this.state;
        const known = leader.runners.get(message.workerId)?.peer;
        const seeker = known ?? this.peer(this.pair(message.workerId));
        seeker.send({ op: "lead", term: leader.term });
        if (!known) seeker.close();
        return;
      }
      case "lead":
        return this.lead(message.term);
      case "attach":
        return this.attach(message);
      case "request": {
        if (message.workerId === this.workerId || !this.accept(message.term)) return;
        if (this.state.kind !== "leader" || !sameTerm(message.term, this.state.leader.term)) return;
        if (message.request.op === "reset") {
          void this.erase().catch(() => undefined);
          return;
        }
        const { leader } = this.state;
        const runner = leader.runners.get(message.workerId);
        if (runner) void leader.handle(runner, message.request);
        return;
      }
      case "ack": {
        if (message.workerId === this.workerId || !this.accept(message.term)) return;
        if (this.state.kind !== "leader" || !sameTerm(message.term, this.state.leader.term)) return;
        this.state.leader.acknowledge(message.workerId, message.mutationIds);
        return;
      }
      case "acked":
        if (!this.accept(message.term) || this.state.kind !== "follower") return;
        if (sameTerm(message.term, this.state.term)) this.confirmed(message.mutationIds);
        return;
      case "resetting":
        if (!this.accept(message.term)) return;
        if (this.state.kind !== "follower" && this.state.kind !== "attaching") return;
        if (!sameTerm(message.term, this.state.term)) return;
        this.paused = true;
        for (const [id, entry] of this.inflight) {
          if (entry.request.op === "reset") this.joined.add(id);
        }
        return;
      case "attached":
        if (!this.accept(message.term) || this.state.kind !== "attaching") return;
        if (!sameTerm(message.term, this.state.term)) return;
        this.state = { kind: "follower", term: message.term };
        this.paused = false;
        for (const id of this.joined) {
          this.inflight.delete(id);
          this.post({ id, op: "result" });
        }
        this.joined.clear();
        this.replay();
        this.acknowledged([...this.unconfirmed]);
        this.started(message.localConfigured);
        return;
      case "rejected": {
        if (!this.accept(message.term) || this.state.kind !== "attaching") return;
        if (!sameTerm(message.term, this.state.term)) return;
        return this.fail(deserializeError(message.error));
      }
      case "response":
        if (!this.accept(message.term) || this.state.kind !== "follower") return;
        if (sameTerm(message.term, this.state.term)) this.answer(message.response);
        return;
    }
  };

  private readonly foreign = (): void => {
    this.fail(
      new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "Another tab is running an incompatible Convex Embedded runtime. Reload all tabs for this site.",
      ),
    );
  };

  private lead(term: Term): void {
    if (term.leaderId === this.workerId || this.state.kind === "closed") return;
    if (!this.accept(term)) return;
    // `accept` failed a newer term already, and drops every term while promoting.
    if (this.state.kind === "leader" || this.state.kind === "promoting") return;
    if (this.state.kind !== "seeking" && sameTerm(this.state.term, term)) return;
    this.stopSeeking();
    this.leave();
    const attach: Message = {
      identity: this.identity,
      op: "attach",
      remote: this.init.remote,
      storagePath: this.init.storagePath,
      term,
      workerId: this.workerId,
    };
    // The attach is sent once: a leader holds its state before it opens the door and announces
    // its term, and this worker's pair was open before it heard the term, so the attach reaches
    // the leader and the answer reaches this worker. The term is left only when its leader's
    // lock or a newer term says so, however long the answer takes.
    this.state = { kind: "attaching", term };
    this.watch(term.leaderId, () => {
      if (this.state.kind !== "attaching" && this.state.kind !== "follower") return;
      if (!sameTerm(this.state.term, term)) return;
      this.leave();
      this.seek();
    });
    this.knock(attach);
  }

  private attach(message: Extract<Message, { op: "attach" }>): void {
    if (message.workerId === this.workerId || !this.accept(message.term)) return;
    if (this.state.kind !== "leader" || !sameTerm(message.term, this.state.leader.term)) return;
    const { leader } = this.state;
    // A repeated attach is answered on the pair the first one opened: a second handle would
    // hand the leader every request twice, and closing the first would drop those in flight.
    const known = leader.runners.get(message.workerId)?.peer;
    const peer = known ?? this.listen(this.pair(message.workerId));
    try {
      leader.admit(message, peer);
    } catch (error) {
      peer.send({ error: serializeError(error), op: "rejected", term: leader.term });
      if (!known) peer.close();
      return;
    }
    if (known) return;
    this.watch(message.workerId, () => {
      if (this.state.kind !== "leader" || this.state.leader !== leader) return;
      const runner = leader.runners.get(message.workerId);
      if (runner?.peer === peer) leader.disconnect(runner);
    });
  }

  /** Whether a frame under `term` is current: a stale term is dropped, a conflicting one fails. */
  private accept(term: Term): boolean {
    const adopted = this.adopt(term);
    if (adopted === "conflict") {
      this.fail(
        new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "Conflicting browser leader sessions used the same durable term.",
        ),
      );
      return false;
    }
    if (adopted === "higher" && this.state.kind === "leader") {
      this.fail(
        new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "A newer browser leader term superseded this runtime.",
        ),
      );
      return false;
    }
    // A promoting worker's page holds storage, so any term it hears is an outgoing leader's, still
    // in flight when that leader's page released storage; the fence this worker writes is judged
    // against the highest one once written.
    return adopted !== "stale" && this.state.kind !== "promoting";
  }

  private adopt(term: Term): "first" | "higher" | "same" | "stale" | "conflict" {
    const known = this.highest;
    if (known === undefined) {
      this.highest = term;
      return "first";
    }
    const comparison = compareFence(term.fence, known.fence);
    if (comparison < 0) return "stale";
    if (comparison > 0) {
      this.highest = term;
      return "higher";
    }
    return known.leaderId === term.leaderId ? "same" : "conflict";
  }

  /**
   * Asks for the scope's leader at the door, which only a leader hears, and then waits: a worker
   * holds its lock before it seeks, and a leader opens the door before it announces its term on
   * the control channel this worker already hears, so one of the two reaches it without a
   * beacon. A worker that has heard no term of its build an attach interval later asks once on
   * the control channel, where a leader of another build hears it and fails the scope closed.
   */
  private seek(): void {
    if (this.closing || this.state.kind !== "seeking") return;
    const seek: Message = { op: "seek", workerId: this.workerId };
    this.knock(seek);
    if (this.highest !== undefined || this.probe !== undefined) return;
    this.probe = setTimeout(() => {
      if (this.state.kind === "seeking" && this.highest === undefined) this.control?.send(seek);
    }, SEEK_PROBE_MS);
  }

  /** Posts at the door on a handle closed at once, so no later frame is handed to it. */
  private knock(message: Message): void {
    const door = this.peer(channelName(this.scope, "door"));
    door.send(message);
    door.close();
  }

  /** Back to seeking from an attach or a followed term. */
  private leave(): void {
    if (this.state.kind === "attaching" || this.state.kind === "follower") {
      this.state = { kind: "seeking" };
    }
  }

  private stopSeeking(): void {
    if (this.probe === undefined) return;
    clearTimeout(this.probe);
    this.probe = undefined;
  }

  /** Stops hearing the door once this worker no longer leads. */
  private unlead(): void {
    this.door?.close();
    this.door = undefined;
  }

  private promote(): Promise<void> {
    if (this.promotion) return this.promotion;
    if (this.closing) {
      return Promise.reject(new EmbeddedClosedError());
    }
    this.promotion = this.becomeLeader();
    return this.promotion;
  }

  private async becomeLeader(): Promise<void> {
    this.stopSeeking();
    this.leave();
    this.state = { kind: "promoting" };
    // The store opens while this worker's own lock is granted; only the announcement below waits
    // for the lock its followers watch.
    const [lease, opened] = await Promise.allSettled([
      this.leased,
      this.runtime(
        { ...this.init, compiling: this.compiling },
        (response) => this.post(response),
        this.program.promise,
      ),
    ]);
    if (lease.status === "rejected") {
      if (opened.status === "fulfilled") await opened.value.close().catch(() => undefined);
      throw lease.reason;
    }
    if (opened.status === "rejected") throw opened.reason;
    const runtime = opened.value;
    let leader: Leader | undefined;
    try {
      let fence = canonicalFence(await runtime.store.leader.fence.write());
      // Every worker still knows the reset store's last term, so the new one must rise above it.
      while (
        fence !== undefined &&
        this.floor !== undefined &&
        compareFence(fence, this.floor) <= 0
      )
        fence = canonicalFence(await runtime.store.leader.fence.write());
      this.floor = undefined;
      if (fence === undefined) {
        throw new EmbeddedInvariantError("Browser storage returned a non-canonical leader fence.");
      }
      // The local modules finish loading behind the fence's write; the page is answered
      // only once they have, so a module that fails to load still fails the open.
      await runtime.runner.local.ready;
      const term: Term = { fence, leaderId: this.workerId };
      const adopted = this.adopt(term);
      if (adopted === "stale" || adopted === "conflict") {
        throw new EmbeddedInvariantError(
          "The browser store allocated a non-monotonic leader fence.",
        );
      }
      leader = new Leader(
        runtime,
        term,
        { identity: this.identity, storagePath: this.init.storagePath },
        (error) => this.dead(error),
      );
      if (this.closing) {
        await leader.close();
        return;
      }
      const current = leader;
      this.state = { kind: "leader", leader: current };
      runtime.reopen = () => this.reopen(current);
      this.door = this.listen(channelName(this.scope, "door"));
      this.control?.send({ op: "lead", term });
      leader.attach(this.runner);
      this.receipts(current, runtime);
      this.started(runtime.runner.local.configured);
      if (this.init.remote !== undefined) {
        runtime.remote.ready = runtime.remote.ensure(this.init.remote, (response) =>
          this.post(response),
        );
      }
      this.replay();
      this.acknowledged([...this.unconfirmed]);
    } catch (error) {
      await (leader?.close() ?? runtime.close()).catch(() => undefined);
      if (
        this.state.kind === "promoting" ||
        (this.state.kind === "leader" && this.state.leader === leader)
      ) {
        this.unlead();
        this.state = { kind: "seeking" };
      }
      throw error;
    } finally {
      if (this.state.kind !== "leader") this.promotion = undefined;
    }
  }

  /**
   * Watches every other worker the store keeps receipts for, from this term or an earlier one:
   * each one's receipts go once it ends, at once for a worker already gone.
   */
  private receipts(leader: Leader, runtime: Worker): void {
    void runtime.store.mutation.receipt.owners.read().then(
      (owners) => {
        for (const owner of owners) {
          if (owner === this.workerId) continue;
          this.watch(owner, () => {
            if (this.state.kind === "leader" && this.state.leader === leader) leader.release(owner);
          });
        }
      },
      () => undefined,
    );
  }

  /**
   * Replaces a leader whose store could not report a page commit's outcome. Closing it fences its
   * term; the promotion that follows reopens the same storage path under a higher fence,
   * resolves the page against its receipt, and replays the requests and watches the page holds.
   * A reopen that fails ends the runtime the way an abandoned store does; nothing is deleted.
   */
  private reopen(leader: Leader): void {
    if (this.closing || this.reopening !== undefined) return;
    if (this.state.kind !== "leader" || this.state.leader !== leader) return;
    this.reopening = (async () => {
      this.unlead();
      this.state = { kind: "promoting" };
      this.promotion = undefined;
      // An ended store answers its own close with its end, which is the reopen this is.
      await leader.close().catch((error: unknown) => {
        if (!storeReopen(error)) throw error;
      });
      await this.promote();
    })()
      .catch((error: unknown) => this.dead(toError(error)))
      .finally(() => {
        this.reopening = undefined;
      });
  }

  private dead(error: Error): void {
    this.post({ error: serializeError(error), op: "terminal" });
    void this.shutdown();
  }

  private started(localConfigured: boolean): void {
    if (this.answered) return;
    this.answered = true;
    this.ready.resolve();
    this.post({ id: this.init.id, op: "result", result: localConfigured });
  }

  private fail(error: unknown): void {
    if (!this.answered) {
      this.answered = true;
      this.post({ error: serializeError(error), id: this.init.id, op: "result" });
      this.ready.reject(error);
    }
    this.rejectAll(error);
    void this.shutdown();
  }

  private shutdown(): Promise<void> {
    this.closing ??= this.teardown();
    return this.closing;
  }

  private async teardown(): Promise<void> {
    this.stopSeeking();
    this.leave();
    await this.promotion?.catch(() => undefined);
    const leader = this.state.kind === "leader" ? this.state.leader : undefined;
    this.state = { kind: "closed" };
    // The leader's close fences the store's deferred sync and runs its shutdown checkpoint; its
    // failure is what the close request answers, after the rest of the worker is torn down.
    const closed = await leader?.close().then(
      () => undefined,
      (error: unknown) => ({ error }),
    );
    this.rejectAll(new EmbeddedClosedError("ConvexEmbeddedClient has been closed."));
    this.unlead();
    this.control?.close();
    this.inbox?.close();
    // A page that asked to close ends this worker once it has the answer: the lease it watches
    // for this worker's death must not drop before the answer reaches it.
    if (this.closeRequestId !== undefined) {
      this.post(
        closed === undefined
          ? { id: this.closeRequestId, op: "result" }
          : { error: serializeError(closed.error), id: this.closeRequestId, op: "result" },
      );
      return;
    }
    this.lease.resolve();
    this.global.close?.();
  }

  private pair(workerId: string): string {
    return channelName(this.scope, `worker:${workerId}`);
  }

  private peer(name: string): Peer {
    return new Peer(this.channels.open(name));
  }

  private listen(name: string): Peer {
    return new Peer(this.channels.open(name), { foreign: this.foreign, message: this.message });
  }

  /** Runs `held` once the named worker's lock is free: at once for a stranger, at its death for a peer. */
  private hold(workerId: string, held: () => unknown): Promise<void> {
    const acquired = Promise.withResolvers<void>();
    void this.locks
      .request(workerName(this.scope, workerId), async () => {
        acquired.resolve();
        await held();
      })
      .catch((error: unknown) => acquired.reject(error));
    return acquired.promise;
  }

  /** Watches the named worker's lock, so its death reaches `gone`. */
  private watch(workerId: string, gone: () => void): void {
    void this.hold(workerId, gone).catch(() => undefined);
  }
}

/**
 * The storage runtime over the bundled application. Everything it needs starts at once: the
 * runtime and application chunks, the module (the page's, or one compiled here), and the store's
 * files, whose names the artifact's sidecar lists.
 */
async function openBundledRuntime(
  request: InitRequest,
  post: (response: WorkerResponse) => void,
  handed: Promise<ProgramImage | undefined>,
): Promise<Worker> {
  const program =
    request.compiling === true
      ? handed.then((image) =>
          image === undefined
            ? Program.open()
            : new Program(image.module, image.streamed, image.metadata),
        )
      : Program.open();
  program.catch(() => undefined);
  const opfs = new Opfs();
  const acquired = request.storagePath.startsWith(":memory:")
    ? undefined
    : Program.metadata().then(({ files }) => opfs.database(request.storagePath, files));
  acquired?.catch(() => undefined);
  // Convex refuses to run functions on a page unless this flag is set on its window.
  Reflect.set(globalThis, "__convexAllowFunctionsInBrowser", true);
  const embedded = import("virtual:convex-embedded");
  embedded.catch(() => undefined);
  const { Worker } = await import("../runtime");
  return Worker.init(request, post, { embedded, program, cell: { opfs, acquired } });
}

function requiredLockManager(): LockManagerLike {
  const locks = typeof navigator === "undefined" ? undefined : navigator.locks;
  if (!locks || typeof locks.request !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient browser runtime requires Web Locks support.",
    );
  }
  return locks;
}

function assertRuntimeCapabilities(): void {
  const global = typeof self === "undefined" ? undefined : self;
  const scope = globalValue("DedicatedWorkerGlobalScope");
  if (
    typeof scope !== "function" ||
    !(global instanceof scope) ||
    typeof globalValue("Worker") !== "function"
  ) {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient browser runtime requires Dedicated Worker support.",
    );
  }
  if (typeof globalValue("BroadcastChannel") !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient browser runtime requires BroadcastChannel support.",
    );
  }
  if (
    globalValue("crossOriginIsolated") !== true ||
    typeof globalValue("SharedArrayBuffer") !== "function"
  ) {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient browser storage requires cross-origin isolation and SharedArrayBuffer support.",
    );
  }
}

function globalValue(name: string): unknown {
  const value: unknown = Reflect.get(globalThis, name);
  return value;
}

function toError(error: unknown): Error {
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_RUNTIME", String(error));
}

function indeterminateMutation(): Error {
  return new IndeterminateMutationError(
    "The mutation was accepted but its result was lost during a runtime ownership change.",
  );
}

function indeterminate(): Error {
  const error = new EmbeddedError(
    "EMBEDDED_RUNTIME",
    "The browser operation may have completed before browser runtime ownership changed; Embedded will not execute it again.",
  );
  error.name = "ConvexEmbeddedOperationIndeterminateError";
  return error;
}

// `route` only decides where a call runs; a subscription or hint frame is idempotent, while an
// auth answer belongs to the leader that asked.
function replaySafe(request: WorkerRequest): boolean {
  if (request.op === "reset") return true;
  if (request.op !== "call") return request.op !== "auth";
  return request.path === "route" || REPLAY_SAFE.has(request.path);
}
