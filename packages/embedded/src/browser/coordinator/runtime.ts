import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
  storeReopen,
  asError,
} from "../../lib/error";
import { BundleIdentity, runtimeScope } from "../../worker/identity";
import {
  deserializeError,
  serializeError,
  type Held,
  type InitRequest,
  type ProgramImage,
  type RuntimeIdentity,
  type Term,
  type WorkerRequest,
  type WorkerResponse,
} from "../../worker/protocol";
import type { Worker } from "../../worker/runtime";
import type { Leader, RunnerState } from "../../worker/leader";
import { Peer } from "./peer";
import {
  compareFence,
  channelName,
  fence as canonicalFence,
  sameTerm,
  storeName,
  workerName,
  type BroadcastChannelLike,
  type LockManagerLike,
  type Message,
} from "./protocol";
import type { Failover, Leave, Receipt } from "../../../../../docs/spec/runtime/tabs.yaml";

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

/**
 * Where the worker is: seeking its scope's leader; attaching to a term, then following it, holding
 * its requests (`reset`) once that term's leader said a reset ends it; promoted, its store opening
 * under a new term until `promotion` settles, which for a reset's wipe (`erase`) first awaits the
 * old leader's close; leading, behind the door it listens on; fenced by a close, which every close
 * request awaits until `done` settles; or closed, with what the leader's close failed with.
 */
type State =
  | { kind: "unled" }
  | { kind: "asked"; term: Term; reset: boolean }
  | { kind: "follower"; term: Term; reset: boolean }
  | { kind: "promoted"; promotion: Promise<void>; erase: boolean }
  | { kind: "leader"; leader: Leader; door: Peer; promotion: Promise<void>; erase: boolean }
  | { kind: "fenced"; done: Promise<void>; requests: number[] }
  | { kind: "closed"; error: unknown };

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;

declare const self: WorkerGlobalLike | undefined;
declare const navigator: { locks?: LockManagerLike } | undefined;

/**
 * One worker's coordination: it seeks the leader of its storage scope, follows it or is promoted
 * to it, and carries every page request to whichever runtime owns the store. The page's runner
 * id names the worker across the scope, since one worker serves one runner. A worker is a pipe:
 * it keeps what its page asked and has not settled, carries it to each term it attaches to, and
 * the leader's core judges every carried request (`crates/kernel/src/scope.rs`).
 */
export class Coordinator {
  state: State = { kind: "unled" };
  private readonly identity: RuntimeIdentity;
  private readonly scope: string;
  private readonly workerId: string;
  private readonly runner: RunnerState;
  /** The page's requests not settled yet, `sent` once a term was handed them. */
  private readonly pending = new Map<number, Held>();
  /** Every watch the page holds open, which each next term is handed. */
  private readonly watches = new Map<number, WatchOpen>();
  /** The token source the page set last, which each next term is handed. */
  private install: Held | undefined;
  /** The page's provider held the replication session when a leader last named its holder. */
  private held = false;
  /** The page's init until it is answered, either way. */
  private reply: PromiseWithResolvers<void> | undefined = Promise.withResolvers<void>();
  private readonly lease = Promise.withResolvers<void>();
  /** The module the owner page compiled, once its `program` frame arrives. */
  private readonly program = Promise.withResolvers<ProgramImage | undefined>();
  /** Whether the page compiles the module and posts it after its init. */
  private readonly compiling: boolean;
  /** Settles once this worker holds its own lock, which its followers watch for its death. */
  private leased: Promise<void> | undefined;
  /** Settles once this worker holds its scope's store lock, which it keeps until it ends. */
  private stored: Promise<void> | undefined;
  /** The newest fence this worker heard, which a fence it writes rises above. */
  private floor: string | undefined;
  private control: Peer | undefined;
  /** This worker's pair with its leader. */
  private inbox: Peer | undefined;
  /** Every lock request this coordinator queues: a request outlives the coordinator unless aborted. */
  private readonly queued = new AbortController();
  /** The newest term whose leader let go of this worker ({@link Leave}). */
  private released: Term | undefined;
  private parting: { term: Term; done: PromiseWithResolvers<void> } | undefined;

  /**
   * The store's worker entry, which a page starts only once it holds storage ({@link Failover}):
   * the page's `init` frame opens the coordinator, every later one reaches it.
   */
  static open(
    bundle: BundleIdentity,
    runtime: OpenRuntime,
    remove: (path: string) => Promise<void>,
  ): void {
    const global: WorkerGlobalLike = typeof self === "undefined" ? {} : self;
    // A shared chunk imports back into the worker entry, so a dev server that serves the entry
    // under a worker query evaluates it twice; the handler that opened first keeps the realm.
    if (global.onmessage) return;
    const entry = new Entry((init) => {
      assertRuntimeCapabilities();
      return new Coordinator(
        init,
        bundle,
        global,
        requiredLockManager(),
        requiredChannels(),
        runtime,
        remove,
      );
    });
    global.onmessage = ({ data: request }) => entry.receive(request, global);
  }

  /**
   * One frame of a page to the coordinator its `init` opened, answering the coordinator that
   * serves the page from now: a follower page's own runs in the page, a store's in its worker.
   */
  static receive(
    coordinator: Coordinator | undefined,
    request: WorkerRequest,
    global: WorkerGlobalLike,
    open: (request: InitRequest) => Coordinator,
  ): Coordinator | undefined {
    const answer = (id: number, error: Error) =>
      global.postMessage?.({ error: serializeError(error), id, op: "result" });
    if (request.op === "init") {
      if (coordinator) {
        answer(
          request.id,
          new EmbeddedInvariantError("Convex embedded worker is already initialized."),
        );
        return coordinator;
      }
      try {
        const opened = open(request);
        void opened.start();
        return opened;
      } catch (error) {
        answer(request.id, asError(error));
        return undefined;
      }
    }
    if (!coordinator) {
      if (request.op === "depart") global.close?.();
      else
        answer(
          request.id,
          new EmbeddedInvariantError(
            `Convex embedded worker has not been initialized for ${request.op}.`,
          ),
        );
      return undefined;
    }
    coordinator.handle(request);
    return coordinator;
  }

  constructor(
    private readonly init: InitRequest,
    bundle: BundleIdentity,
    private readonly global: WorkerGlobalLike,
    private readonly locks: LockManagerLike,
    private readonly channels: Channels,
    private readonly runtime: OpenRuntime,
    /** Deletes the scope's store once no worker holds it: its OPFS files in a browser. */
    private readonly remove: (path: string) => Promise<void>,
  ) {
    if (!init.identity)
      throw new EmbeddedInvariantError("ConvexEmbeddedClient did not send runtime identity.");
    bundle.admit(init.identity);
    this.identity = init.identity;
    this.scope = runtimeScope(init.identity);
    this.workerId = init.runnerId;
    this.compiling = init.compiling === true;
    this.floor = init.floor;
    this.runner = {
      client: init.client,
      generation: init.generation,
      attach: { kind: "unattached", gone: new AbortController() },
      hidden: init.hidden === true,
      id: this.workerId,
      observed: false,
      post: (response) => this.answer(response),
      remoteConfigured: init.remote !== undefined,
      landing: new Map(),
      framing: new Map(),
      watches: new Map(),
      sessions: 0,
      observers: { peers: 0, keys: 0 },
    };
    this.reply?.promise.catch(() => undefined);
    for (const held of init.carried ?? []) {
      if (held.request.op === "install") this.install = held;
      this.pending.set(held.request.id, held);
    }
  }

  /** Resolves once the page's init is answered, either way. */
  async start(): Promise<void> {
    const answered = this.reply?.promise;
    try {
      this.control = this.listen(channelName(this.scope, "control"));
      this.inbox = this.listen(this.pair(this.workerId));
      this.leased = this.hold(this.workerId, () => this.lease.promise);
      if (this.init.storageOwner !== false) void this.promote().catch((error) => this.fail(error));
      await this.leased;
      this.post({ op: "leased" });
      this.seek();
      await answered;
    } catch (error) {
      this.fail(error);
    }
  }

  handle(request: WorkerRequest): void {
    switch (request.op) {
      case "close":
        this.acknowledge(request.acknowledged);
        return this.close(request.id);
      case "init":
        return this.refuse(
          request.id,
          new EmbeddedInvariantError("Convex embedded worker is already initialized."),
        );
      case "program":
        return this.program.resolve(request.program);
      case "depart":
        this.acknowledge(request.acknowledged);
        return this.depart();
      case "keep":
        return this.keep(request.mutationIds, request.client);
    }
    const { state } = this;
    if (state.kind === "fenced" || state.kind === "closed")
      return this.refuse(request.id, new EmbeddedClosedError());
    if (
      request.op === "reset" &&
      ((state.kind === "promoted" && state.erase) || state.kind === "leader")
    ) {
      this.wipes(request.id);
      return;
    }
    // A follower's page asks the leader it follows; the runner this worker leads with must
    // remember the answer, since a promotion attaches it to a leader that never heard it.
    if (request.op === "observe") this.runner.observed = request.spans;
    if (request.op === "visibility") this.runner.hidden = !request.visible;
    if (request.op === "watch.open") this.watches.set(request.watchId, request);
    if (request.op === "watch.close") {
      this.watches.delete(request.watchId);
      for (const [id, { request: open }] of this.pending) {
        if (open.op !== "watch.open" || open.watchId !== request.watchId) continue;
        this.pending.delete(id);
        this.post({ id, op: "result" });
      }
    }
    const held: Held = { request, sent: false };
    if (request.op === "install") this.install = held;
    this.pending.set(request.id, held);
    if (this.state.kind === "leader") {
      held.sent = true;
      this.state.leader.handle(this.runner, request);
    } else if (this.state.kind === "follower" && !this.state.reset) this.forward(held);
  }

  private wipes(id: number): void {
    this.pending.delete(id);
    void this.erase().then(
      () => this.post({ id, op: "result" }),
      (error: unknown) => this.refuse(id, asError(error)),
    );
  }

  /**
   * Deletes the store and opens it again under a new term. Followers hold their requests from
   * the `erase` frame until they attach to that term, and a reset asked meanwhile joins this
   * one. Closing the leader releases its OPFS handles, the only ones any worker of the scope holds.
   */
  private erase(): Promise<void> {
    const { state } = this;
    if ((state.kind === "promoted" || state.kind === "leader") && state.erase)
      return state.promotion;
    if (state.kind === "fenced" || state.kind === "closed")
      return Promise.reject(new EmbeddedClosedError());
    if (state.kind !== "leader")
      return Promise.reject(
        new EmbeddedInvariantError("Only the leader of a storage scope resets its store."),
      );
    const { leader } = state;
    this.control?.send({ op: "erase", term: leader.term });
    state.door.close();
    const promotion = this.wipe(leader).finally(() => {
      const { state } = this;
      if (state.kind === "leader" && state.promotion === promotion)
        this.state = { ...state, erase: false };
    });
    this.state = { kind: "promoted", promotion, erase: true };
    return promotion;
  }

  /** {@link Leave}: a close that fences the wipe awaits the old leader's close and the deletion. */
  private async wipe(leader: Leader): Promise<void> {
    try {
      await leader.close().catch((error: unknown) => {
        if (!storeReopen(error)) throw error;
      });
      await this.remove(this.init.storagePath);
      if (this.state.kind === "promoted") await this.becomeLeader();
    } catch (error) {
      if (this.state.kind !== "fenced" && this.state.kind !== "closed") this.dead(asError(error));
      throw error;
    }
  }

  /**
   * The page is leaving. A leader closes every store file's handle in this task, then ends as a
   * close does, its store lock released once its teardown has run; a promotion under way closes
   * its files in that teardown. WebKit can grant a lock of a worker it ends before that worker's
   * handles have closed (`Opfs`), so the next owner is granted the store only after its files
   * closed. A page that leaves before this frame is handled ends the worker unclosed, and the next
   * owner may meet `StoreHeldError`.
   */
  private depart(): void {
    if (this.state.kind === "leader") this.state.leader.runtime.drop();
    void this.shutdown();
  }

  /**
   * The page let go of this coordinator as a worker's end does: it leaves its term as a close
   * does, and its own lock goes once that is told, or at once after a close it answered.
   */
  stop(): void {
    void this.shutdown().finally(() => {
      this.lease.resolve();
      this.global.close?.();
    });
  }

  private post(response: WorkerResponse): void {
    this.global.postMessage?.(response);
  }

  private refuse(id: number, error: Error): void {
    this.post({ error: serializeError(error), id, op: "result" });
  }

  private answer(response: WorkerResponse): void {
    this.note(response);
    this.post(response);
  }

  /** What the page is answered in `response`: the requests it settles, and who holds the session. */
  private note(response: WorkerResponse): void {
    if (response.op === "frames") for (const frame of response.frames) this.note(frame);
    if (response.op === "result") this.pending.delete(response.id);
    if (response.op === "owner" && response.runner !== undefined)
      this.held = response.runner === this.workerId;
  }

  /**
   * {@link Receipt}: what a frame this worker answers itself acknowledges; the leader's runner
   * reads the rest from the frame it runs.
   */
  private acknowledge(mutationIds: string[] | undefined): void {
    if (mutationIds === undefined) return;
    if (this.state.kind === "leader") this.state.leader.acknowledge(this.workerId, mutationIds);
    else if (this.state.kind === "follower" || this.state.kind === "asked")
      this.inbox?.send({
        mutationIds,
        op: "ack",
        term: this.state.term,
        workerId: this.workerId,
      });
  }

  private keep(mutationIds: string[], client: string | undefined): void {
    if (this.state.kind === "leader") this.state.leader.keep(this.workerId, mutationIds, client);
    else if (this.state.kind === "follower" || this.state.kind === "asked")
      this.inbox?.send({
        mutationIds,
        op: "keep",
        term: this.state.term,
        workerId: this.workerId,
        ...(client === undefined ? {} : { client }),
      });
  }

  private forward(held: Held): void {
    if (this.state.kind !== "follower") return;
    held.sent = true;
    this.inbox?.send({
      op: "request",
      request: held.request,
      term: this.state.term,
      workerId: this.workerId,
    });
  }

  /**
   * What a term this worker attaches to is handed: the token source the page set, every watch it
   * holds open and every request it has not settled, each once and in that order. From then on
   * each counts as sent.
   */
  private carry(): Held[] {
    const carried: Held[] = [];
    const install = this.install;
    const asked = Array.from(this.pending.values());
    const cut = asked.findIndex(({ request, sent }) => request.op === "reset" && !sent);
    const due = cut < 0 ? asked : asked.slice(0, cut);
    const waiting = install !== undefined && !this.pending.has(install.request.id);
    if (install !== undefined && waiting) carried.push(install);
    for (const open of this.watches.values())
      if (!this.pending.has(open.id)) carried.push({ request: open, sent: false });
    for (const held of due) carried.push({ ...held });
    if (install !== undefined && (waiting || due.includes(install))) install.sent = true;
    for (const held of due) held.sent = true;
    return carried;
  }

  private settleAll(error: unknown): void {
    for (const [id, { request, sent }] of this.pending) {
      const mutation = request.op === "call" && request.path === "mutation";
      const settle = sent && mutation ? indeterminateMutation() : error;
      this.post({ error: serializeError(settle), id, op: "result" });
    }
    this.pending.clear();
    const answers = Array.from(this.watches.values(), ({ watchId }) => ({
      error: serializeError(error),
      watchId,
    }));
    if (answers.length > 0) this.post({ answers, op: "watches" });
    this.watches.clear();
  }

  /** Whether a frame under `term` is of the term this worker follows or attaches to. */
  private current(term: Term): boolean {
    return (
      (this.state.kind === "follower" || this.state.kind === "asked") &&
      sameTerm(term, this.state.term)
    );
  }

  /** Whether a frame under `term` reaches this worker's leader, of its own term. */
  private leading(term: Term): Leader | undefined {
    return this.state.kind === "leader" && sameTerm(term, this.state.leader.term)
      ? this.state.leader
      : undefined;
  }

  private readonly message = (message: Message): void => {
    if (message.op === "erase") this.release(message.term);
    if (message.op === "ended" && message.workerId === this.workerId) {
      return this.release(message.term);
    }
    if (message.op === "rejected" && this.state.kind !== "asked") return this.release(message.term);
    if (this.state.kind === "fenced" || this.state.kind === "closed") return;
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
        const leader = this.leading(message.term);
        if (message.workerId === this.workerId || leader === undefined) return;
        if (message.request.op === "reset") {
          void this.erase().catch(() => undefined);
          return;
        }
        const runner = leader.runners.get(message.workerId);
        if (runner) leader.handle(runner, message.request);
        return;
      }
      case "ended": {
        const leader = this.leading(message.term);
        if (leader?.runners.has(message.workerId)) leader.ended(message.workerId);
        else if (leader !== undefined) this.end(message.workerId, leader.term);
        return;
      }
      case "ack":
        if (message.workerId !== this.workerId)
          this.leading(message.term)?.acknowledge(message.workerId, message.mutationIds);
        return;
      case "keep":
        if (message.workerId !== this.workerId)
          this.leading(message.term)?.keep(message.workerId, message.mutationIds, message.client);
        return;
      case "erase": {
        this.heard(message.term);
        const { state } = this;
        if ((state.kind === "asked" || state.kind === "follower") && this.current(message.term))
          this.state = { ...state, reset: true };
        return;
      }
      case "attached":
        if (this.state.kind !== "asked" || !sameTerm(message.term, this.state.term)) return;
        this.state = { kind: "follower", term: message.term, reset: false };
        for (const held of this.pending.values()) if (!held.sent) this.forward(held);
        this.started(message.localConfigured);
        this.post({ op: "attached" });
        return;
      case "rejected":
        if (this.state.kind !== "asked" || !sameTerm(message.term, this.state.term)) return;
        return this.fail(deserializeError(message.error));
      case "response":
        if (this.current(message.term)) this.answer(message.response);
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

  /** A term this worker heard: its fence is a floor, and a leader's core judges it. */
  private heard(term: Term): void {
    if (this.floor === undefined || compareFence(term.fence, this.floor) > 0) {
      this.floor = term.fence;
      this.post({ fence: term.fence, op: "fence" });
    }
    if (this.state.kind === "leader") this.state.leader.heard(term);
  }

  /**
   * A term's leader announced it: a worker attaches to it unless it follows that term or a newer
   * one, for a newer fence ends every term below it. One below a fence this worker heard is a
   * late frame of a deposed leader, and is dropped.
   */
  private lead(term: Term): void {
    if (term.leaderId === this.workerId) return;
    const stale = this.floor !== undefined && compareFence(term.fence, this.floor) < 0;
    this.heard(term);
    const { state } = this;
    if (stale || (state.kind !== "unled" && state.kind !== "asked" && state.kind !== "follower"))
      return;
    let reset = false;
    if (state.kind !== "unled") {
      if (compareFence(term.fence, state.term.fence) <= 0) return;
      reset = state.reset && term.leaderId === state.term.leaderId;
    }
    this.state = { kind: "asked", term, reset };
    // The attach is sent once: a leader holds its state before it opens the door and announces
    // its term, and this worker's pair was open before it heard the term, so the attach reaches
    // the leader and the answer reaches this worker. The term is left only when its leader's
    // lock or a newer term says so, however long the answer takes.
    this.watch(term.leaderId, () => {
      if (this.state.kind !== "asked" && this.state.kind !== "follower") return;
      if (this.state.term.leaderId !== term.leaderId) return;
      this.leave();
      this.seek();
    });
    this.knock({
      carried: this.carry(),
      client: this.init.client,
      generation: this.init.generation,
      held: this.held,
      hidden: this.runner.hidden,
      identity: this.identity,
      op: "attach",
      remote: this.init.remote,
      reset,
      storagePath: this.init.storagePath,
      term,
      workerId: this.workerId,
    });
  }

  private attach(message: Extract<Message, { op: "attach" }>): void {
    const leader = this.leading(message.term);
    if (message.workerId === this.workerId || leader === undefined) return;
    // A worker attaches once a term: a second handle on its pair would hand the leader every
    // request twice, and closing the first would drop those in flight.
    if (leader.runners.has(message.workerId)) return;
    const peer = this.listen(this.pair(message.workerId));
    let runner: RunnerState;
    try {
      runner = leader.admit(message, peer);
    } catch (error) {
      peer.send({ error: serializeError(error), op: "rejected", term: leader.term });
      peer.close();
      return;
    }
    void leader
      .attach(
        runner,
        message.carried,
        { carries: true, held: message.held, reset: message.reset },
        () => {
          this.watch(message.workerId, () => {
            if (this.state.kind === "leader" && this.state.leader === leader)
              this.end(message.workerId, leader.term);
          });
          peer.send({
            localConfigured: leader.runtime.runner.local.configured,
            op: "attached",
            term: leader.term,
          });
        },
      )
      .catch((error: unknown) => {
        peer.send({ error: serializeError(error), op: "rejected", term: leader.term });
        if (!leader.runners.has(message.workerId)) peer.close();
      });
  }

  /**
   * Asks for the scope's leader once on the control channel and then waits: a worker holds its
   * lock before it seeks, and a leader announces its term on the control channel this worker
   * already hears, so the leader's answer on this worker's pair or its `lead` reaches it without
   * a beacon. A leader of another build hears the same seek and fails the scope closed.
   */
  private seek(): void {
    if (this.state.kind !== "unled") return;
    this.control?.send({ op: "seek", workerId: this.workerId });
  }

  /** Posts at the door on a handle closed at once, so no later frame is handed to it. */
  private knock(message: Message): void {
    const door = this.peer(channelName(this.scope, "door"));
    door.send(message);
    door.close();
  }

  /** Back to seeking from an attach or a followed term. */
  private leave(): void {
    if (this.state.kind === "asked" || this.state.kind === "follower") {
      this.state = { kind: "unled" };
    }
  }

  private promote(): Promise<void> {
    const { state } = this;
    if (state.kind === "promoted" || state.kind === "leader") return state.promotion;
    if (state.kind === "fenced" || state.kind === "closed")
      return Promise.reject(new EmbeddedClosedError());
    // `becomeLeader` reads the state only after its first await, by which this is the state.
    const promotion = this.becomeLeader();
    this.state = { kind: "promoted", promotion, erase: false };
    return promotion;
  }

  /** Opens the store under a new term and leads it, unless a close fenced the promotion first. */
  private async becomeLeader(): Promise<void> {
    // The store opens while this worker's own lock is granted; only the announcement below waits
    // for the lock its followers watch.
    const [lease, opened] = await Promise.allSettled([
      this.leased,
      this.store().then(() =>
        this.runtime(
          { ...this.init, compiling: this.compiling },
          (response) => this.post(response),
          this.program.promise,
        ),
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
      // A store that lost its fences (a reset one, or one in memory that went with its leader)
      // counts from zero again; every term this worker heard is a floor the new one rises above.
      const fence = canonicalFence(
        await runtime.store.scope.fence.write(this.floor, this.workerId),
      );
      if (fence === undefined) {
        throw new EmbeddedInvariantError("Browser storage returned a non-canonical leader fence.");
      }
      // The local modules finish loading behind the fence's write; the page is answered
      // only once they have, so a module that fails to load still fails the open.
      await runtime.runner.local.ready;
      const term: Term = { fence, leaderId: this.workerId };
      // Imported here, so a following page's coordinator never loads the leader's code.
      const { Leader } = await import("../../worker/leader");
      const current = new Leader(
        runtime,
        term,
        { identity: this.identity, storagePath: this.init.storagePath },
        {
          dead: (error) => this.dead(error),
          attend: (client) => this.post({ client, op: "attend" }),
        },
      );
      leader = current;
      const { state } = this;
      if (state.kind !== "promoted") {
        await current.close();
        return;
      }
      const door = this.listen(channelName(this.scope, "door"));
      const { promotion, erase } = state;
      this.state = { kind: "leader", leader: current, door, promotion, erase };
      this.control?.send({ op: "lead", term });
      if (this.init.remote !== undefined) current.ensureRemote(this.init.remote);
      await current.attach(this.runner, this.carry(), {
        carries: true,
        held: this.held,
        reset: false,
      });
      this.started(runtime.runner.local.configured);
      this.post({ op: "attached" });
      const asked = Array.from(this.pending.values()).find(
        ({ request, sent }) => request.op === "reset" && !sent,
      );
      if (asked !== undefined) {
        asked.sent = true;
        this.wipes(asked.request.id);
      }
    } catch (error) {
      await (leader?.close() ?? runtime.close()).catch(() => undefined);
      const { state } = this;
      if (state.kind === "leader" && state.leader === leader) state.door.close();
      if (state.kind === "promoted" || (state.kind === "leader" && state.leader === leader))
        this.state = { kind: "unled" };
      throw error;
    }
  }

  private dead(error: Error): void {
    this.post({ error: serializeError(error), op: "terminal" });
    void this.shutdown();
  }

  private started(localConfigured: boolean): void {
    const { reply } = this;
    if (reply === undefined) return;
    this.reply = undefined;
    reply.resolve();
    this.post({ id: this.init.id, op: "result", result: localConfigured });
  }

  private fail(error: unknown): void {
    const { reply } = this;
    if (reply !== undefined) {
      this.reply = undefined;
      this.post({ error: serializeError(error), id: this.init.id, op: "result" });
      reply.reject(error);
    }
    this.settleAll(error);
    void this.shutdown();
  }

  /** The page's close: every one, first or later, is answered with the one close's outcome. */
  private close(id: number): void {
    void this.shutdown();
    const { state } = this;
    if (state.kind === "fenced") state.requests.push(id);
    else if (state.kind === "closed") this.result(id, state.error);
  }

  private shutdown(): Promise<void> {
    const { state } = this;
    if (state.kind === "fenced") return state.done;
    if (state.kind === "closed") return Promise.resolve();
    const requests: number[] = [];
    // `teardown` reads the state only after its first await, by which this fence is the state.
    const done = this.teardown(state, requests);
    this.state = { kind: "fenced", done, requests };
    return done;
  }

  /**
   * {@link Leave}: a promotion under way, a reset's wipe included, settles first, closing what it
   * opened and the old leader it replaces, so the worker never ends with the store's files open.
   */
  private async teardown(
    state: Exclude<State, { kind: "fenced" | "closed" }>,
    requests: number[],
  ): Promise<void> {
    const parting = this.part(state);
    if (state.kind === "promoted" || state.kind === "leader")
      await state.promotion.catch(() => undefined);
    if (state.kind === "leader") state.door.close();
    // The leader's close fences the store's deferred sync and runs its shutdown checkpoint; its
    // failure is what the close request answers, after the rest of the worker is torn down.
    const error =
      state.kind === "leader"
        ? await state.leader.close().then(
            () => undefined,
            (error: unknown) => error ?? new EmbeddedClosedError(),
          )
        : undefined;
    this.settleAll(new EmbeddedClosedError("ConvexEmbeddedClient has been closed."));
    this.control?.close();
    await parting;
    this.queued.abort();
    this.inbox?.close();
    this.state = { kind: "closed", error };
    // A page that asked to close ends this worker once it has the answer: the lease it watches
    // for this worker's death must not drop before the answer reaches it.
    if (requests.length > 0) {
      for (const id of requests) this.result(id, error);
      return;
    }
    this.lease.resolve();
    this.global.close?.();
  }

  private result(id: number, error: unknown): void {
    this.post(
      error === undefined
        ? { id, op: "result" }
        : { error: serializeError(error), id, op: "result" },
    );
  }

  /** {@link Leave} */
  private part(state: State): Promise<void> {
    if (state.kind !== "follower" && state.kind !== "asked") return Promise.resolve();
    const { term } = state;
    if (this.released !== undefined && sameTerm(this.released, term)) return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.parting = { done, term };
    const ended: Message = { op: "ended", term, workerId: this.workerId };
    if (state.kind === "follower") this.inbox?.send(ended);
    else this.knock(ended);
    return Promise.race([done.promise, this.hold(term.leaderId, () => undefined)]);
  }

  private release(term: Term): void {
    this.released = term;
    if (this.parting !== undefined && sameTerm(term, this.parting.term))
      this.parting.done.resolve();
  }

  /** {@link Leave} */
  private end(workerId: string, term: Term): void {
    const pair = this.peer(this.pair(workerId));
    pair.send({ op: "ended", term, workerId });
    pair.close();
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
      .request(workerName(this.scope, workerId), { signal: this.queued.signal }, async () => {
        acquired.resolve();
        await held();
      })
      .catch((error: unknown) => acquired.reject(error));
    return acquired.promise;
  }

  private store(): Promise<void> {
    if (this.stored !== undefined) return this.stored;
    const acquired = Promise.withResolvers<void>();
    void this.locks
      .request(storeName(this.scope), { signal: this.queued.signal }, async () => {
        acquired.resolve();
        await this.lease.promise;
      })
      .catch((error: unknown) => acquired.reject(error));
    this.stored = acquired.promise;
    return this.stored;
  }

  /** Watches the named worker's lock, so its death reaches `gone`. */
  private watch(workerId: string, gone: () => void): void {
    void this.hold(workerId, gone).catch(() => undefined);
  }
}

export function requiredLockManager(
  locks: LockManagerLike | undefined = typeof navigator === "undefined"
    ? undefined
    : navigator.locks,
): LockManagerLike {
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
}

export function requiredChannels(
  Channel: (new (name: string) => BroadcastChannelLike) | undefined = typeof BroadcastChannel ===
  "undefined"
    ? undefined
    : BroadcastChannel,
): Channels {
  if (typeof Channel !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "ConvexEmbeddedClient browser runtime requires BroadcastChannel support.",
    );
  }
  return { open: (name) => new Channel(name) };
}

function globalValue(name: string): unknown {
  const value: unknown = Reflect.get(globalThis, name);
  return value;
}

function indeterminateMutation(): Error {
  return new IndeterminateMutationError(
    "The mutation reached the store's leader but its result was lost during a runtime ownership change.",
  );
}

/** {@link Failover}: the store worker's entry, opened by its page's `init` frame. */
class Entry {
  private state: { kind: "unopened" } | { kind: "opened"; coordinator: Coordinator } = {
    kind: "unopened",
  };

  constructor(private readonly open: (request: InitRequest) => Coordinator) {}

  receive(request: WorkerRequest, global: WorkerGlobalLike): void {
    const opened = Coordinator.receive(
      this.state.kind === "opened" ? this.state.coordinator : undefined,
      request,
      global,
      this.open,
    );
    if (opened !== undefined) this.state = { kind: "opened", coordinator: opened };
  }
}
