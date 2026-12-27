import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
  storeReopen,
  asError,
} from "../../lib/error";
import { BundleIdentity, runtimeScope } from "../../worker/identity";
import { RuntimeIdentityMismatchError } from "../../worker/mismatch";
import { RELEASE } from "../../contract/wire";
import {
  deserializeError,
  encodeResult,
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
import { Release } from "./release";
import {
  compareFence,
  channelName,
  fence as canonicalFence,
  sameTerm,
  storeName,
  workerName,
  type BroadcastChannelLike,
  type Frame,
  type LockManagerLike,
  type Message,
} from "./protocol";
import type { Build, Failover, Leave, Receipt } from "../../../../../docs/spec/runtime/tabs.yaml";
import type {
  Compiled,
  Coordinated,
  Departed,
  Entered,
  Erased,
  Knocked,
  Leased,
  Promoted,
  Sought,
} from "../../../../../docs/spec/runtime/browser.yaml";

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

/** {@link Coordinated} {@link Build} */
type Said =
  | { mutationIds: string[]; op: "ack" }
  | { client?: string; mutationIds: string[]; op: "keep" }
  | { landed: number; op: "applied" };

type State =
  | { kind: "unled" }
  | { kind: "apart"; term?: Term }
  | { kind: "asked"; term: Term; reset: boolean }
  | { kind: "follower"; term: Term; reset: boolean }
  | { kind: "promoted"; promotion: Promise<void>; erase: boolean }
  | { kind: "leader"; leader: Leader; door: Peer; promotion: Promise<void>; erase: boolean }
  | { kind: "fenced"; done: Promise<void>; requests: number[] }
  | { kind: "closed"; error: unknown };

/** {@link Coordinated} */
type Reply = { kind: "owed"; settled: PromiseWithResolvers<void> } | { kind: "answered" };

/** {@link Leave} */
type Part =
  | { kind: "held" }
  | { kind: "released"; term: Term }
  | { kind: "left"; term: Term; done: PromiseWithResolvers<void> };

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;

declare const self: WorkerGlobalLike | undefined;
declare const navigator: { locks?: LockManagerLike } | undefined;

/** {@link Coordinated} */
export class Coordinator {
  state: State = { kind: "unled" };
  private readonly identity: RuntimeIdentity;
  private readonly scope: string;
  private readonly workerId: string;
  private readonly runner: RunnerState;
  /** {@link Coordinated} */
  private readonly pending = new Map<number, Held>();
  /** {@link Coordinated} */
  private readonly watches = new Map<number, WatchOpen>();
  /** {@link Coordinated} */
  private install: Held | undefined;
  /** {@link Coordinated} */
  private held = false;
  /** {@link Coordinated} */
  private reply: Reply = { kind: "owed", settled: Promise.withResolvers<void>() };
  private readonly lease = Promise.withResolvers<void>();
  /** {@link Compiled} */
  private readonly program = Promise.withResolvers<ProgramImage | undefined>();
  /** {@link Compiled} */
  private readonly compiling: boolean;
  /** {@link Leased} */
  private leased: Promise<void> | undefined;
  /** {@link Leased} */
  private stored: Promise<void> | undefined;
  /** {@link Sought} */
  private floor: string | undefined;
  private control: Peer | undefined;
  /** {@link Knocked} */
  private inbox: Peer | undefined;
  /** {@link Leased} */
  private readonly queued = new AbortController();
  /** {@link Leave} */
  private parted: Part = { kind: "held" };

  /** {@link Entered} */
  static open(
    bundle: BundleIdentity,
    runtime: OpenRuntime,
    remove: (path: string) => Promise<void>,
  ): void {
    const global: WorkerGlobalLike = typeof self === "undefined" ? {} : self;
    // docs/spec/runtime/browser.yaml, Entered
    if (global.onmessage) return;
    const entry = new Entry((init) => {
      ensureRuntimeCapabilities();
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

  /** {@link Entered} */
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
    /** {@link Erased} */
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
      ...(init.landed === undefined ? {} : { landed: init.landed }),
      id: this.workerId,
      observed: false,
      post: (response) => this.answer(response),
      remote: init.remote,
      landing: new Map(),
      framing: new Map(),
      watches: new Map(),
      observers: { peers: "off", keys: "off" },
    };
    if (this.reply.kind === "owed") this.reply.settled.promise.catch(() => undefined);
    for (const held of init.carried ?? []) {
      if (held.request.op === "install") this.install = held;
      this.pending.set(held.request.id, held);
    }
  }

  /** {@link Coordinated} */
  async start(): Promise<void> {
    const answered = this.reply.kind === "owed" ? this.reply.settled.promise : undefined;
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
        return this.result(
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
      case "applied":
        return this.applied(request.landed);
    }
    const { state } = this;
    if (state.kind === "fenced" || state.kind === "closed")
      return this.result(request.id, new EmbeddedClosedError());
    if (
      request.op === "reset" &&
      ((state.kind === "promoted" && state.erase) || state.kind === "leader")
    ) {
      this.wipes(request.id);
      return;
    }
    // docs/spec/runtime/browser.yaml, Coordinated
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
      (error: unknown) => this.result(id, asError(error)),
    );
  }

  /** {@link Erased} */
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

  /** {@link Erased} */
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

  /** {@link Departed} */
  private depart(): void {
    if (this.state.kind === "leader") this.state.leader.runtime.drop();
    void this.shutdown();
  }

  /** {@link Departed} */
  stop(): void {
    void this.shutdown().finally(() => {
      this.lease.resolve();
      this.global.close?.();
    });
  }

  private post(response: WorkerResponse): void {
    this.global.postMessage?.(response);
  }

  private answer(response: WorkerResponse): void {
    this.note(response);
    this.post(response);
  }

  /** {@link Coordinated} */
  private note(response: WorkerResponse): void {
    if (response.op === "frames") for (const frame of response.frames) this.note(frame);
    if (response.op === "result") this.pending.delete(response.id);
    if (response.op === "owner" && response.runner !== undefined)
      this.held = response.runner === this.workerId;
  }

  /** {@link Coordinated} {@link Receipt} */
  private acknowledge(mutationIds: string[] | undefined): void {
    if (mutationIds === undefined) return;
    if (this.state.kind === "leader") this.state.leader.acknowledge(this.workerId, mutationIds);
    else this.tell({ mutationIds, op: "ack" });
  }

  private keep(mutationIds: string[], client: string | undefined): void {
    if (this.state.kind === "leader") this.state.leader.keep(this.workerId, mutationIds, client);
    else this.tell({ mutationIds, op: "keep", ...(client === undefined ? {} : { client }) });
  }

  // docs/spec/runtime/kernel.yaml, Acked
  private applied(landed: number): void {
    this.runner.landed = landed;
    if (this.state.kind === "leader") this.state.leader.applied(this.workerId, landed);
    else this.tell({ landed, op: "applied" });
  }

  private tell(said: Said): void {
    if (this.state.kind === "follower" || this.state.kind === "asked")
      this.inbox?.send({ ...said, term: this.state.term, workerId: this.workerId });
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

  /** {@link Coordinated} */
  private carry(): Held[] {
    const carried: Held[] = [];
    const install = this.install;
    const asked = Array.from(this.pending.values());
    const cut = asked.findIndex(({ request, sent }) => request.op === "reset" && !sent);
    const due = cut < 0 ? asked : asked.slice(0, cut);
    const waiting = install !== undefined && !this.pending.has(install.request.id);
    // docs/spec/runtime/kernel.yaml, Admitted
    const first = install !== undefined && (waiting || due.includes(install)) ? install : undefined;
    if (first !== undefined && (waiting || first.sent) && first.request.op === "install")
      // docs/spec/runtime/kernel.yaml, Admitted
      first.request = {
        ...first.request,
        source: first.request.source === "none" ? "none" : "again",
      };
    if (first !== undefined) carried.push(waiting ? first : { ...first });
    for (const open of this.watches.values())
      if (!this.pending.has(open.id)) carried.push({ request: open, sent: false });
    for (const held of due) if (held !== first) carried.push({ ...held });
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

  /** {@link Sought} */
  private current(term: Term): boolean {
    return (
      (this.state.kind === "follower" || this.state.kind === "asked") &&
      sameTerm(term, this.state.term)
    );
  }

  /** {@link Sought} */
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
    if ((message.op === "rejected" || message.op === "apart") && this.state.kind !== "asked")
      return this.release(message.term);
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
      case "applied":
        if (message.workerId !== this.workerId)
          this.leading(message.term)?.applied(message.workerId, message.landed);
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
      case "apart":
        if (this.state.kind !== "asked" || !sameTerm(message.term, this.state.term)) return;
        return this.apart(message.release, message.term);
      case "response":
        if (this.current(message.term)) this.answer(message.response);
        return;
    }
  };

  /** {@link Build} */
  private readonly foreign = (frame: Frame): void => {
    if (frame.op === "seek" && this.state.kind === "leader")
      this.control?.send({ op: "lead", term: this.state.leader.term });
    const { kind } = this.state;
    if (frame.op === "lead" && (kind === "unled" || kind === "apart")) this.apart(frame.release);
  };

  /** {@link Build} */
  private apart(release: unknown, term?: Term): void {
    const held = term ?? (this.state.kind === "apart" ? this.state.term : undefined);
    this.state = held === undefined ? { kind: "apart" } : { kind: "apart", term: held };
    const theirs = Release.decode(release);
    const ours = Release.decode(RELEASE);
    const update = theirs !== undefined && ours !== undefined && theirs.later(ours);
    this.post({ frame: { protocol: update ? "update" : "tabs" }, op: "connection" });
  }

  /** {@link Sought} */
  private heard(term: Term): void {
    if (this.floor === undefined || compareFence(term.fence, this.floor) > 0) {
      this.floor = term.fence;
      this.post({ fence: term.fence, op: "fence" });
    }
    if (this.state.kind === "leader") this.state.leader.heard(term);
  }

  /** {@link Sought} */
  private lead(term: Term): void {
    if (term.leaderId === this.workerId) return;
    const stale = this.floor !== undefined && compareFence(term.fence, this.floor) < 0;
    this.heard(term);
    const { state } = this;
    if (
      stale ||
      (state.kind !== "unled" &&
        state.kind !== "apart" &&
        state.kind !== "asked" &&
        state.kind !== "follower")
    )
      return;
    let reset = false;
    if (state.kind === "apart" && state.term !== undefined) {
      if (compareFence(term.fence, state.term.fence) <= 0) return;
    }
    if (state.kind === "asked" || state.kind === "follower") {
      if (compareFence(term.fence, state.term.fence) <= 0) return;
      reset = state.reset && term.leaderId === state.term.leaderId;
    }
    // docs/spec/sync/upgrade.yaml, Tabs
    if (state.kind === "apart") this.post({ frame: { protocol: "current" }, op: "connection" });
    this.state = { kind: "asked", term, reset };
    // docs/spec/runtime/browser.yaml, Sought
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
      ...(this.runner.landed === undefined ? {} : { landed: this.runner.landed }),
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
    // docs/spec/runtime/browser.yaml, Knocked
    if (leader.runners.has(message.workerId)) return;
    const peer = this.listen(this.pair(message.workerId));
    let runner: RunnerState;
    try {
      runner = leader.admit(message, peer);
    } catch (error) {
      peer.send(
        error instanceof RuntimeIdentityMismatchError
          ? { op: "apart", release: RELEASE, term: leader.term }
          : { error: serializeError(error), op: "rejected", term: leader.term },
      );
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

  /** {@link Sought} */
  private seek(): void {
    if (this.state.kind !== "unled") return;
    this.control?.send({ op: "seek", workerId: this.workerId });
  }

  /** {@link Knocked} */
  private knock(message: Message): void {
    const door = this.peer(channelName(this.scope, "door"));
    door.send(message);
    door.close();
  }

  /** {@link Sought} */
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
    // docs/spec/runtime/browser.yaml, Promoted
    const promotion = this.becomeLeader();
    this.state = { kind: "promoted", promotion, erase: false };
    return promotion;
  }

  /** {@link Promoted} */
  private async becomeLeader(): Promise<void> {
    // docs/spec/runtime/browser.yaml, Promoted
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
      // docs/spec/runtime/browser.yaml, Promoted
      const fence = canonicalFence(
        await runtime.store.scope.fence.write(this.floor, this.workerId),
      );
      if (fence === undefined) {
        throw new EmbeddedInvariantError("Browser storage returned a non-canonical leader fence.");
      }
      // docs/spec/runtime/browser.yaml, Promoted
      await runtime.runner.local.ready;
      const term: Term = { fence, leaderId: this.workerId };
      // docs/spec/runtime/browser.yaml, Entered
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
      // docs/spec/sync/upgrade.yaml, Tabs
      this.post({ frame: { protocol: "current" }, op: "connection" });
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
    if (reply.kind === "answered") return;
    this.reply = { kind: "answered" };
    reply.settled.resolve();
    this.post({ id: this.init.id, op: "result", result: localConfigured });
  }

  private fail(error: unknown): void {
    const { reply } = this;
    if (reply.kind === "owed") {
      this.reply = { kind: "answered" };
      this.post({ error: serializeError(error), id: this.init.id, op: "result" });
      reply.settled.reject(error);
    }
    this.settleAll(error);
    void this.shutdown();
  }

  /** {@link Departed} */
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
    // docs/spec/runtime/browser.yaml, Departed
    const done = this.teardown(state, requests);
    this.state = { kind: "fenced", done, requests };
    return done;
  }

  /** {@link Departed} */
  private async teardown(
    state: Exclude<State, { kind: "fenced" | "closed" }>,
    requests: number[],
  ): Promise<void> {
    const parting = this.part(state);
    if (state.kind === "promoted" || state.kind === "leader")
      await state.promotion.catch(() => undefined);
    if (state.kind === "leader") state.door.close();
    // docs/spec/runtime/browser.yaml, Departed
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
    // docs/spec/runtime/browser.yaml, Departed
    if (requests.length > 0) {
      for (const id of requests) this.result(id, error);
      return;
    }
    this.lease.resolve();
    this.global.close?.();
  }

  private result(id: number, error: unknown): void {
    this.post(encodeResult(id, error));
  }

  /** {@link Leave} */
  private part(state: State): Promise<void> {
    if (state.kind !== "follower" && state.kind !== "asked") return Promise.resolve();
    const { term } = state;
    const { parted } = this;
    if (parted.kind === "released" && sameTerm(parted.term, term)) return Promise.resolve();
    const done = Promise.withResolvers<void>();
    this.parted = { kind: "left", done, term };
    const ended: Message = { op: "ended", term, workerId: this.workerId };
    if (state.kind === "follower") this.inbox?.send(ended);
    else this.knock(ended);
    return Promise.race([done.promise, this.hold(term.leaderId, () => undefined)]);
  }

  /** {@link Leave} */
  private release(term: Term): void {
    const { parted } = this;
    if (parted.kind === "left") {
      if (!sameTerm(term, parted.term)) return;
      parted.done.resolve();
    }
    this.parted = { kind: "released", term };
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

  /** {@link Leased} */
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

  /** {@link Leased} */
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

function ensureRuntimeCapabilities(): void {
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

/** {@link Entered} {@link Failover} */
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
