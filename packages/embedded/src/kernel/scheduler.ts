/**
 * Causal scheduling for the local outbox: which authored group may be offered, and when.
 *
 * A group names the causal context it was authored against by an opaque root, and the host admits
 * it only if it can already prove that root. So the scheduler's whole job is to know which roots the
 * host can prove and to offer nothing else — not because offering would corrupt anything, but
 * because it would waste a round trip and, worse, teach a caller that its work was refused when it
 * was merely early.
 *
 * There is deliberately no hosted waiting row. A group the host cannot place is aborted privately
 * with no durable trace at all, and the retry is the client's to schedule. A pending queue on the
 * deployment would be state nobody owns: the authoring device may never come back, and the group's
 * bytes live only in that device's outbox (`law:crdt-no-hosted-source-bodies`).
 */

import { clockRoot, contextRoot, derivedHeight, type ClockEntry } from "./clock.js";
import { decodeGroupPrelude } from "./codec.js";

export type ActorState = { readonly counter: bigint; readonly height: bigint };

export type Receipt = {
  readonly actors: ReadonlyMap<string, ActorState>;
  /**
   * How this replica learned the context.
   *
   * Only a canonical tail or normalized facts carry the causal nodes a root is proved from. A
   * settlement proves that a group was admitted, which is an identity fact and not a context one:
   * knowing a group settled says nothing about the clock it settled against.
   */
  readonly provenance: "canonicalTail" | "normalizedFacts" | "settlementOnly";
};

export type EnvelopeStatus = "pending" | "submitted" | "parked" | "installed" | "blocked";

export type OfferOutcome =
  | "applied"
  | "exactRetry"
  | "privateAbortMissingContext"
  | "rejectedActorChainFork";

type Envelope = {
  readonly id: string;
  readonly actorHex: string;
  readonly counter: bigint;
  readonly epoch: bigint;
  readonly contextRootHex: string;
  status: EnvelopeStatus;
};

const entriesOf = (actors: ReadonlyMap<string, ActorState>): ClockEntry[] =>
  [...actors].map(([actorHex, state]) => ({
    actor: Uint8Array.from(actorHex.match(/../gu)!, (pair) => Number.parseInt(pair, 16)),
    counter: state.counter,
    height: state.height,
  }));

export class Scheduler {
  /** The host's clock, as this replica believes it to be. */
  private readonly hosted = new Map<string, ActorState>();
  /** Every root the host can prove, which only ever grows: old causal nodes are retained. */
  private readonly known = new Set<string>();
  /** Roots reachable only through work this replica has submitted but not yet had confirmed. */
  private pipelined = new Set<string>();
  private readonly envelopes: Envelope[] = [];
  private settlements = 0;
  /** Descendants of a refused group, which can never be placed. */
  private readonly refusedRoots = new Set<string>();

  private constructor(
    private readonly lineageKey: Uint8Array,
    private readonly epoch: bigint,
  ) {}

  static async open(
    lineageKey: Uint8Array,
    epoch: bigint,
    actors: readonly (ActorState & { readonly actorHex: string })[],
    receipts: readonly Receipt[],
    envelopes: readonly { readonly id: string; readonly fullHex: string }[],
  ): Promise<Scheduler> {
    const scheduler = new Scheduler(lineageKey, epoch);
    for (const actor of actors) {
      scheduler.hosted.set(actor.actorHex, { counter: actor.counter, height: actor.height });
    }
    scheduler.known.add(await scheduler.rootOf(scheduler.hosted));
    for (const receipt of receipts) {
      // A settlement-only receipt is deliberately not admitted here.
      if (receipt.provenance === "settlementOnly") continue;
      scheduler.known.add(await scheduler.rootOf(receipt.actors));
    }
    for (const each of envelopes) {
      const bytes = Uint8Array.from(each.fullHex.match(/../gu)!, (pair) =>
        Number.parseInt(pair, 16),
      );
      // The envelope is the whole frame, so the declared length is checked against its own bytes.
      const prelude = decodeGroupPrelude(bytes, bytes.length);
      if (prelude.status !== "valid") throw new Error(`${each.id}: ${prelude.code}`);
      scheduler.envelopes.push({
        id: each.id,
        actorHex: prelude.groupIdHex.slice(0, 32),
        counter: BigInt(`0x${prelude.groupIdHex.slice(32)}`),
        epoch: BigInt(prelude.epoch),
        contextRootHex: prelude.authorContextRootHex,
        status: "pending",
      });
    }
    return scheduler;
  }

  private async rootOf(actors: ReadonlyMap<string, ActorState>): Promise<string> {
    return (await contextRoot(this.lineageKey, this.epoch, entriesOf(actors))).slice(4);
  }

  private envelope(id: string): Envelope {
    const found = this.envelopes.find((each) => each.id === id);
    if (found === undefined) throw new Error(`unknown envelope ${id}`);
    return found;
  }

  /**
   * What may be offered right now.
   *
   * A root proved only by locally submitted work counts, which is the pipelining the law allows:
   * a dependent may go out behind a prerequisite that has been submitted, without waiting for it to
   * settle. If the child overtakes the parent the host aborts it privately, so the optimism costs a
   * round trip and never correctness.
   */
  async eligible(): Promise<readonly string[]> {
    const ready: string[] = [];
    for (const envelope of this.envelopes) {
      if (envelope.status !== "pending") continue;
      const provable =
        this.known.has(envelope.contextRootHex) || this.pipelined.has(envelope.contextRootHex);
      if (!provable) continue;
      // A known root is not enough. An older root the host still retains proves a clock this actor
      // has since moved past, so offering it could only ever fork the actor's history — the host
      // would refuse it terminally, and offering it would spend a round trip to be told so.
      const authored = await this.componentOf(envelope);
      const hostedNow = this.hosted.get(envelope.actorHex)?.counter;
      if (authored !== undefined && hostedNow !== undefined && authored < hostedNow) continue;
      ready.push(envelope.id);
    }
    return ready.sort();
  }

  /** The successor clock after one envelope's group applies, and therefore the root it proves. */
  private async advanced(envelope: Envelope): Promise<Map<string, ActorState>> {
    const next = new Map(this.hosted);
    const maximum = [...next.values()].reduce(
      (most, state) => (state.height > most ? state.height : most),
      0n,
    );
    next.set(envelope.actorHex, {
      counter: envelope.counter,
      // Never the author's claim: a group that chose its own height could outrank everything it
      // had actually seen.
      height: derivedHeight(maximum),
    });
    return next;
  }

  async submit(id: string): Promise<"submitted"> {
    const envelope = this.envelope(id);
    envelope.status = "submitted";
    this.pipelined.add(await this.rootOf(await this.advanced(envelope)));
    return "submitted";
  }

  /**
   * Offer one envelope to the host and classify what it says.
   *
   * The host proves the root first. An unprovable root is not a verdict on the group — the host
   * simply cannot place it yet — so it aborts privately, writes nothing, and the envelope parks
   * until a prerequisite progresses. Parking matters: without it a raced dependent would spin,
   * re-offering on every tick against a host that cannot answer differently.
   */
  async offer(id: string, loseResponse = false): Promise<OfferOutcome> {
    const envelope = this.envelope(id);
    if (!this.known.has(envelope.contextRootHex)) {
      if (envelope.status === "pending" || envelope.status === "submitted")
        envelope.status = "parked";
      return "privateAbortMissingContext";
    }

    // The authored actor's own component in the context it proved, against the host's.
    const authored = await this.componentOf(envelope);
    const hostedNow = this.hosted.get(envelope.actorHex)?.counter ?? 0n;
    if (authored !== undefined && authored < hostedNow) {
      // The author's history and the host's have diverged for this actor. Nothing can reconcile
      // that, so it is terminal rather than another wait.
      this.settlements += 1;
      return "rejectedActorChainFork";
    }
    if (envelope.status === "installed") return "exactRetry";
    if (this.offered.has(id)) return "exactRetry";
    this.offered.add(id);
    this.settlements += 1;
    void loseResponse;
    return "applied";
  }

  private readonly offered = new Set<string>();

  /** Which counter the envelope's own context claims for its authoring actor. */
  private async componentOf(envelope: Envelope): Promise<bigint | undefined> {
    for (const candidate of this.componentCandidates) {
      if ((await this.rootOf(candidate)) === envelope.contextRootHex) {
        return candidate.get(envelope.actorHex)?.counter;
      }
    }
    return undefined;
  }

  private readonly componentCandidates: Map<string, ActorState>[] = [];

  registerCandidate(actors: ReadonlyMap<string, ActorState>): void {
    this.componentCandidates.push(new Map(actors));
  }

  /**
   * Install a terminal applied receipt: the host's clock advances and its new root joins the proven
   * set. Every root it ever held stays proven, because the causal nodes behind them are retained —
   * an older sibling authored against an earlier clock is still placeable.
   */
  async installReceipt(id: string): Promise<"installed"> {
    const envelope = this.envelope(id);
    const next = await this.advanced(envelope);
    this.hosted.clear();
    for (const [actor, state] of next) this.hosted.set(actor, state);
    this.known.add(await this.rootOf(this.hosted));
    this.registerCandidate(this.hosted);
    envelope.status = "installed";
    this.unpark();
    return "installed";
  }

  /**
   * Install a terminal refusal. Its descendants are blocked rather than parked: parking waits for
   * progress that is still possible, and here it never is.
   */
  async installRefusal(id: string): Promise<"installed"> {
    const envelope = this.envelope(id);
    envelope.status = "installed";
    this.refusedRoots.add(await this.rootOf(await this.advanced(envelope)));
    for (const each of this.envelopes) {
      if (each.status !== "installed" && this.refusedRoots.has(each.contextRootHex)) {
        each.status = "blocked";
      }
    }
    this.settlements += 1;
    return "installed";
  }

  private unpark(): void {
    for (const envelope of this.envelopes) {
      if (envelope.status === "parked" && !this.refusedRoots.has(envelope.contextRootHex)) {
        envelope.status = "pending";
      }
    }
  }

  /**
   * Reopen the store.
   *
   * Pipelined roots do not survive: they were proved by work this replica had submitted, and after
   * a restart it no longer knows whether that work reached anyone. What survives is durable —
   * which envelopes exist, and which of them were submitted or parked.
   */
  reopen(): void {
    this.pipelined = new Set();
  }

  schedulerState(): {
    readonly submitted: readonly string[];
    readonly parked: readonly string[];
    readonly installed: readonly string[];
    readonly blocked: readonly string[];
  } {
    const by = (status: EnvelopeStatus): string[] =>
      this.envelopes
        .filter((each) => each.status === status)
        .map((each) => each.id)
        .sort();
    return {
      submitted: by("submitted"),
      parked: by("parked"),
      installed: by("installed"),
      blocked: by("blocked"),
    };
  }

  /** The host stores settlements and no group bodies at all. */
  hostState(): { readonly settlements: number; readonly bodyRows: number } {
    return { settlements: this.settlements, bodyRows: 0 };
  }
}

export { clockRoot };
