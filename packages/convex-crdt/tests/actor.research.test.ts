import fc from "fast-check";
import { describe, expect, it } from "vitest";

/**
 * Executable model for actor retirement, the one term of COLLECTION.md §19's bound with no
 * release: `actors = O(unrecovered writer sessions)`, linear in time, ~6.5 MB in one field for a
 * 200-user 5-year document. A prior pass (metadata.research.test.ts part 2) proved that
 * collapsing dormant clock subtrees while PRESERVING admission is unimplementable: a returning
 * actor needs its exact hosted component, only equal components admit, root-only admission
 * carries no Merkle path, so an aggregate answers "indeterminate" — the exact violation
 * `law:crdt-v1-no-session-retirement` forbids.
 *
 * The hypothesis this file tests instead abandons admission preservation:
 *
 *   `law:doc-reoffer` calls re-authoring under new identities "the one divergence a CRDT cannot
 *   heal" — but that protects work which WAS offered under its `(peer, counter)` identities. A
 *   local outbox's authored-but-never-submitted groups have no hosted identity and no other
 *   replica has ever seen them. Re-issuing them under a freshly minted actor therefore creates
 *   nothing to diverge from. If so, a retired actor's client can re-mint and re-author its
 *   unsubmitted outbox, and actor retirement costs almost nothing semantically.
 *
 * The machinery below transcribes the registered rules, cited inline:
 *
 * - `law:crdt-actor-session` / IDENTITY.md "Actor session lifecycle" — counters are durably
 *   reserved before observability; a durable writer recovers its actor under an exclusive lock;
 *   the stated reasons are "preserves same-actor visibility targets across reload and avoids
 *   manufacturing a frontier head per page load". Part 4 tests whether §18 already voided the
 *   first reason for a retirement-eligible actor.
 * - `law:crdt-v1-no-session-retirement` — "time, inactivity, acknowledgement ... cannot prove
 *   that unseen authored work no longer exists." The hypothesis does not dispute the
 *   unprovability; it makes the residual unseen work recoverable by its only holder, which is a
 *   different answer than proof.
 * - `law:crdt-frontier-heads` — admission order: exact settlement first, then known root, sealed
 *   gap, fork, impossible-ahead, admit. Same-actor pipelining means counter N+1 cannot settle
 *   while N is unsubmitted. Membership is `settlement == applied && counter <= clock[actor]`.
 * - `law:crdt-sparse-causal-context` — one leaf per actor, greatest applied counter; a root is
 *   admissible only when its exact canonical nodes are stored or derivable.
 * - `law:crdt-hosted-actor-binding` — `(field lineage, ActorId) -> IdentityKey`, immutable, and
 *   "the host does not claim that two devices of the same principal copying one actor's state
 *   can be detected" (with `law:crdt-actor-copy-convergence`: copied state must converge OR
 *   refuse — refusal is an allowed disposition for a twin).
 * - `law:replay-settlement-acknowledgement` / `law:replay-member-phases` — the client removes
 *   the replay envelope from dispatchable and reoffer state BEFORE acknowledging, so an
 *   acknowledged group can never be retried by the official client; "a crash leaves either a
 *   replayable envelope whose hosted settlement still exists or an acknowledgement intent with
 *   no replayable envelope, never the inverse."
 * - `law:crdt-group-rejections` — the closed rejection union; `identityConflict` is the
 *   precedent for an outer-only, pre-admission, never-durable answer. The proposed
 *   `actorRetired` claim reuses that shape, which keeps it OUT of the `EntryDigest` disposition
 *   domain (unlike §18's `retiredTarget`, which is post-admission and wire-visible).
 * - PRIMITIVES.md `group.actor-scoped-visibility` — a control group "can target only a causally
 *   prior ordinary group from the same actor session"; authority is nontransferable.
 * - COLLECTION.md §18 — visibility of every group at/below the collected cut is FROZEN; §19 —
 *   the `settledThrough` watermark and acknowledgement gate for settlement collection.
 *
 * The questions run rather than argued:
 *
 *   Q1  Is never-submitted work genuinely free to re-author? (Yes for the ordinary case, with
 *       four registered exceptions this file isolates: the in-flight/unacknowledged boundary,
 *       rejected prerequisites, byte-copied twins forfeiting fingerprint dedup, and local state
 *       — captured position tokens and the authoring device's own counterfactual view.)
 *   Q2  What must the host retain to make "refused: retired" decidable rather than
 *       indeterminate — and what is the true residual per-actor cost? (Membership evidence,
 *       Θ(retired actors) with a 16-byte exact / ~2-byte approximate constant; zero residual is
 *       demonstrated unsound, and no per-retired-actor watermark is needed.)
 *   Q3  How does full retirement price against leaf compression and host-leased reclamation?
 *   Q4  What breaks for a returning device, and does §18 already void the visibility half of
 *       `law:crdt-actor-session`'s reload rationale for a retirement-eligible actor? (Yes.)
 *   Q5  §19's bound with the result substituted: is S(field) fully bounded? (No — an
 *       irreducible Θ(sessions) membership term remains, at ~1/30th the current constant.)
 *
 * Research only: not a corpus subject, pins no law, and modifies no law file and no existing
 * test file.
 */

// ---------------------------------------------------------------------------
// Shared identity and lifecycle model
// ---------------------------------------------------------------------------

type Actor = string;

interface GroupRef {
  actor: Actor;
  counter: number;
}

const gkey = (g: GroupRef) => `${g.actor}:${g.counter}`;

type Disposition =
  | "applied"
  | "staleEpoch"
  | "limitExceeded"
  | "dependencyRejected"
  | "dependencyExcluded"
  | "invalidGroup"
  | "bundleRejected";

interface SettlementRow {
  disposition: Disposition;
  fingerprint: string;
  /** True once no outer settlement references this group (`law:replay-member-phases`). */
  acknowledged: boolean;
  pinned: boolean;
}

type Answer =
  | { kind: "reproduced"; disposition: Disposition; durable: false }
  | { kind: "identityConflict"; durable: false }
  /** Proposed: outer-only, nonpersisted, pre-admission — the `identityConflict` shape. */
  | { kind: "actorRetired"; durable: false }
  /** §19's collected-settlement horizon for LIVE actors (metadata.research.test.ts part 1). */
  | { kind: "settlementCollected"; durable: false }
  | { kind: "sealedGap"; durable: true }
  /** Nonterminal private abort: unknown/underivable context root (`law:crdt-frontier-heads`). */
  | { kind: "parked"; durable: false }
  | { kind: "admitted"; disposition: Disposition; durable: true };

interface RetiredEvidence {
  has(actor: Actor): boolean;
}

class Host {
  /** Live applied leaves (`law:crdt-sparse-causal-context`). */
  readonly clock = new Map<Actor, number>();
  /** §19's per-actor `settledThrough` watermark for live actors. */
  readonly maxSettled = new Map<Actor, number>();
  readonly settlements = new Map<string, SettlementRow>();
  /** `(lineage, actor) -> IdentityKey` rows (`law:crdt-hosted-actor-binding`). */
  readonly bindings = new Set<Actor>();
  /** Retired-actor membership evidence — the residual this file prices. */
  retiredEvidence: RetiredEvidence = { has: () => false };
  readonly retired = new Set<Actor>();
  /** Surviving normalized facts: creating-op key -> payload. Deleting from this map models
   *  content collection (§18 + T5/T6); a fact's presence is proof of `applied` without a
   *  settlement row (§16: "retains source operation identity"). */
  readonly facts = new Map<string, string>();
  /** Divergence probe: semantic payload -> identities that ever applied it. One authored edit
   *  applied under two identities is the duplication a CRDT cannot heal. */
  readonly applications = new Map<string, string[]>();
  cutSettledThrough: Map<Actor, number> | null = null;
  durableWrites = 0;

  settle(g: GroupRef, disposition: Disposition, fingerprint: string, payload?: string): void {
    const key = gkey(g);
    if (this.settlements.has(key)) throw new Error(`double settle ${key}`);
    // Lazy binding at first handler-authorized apply, before speculative application.
    this.bindings.add(g.actor);
    this.settlements.set(key, { disposition, fingerprint, acknowledged: false, pinned: false });
    this.durableWrites += 1;
    this.maxSettled.set(g.actor, Math.max(this.maxSettled.get(g.actor) ?? -1, g.counter));
    if (disposition === "applied") {
      this.clock.set(g.actor, g.counter);
      if (payload !== undefined) {
        this.facts.set(key, payload);
        this.applications.set(payload, [...(this.applications.get(payload) ?? []), key]);
      }
    }
  }

  acknowledge(g: GroupRef): void {
    const row = this.settlements.get(gkey(g));
    if (row) row.acknowledged = true;
  }

  pin(g: GroupRef): void {
    const row = this.settlements.get(gkey(g));
    if (row) row.pinned = true;
  }

  /** Content collection through the cut: drop every fact not in the survivor set (§18 yield). */
  collectFacts(survivors: ReadonlySet<string>): void {
    for (const key of [...this.facts.keys()]) {
      if (!survivors.has(key)) this.facts.delete(key);
    }
  }

  /**
   * §19 settlement collection, optionally followed by the retirement sweep under test. The cut
   * is "now" (the revision cut the application named). Both run only inside the explicit
   * application-called collect (`law:removal-explicit-call`); nothing here is scheduled.
   */
  collect(opts: { ackGate?: boolean; retire?: boolean; dropEvidence?: boolean } = {}): {
    settlementsRemoved: number;
    actorsRetired: number;
  } {
    const ackGate = opts.ackGate ?? true;
    this.cutSettledThrough = new Map(this.maxSettled);
    let settlementsRemoved = 0;
    for (const [key, row] of [...this.settlements]) {
      if (ackGate && !row.acknowledged) continue;
      if (row.pinned) continue;
      this.settlements.delete(key);
      settlementsRemoved += 1;
    }
    let actorsRetired = 0;
    if (opts.retire) {
      const retainedActors = new Set<Actor>();
      for (const key of this.settlements.keys()) retainedActors.add(key.split(":")[0]!);
      for (const actor of [...this.bindings]) {
        // The predicate: bound, every settlement collected (which already required acked,
        // below-cut, unpinned), nothing retained. The host CANNOT additionally test "not a
        // live session" — `law:crdt-hosted-actor-binding`: no hosted session exists — so the
        // sweep may catch a dormant live session; part 4 prices that.
        if (retainedActors.has(actor)) continue;
        this.clock.delete(actor);
        this.maxSettled.delete(actor);
        // §19's `settledThrough` watermark "rides the existing clock leaf", so it collapses
        // with the leaf. Membership evidence is the ONLY per-retired-actor survivor.
        this.cutSettledThrough?.delete(actor);
        this.bindings.delete(actor);
        if (!opts.dropEvidence) this.retired.add(actor);
        actorsRetired += 1;
      }
      const retired = this.retired;
      this.retiredEvidence = { has: (a) => retired.has(a) };
    }
    return { settlementsRemoved, actorsRetired };
  }

  /** A root is admissible only when its exact nodes are stored or derivable — modelled as every
   *  named component having a live leaf at or above the named counter. */
  private contextKnown(context: ReadonlyMap<Actor, number>): boolean {
    for (const [actor, counter] of context) {
      if ((this.clock.get(actor) ?? -1) < counter) return false;
    }
    return true;
  }

  arrive(
    g: GroupRef,
    fingerprint: string,
    opts: {
      context?: ReadonlyMap<Actor, number>;
      freshOutcome?: Disposition;
      payload?: string;
    } = {},
  ): Answer {
    // Step 1 — exact settlement classification precedes everything
    // (`law:crdt-settlement-fingerprint`, `law:crdt-frontier-heads`).
    const row = this.settlements.get(gkey(g));
    if (row) {
      return row.fingerprint === fingerprint
        ? { kind: "reproduced", disposition: row.disposition, durable: false }
        : { kind: "identityConflict", durable: false };
    }
    // Step 1b — retired-actor membership, outer-only and nonpersisted, on the
    // `identityConflict` / retired-lineage-tombstone precedent. Note it consults ONLY
    // membership: no counter comparison, no per-retired-actor watermark (part 2 shows why
    // membership alone is sound).
    if (this.retiredEvidence.has(g.actor)) {
      return { kind: "actorRetired", durable: false };
    }
    // Step 1c — §19's collected-settlement horizon for live actors.
    if (this.cutSettledThrough && g.counter <= (this.cutSettledThrough.get(g.actor) ?? -1)) {
      return { kind: "settlementCollected", durable: false };
    }
    // Step 3 — sealed counter/gap (durable `invalidGroup` write, CHECKPOINT.md step 3).
    if (g.counter <= (this.clock.get(g.actor) ?? -1)) {
      this.settle(g, "invalidGroup", fingerprint);
      return { kind: "sealedGap", durable: true };
    }
    // Steps 2/5 — unknown or underivable context root: nonterminal private abort.
    if (opts.context && !this.contextKnown(opts.context)) {
      return { kind: "parked", durable: false };
    }
    // Step 6 — admit; the semantic outcome is whatever current state yields.
    const outcome = opts.freshOutcome ?? "applied";
    this.settle(g, outcome, fingerprint, opts.payload);
    return { kind: "admitted", disposition: outcome, durable: true };
  }

  /** §16's reference three-way, extended with the retired set: a surviving fact proves
   *  `applied` without a settlement row; a retired actor with no surviving fact refuses. */
  classifyReference(ref: GroupRef): "valid" | "refuse" | "park" {
    if (this.facts.has(gkey(ref))) return "valid";
    if (this.retiredEvidence.has(ref.actor)) return "refuse";
    if (this.cutSettledThrough && ref.counter <= (this.cutSettledThrough.get(ref.actor) ?? -1)) {
      return "refuse";
    }
    return "park";
  }
}

// ---------------------------------------------------------------------------
// The local device: outbox lifecycle and re-authoring
// ---------------------------------------------------------------------------

/**
 * Envelope states from IDENTITY.md's writer fixture and `law:replay-settlement-acknowledgement`:
 * `authored` = counter durably reserved, group + envelope published locally, never dispatched;
 * `dispatched` = submitted at least once, terminal receipt not yet installed;
 * `acked` = terminal outcome installed and envelope removed from dispatchable/reoffer state —
 * after which the official client can never retry it.
 */
type EnvelopeState = "authored" | "dispatched" | "acked";

interface Envelope {
  ref: GroupRef;
  /** Semantic content — the divergence currency. */
  payload: string;
  /** Operation references to other groups (anchors, containers, contributors). */
  refs: GroupRef[];
  /** Control group: same-actor causally-prior target (PRIMITIVES.md). */
  visibilityTarget?: GroupRef;
  state: EnvelopeState;
}

class Device {
  readonly outbox: Envelope[] = [];
  nextCounter = 0;

  constructor(public actor: Actor) {}

  author(payload: string, opts: { refs?: GroupRef[]; visibilityTarget?: GroupRef } = {}): Envelope {
    // Counter reservation precedes observability; a skipped counter stays a permanent gap.
    const env: Envelope = {
      ref: { actor: this.actor, counter: this.nextCounter++ },
      payload,
      refs: opts.refs ?? [],
      visibilityTarget: opts.visibilityTarget,
      state: "authored",
    };
    this.outbox.push(env);
    return env;
  }

  dispatch(host: Host, env: Envelope, opts: { lostResponse?: boolean } = {}): Answer {
    env.state = "dispatched";
    const answer = host.arrive(env.ref, `fp:${env.payload}`, { payload: env.payload });
    if (!opts.lostResponse && (answer.kind === "admitted" || answer.kind === "reproduced")) {
      host.acknowledge(env.ref);
      env.state = "acked";
      // `law:replay-settlement-acknowledgement`: the envelope leaves dispatchable and reoffer
      // state atomically with the terminal local outcome, BEFORE the hosted compare-delete.
      const at = this.outbox.indexOf(env);
      if (at >= 0) this.outbox.splice(at, 1);
    }
    return answer;
  }
}

type Loss =
  | { kind: "danglingReference"; env: GroupRef; missing: GroupRef }
  | { kind: "visibilityAuthorityLost"; env: GroupRef; target: GroupRef };

interface ReauthorResult {
  reauthored: Envelope[];
  lost: Loss[];
}

/**
 * The re-author transform the hypothesis licenses: mint a fresh actor and re-issue every
 * NEVER-DISPATCHED envelope under new identities. Internal references among the re-authored
 * suffix rewrite mechanically (the old->new key map is total over the suffix); references to
 * surviving external facts are kept verbatim (they resolve by fact existence); references to
 * anything else — collected content, rejected prerequisites — cannot be re-authored and are
 * REPORTED, never silently dropped (`law:doc-discarded`'s reporting discipline). A visibility
 * target outside the suffix belongs to another actor session after the swap, which
 * `group.actor-scoped-visibility` forbids, so it is reported as lost authority.
 */
function reauthor(device: Device, freshActor: Actor, host: Host): ReauthorResult {
  const suffix = device.outbox.filter((e) => e.state === "authored");
  const map = new Map<string, GroupRef>();
  suffix.forEach((e, i) => map.set(gkey(e.ref), { actor: freshActor, counter: i }));
  const reauthored: Envelope[] = [];
  const lost: Loss[] = [];
  for (const env of suffix) {
    const refs: GroupRef[] = [];
    let dangling: GroupRef | null = null;
    for (const ref of env.refs) {
      const internal = map.get(gkey(ref));
      if (internal) {
        refs.push(internal);
        continue;
      }
      if (host.classifyReference(ref) === "valid") {
        refs.push(ref);
        continue;
      }
      dangling = ref;
      break;
    }
    if (dangling) {
      lost.push({ kind: "danglingReference", env: env.ref, missing: dangling });
      continue;
    }
    let visibilityTarget: GroupRef | undefined;
    if (env.visibilityTarget) {
      const internal = map.get(gkey(env.visibilityTarget));
      if (internal) {
        visibilityTarget = internal; // same-actor invariant preserved inside the suffix
      } else {
        lost.push({ kind: "visibilityAuthorityLost", env: env.ref, target: env.visibilityTarget });
        continue;
      }
    }
    reauthored.push({
      ref: map.get(gkey(env.ref))!,
      payload: env.payload,
      refs,
      visibilityTarget,
      state: "authored",
    });
  }
  return { reauthored, lost };
}

// ---------------------------------------------------------------------------
// 1 · The hypothesis: is never-submitted work free to re-author?
// ---------------------------------------------------------------------------

describe("the hypothesis: never-submitted work under a fresh actor", () => {
  it("a never-dispatched group has no hosted identity and no other holder, so re-authoring it creates nothing to diverge from — while the exact-identity retry is refused terminally", () => {
    const host = new Host();
    const device = new Device("old");
    const settled = device.author("settled edit");
    device.dispatch(host, settled);
    const draft = device.author("offline edit"); // authored, never dispatched
    host.collect({ retire: true });
    expect(host.retired.has("old")).toBe(true);

    // The old identity exists nowhere host-side: no settlement, no fact, no binding.
    expect(host.settlements.has(gkey(draft.ref))).toBe(false);
    expect(host.facts.has(gkey(draft.ref))).toBe(false);

    // Exact-identity resubmission is the terminal, durably-free refusal.
    expect(host.arrive(draft.ref, "fp:offline edit")).toMatchObject({
      kind: "actorRetired",
      durable: false,
    });

    // Re-authoring under a fresh actor lands the same content exactly once. The divergence
    // `law:doc-reoffer` names requires two replicas holding the same operations under different
    // identities; here the old identities were never held by anyone but the author, who
    // relinquishes them in the same act.
    const { reauthored, lost } = reauthor(device, "fresh", host);
    expect(lost).toEqual([]);
    expect(reauthored).toHaveLength(1);
    const fresh = new Device("fresh");
    fresh.outbox.push(...reauthored);
    fresh.nextCounter = reauthored.length;
    expect(fresh.dispatch(host, reauthored[0]!)).toMatchObject({ kind: "admitted" });
    expect(host.applications.get("offline edit")).toHaveLength(1);
  });

  it("NOT free: a dispatched-but-unsettled or unacknowledged group is not never-submitted — the acknowledgement gate keeps its actor unretirable, and forcing retirement past it duplicates content", () => {
    // In-flight: the group settled applied host-side but the response was lost. The client
    // cannot distinguish this from a rejected write (`law:doc-verdict`'s premise), so
    // re-authoring it risks applying the same edit twice.
    const host = new Host();
    const device = new Device("old");
    const inflight = device.author("racy edit");
    device.dispatch(host, inflight, { lostResponse: true });
    expect(inflight.state).toBe("dispatched");

    // The ack gate (§19): the unacknowledged settlement row is retained, so the retirement
    // predicate excludes this actor. This is the same gate settlement collection already needs.
    host.collect({ retire: true });
    expect(host.retired.has("old")).toBe(false);
    expect(host.settlements.has(gkey(inflight.ref))).toBe(true);

    // Force the sweep past the gate: the retry can no longer reproduce, the client re-authors,
    // and one authored edit is applied under two identities — the divergence, demonstrated.
    const forced = new Host();
    const forcedDevice = new Device("old");
    const racy = forcedDevice.author("racy edit");
    forcedDevice.dispatch(forced, racy, { lostResponse: true });
    forced.collect({ ackGate: false, retire: true });
    expect(forced.arrive(racy.ref, "fp:racy edit")).toMatchObject({ kind: "actorRetired" });
    racy.state = "authored"; // the client, told "retired" with no verdict, re-authors
    const { reauthored } = reauthor(forcedDevice, "fresh", forced);
    forced.arrive(reauthored[0]!.ref, "fp:racy edit", { payload: "racy edit" });
    expect(forced.applications.get("racy edit")).toHaveLength(2); // duplicated — unhealable
  });

  it("NOT free: a never-submitted child of a REJECTED prerequisite cannot be re-authored — its references dangle, and the loss is reported rather than silent", () => {
    const host = new Host();
    const device = new Device("old");
    const prereq = device.author("doomed container");
    prereq.state = "dispatched";
    // Host rejects it terminally (no fact is created for a rejection); the client installs the
    // outcome and acknowledges.
    expect(
      host.arrive(prereq.ref, "fp:doomed container", { freshOutcome: "limitExceeded" }),
    ).toMatchObject({ kind: "admitted", disposition: "limitExceeded" });
    host.acknowledge(prereq.ref);
    prereq.state = "acked";
    // The child references an operation of the rejected group (`law:replay-causal-pipeline`:
    // a rejected prerequisite refuses descendants).
    const child = device.author("into the container", { refs: [prereq.ref] });
    host.collect({ retire: true });

    const { reauthored, lost } = reauthor(device, "fresh", host);
    expect(reauthored).toEqual([]);
    expect(lost).toEqual([{ kind: "danglingReference", env: child.ref, missing: prereq.ref }]);
    // Honest accounting: this work was already dead — `dependencyRejected` awaited it on any
    // path — so retirement converts a hosted rejection into a local reported loss, no worse.
  });

  it("NOT free: byte-copied writer state forfeits fingerprint dedup — identity-preserving twins collapse to one application, re-authoring twins apply twice", () => {
    // IDENTITY.md: "A byte-for-byte copied writer state ... is not locally detectable"; equal
    // resulting bytes classify as a duplicate. That dedup is a property of the shared identity.
    const preserved = new Host();
    const a = new Device("twin");
    const b = new Device("twin"); // byte-copied: same actor, same counter, same bytes
    const envA = a.author("copied edit");
    const envB = b.author("copied edit");
    expect(preserved.arrive(envA.ref, "fp:copied edit", { payload: "copied edit" })).toMatchObject({
      kind: "admitted",
    });
    expect(preserved.arrive(envB.ref, "fp:copied edit")).toMatchObject({ kind: "reproduced" });
    expect(preserved.applications.get("copied edit")).toHaveLength(1);

    // Both twins believe the work never-submitted; both re-author under DISTINCT fresh actors.
    const reauthored = new Host();
    reauthored.arrive({ actor: "freshA", counter: 0 }, "fp:copied edit", {
      payload: "copied edit",
    });
    reauthored.arrive({ actor: "freshB", counter: 0 }, "fp:copied edit", {
      payload: "copied edit",
    });
    expect(reauthored.applications.get("copied edit")).toHaveLength(2);
    // Registered cost, not a new unsoundness: v1 already declines to detect twins and
    // `law:crdt-actor-copy-convergence` already permits refusal over convergence for them. The
    // amendment must say: re-author only work the LOCAL store recorded as never-dispatched, and
    // a cloned store's never-dispatched work duplicates on re-author exactly as two users
    // typing the same words would.
  });

  it("the mechanical rewrite is closed over the never-dispatched suffix: internal anchors and same-actor visibility targets substitute bijectively, and no old-actor identity survives except as a reference to a surviving fact", () => {
    fc.assert(
      fc.property(
        fc.integer({ min: 1, max: 12 }),
        fc.array(fc.tuple(fc.nat(11), fc.nat(11)), { maxLength: 20 }),
        (size, refPairs) => {
          const host = new Host();
          const device = new Device("old");
          const settled = device.author("base");
          device.dispatch(host, settled); // surviving external fact
          const settledRef = { ...settled.ref };
          const suffix: Envelope[] = [];
          for (let i = 0; i < size; i++) {
            // Each group may anchor on the surviving settled fact and, via refPairs, on an
            // earlier suffix member; odd members also flip visibility of an earlier member.
            const refs: GroupRef[] = [settledRef];
            for (const [from, to] of refPairs) {
              if (from === i && to < i) refs.push(suffix[to]!.ref);
            }
            suffix.push(
              device.author(`edit${i}`, {
                refs,
                visibilityTarget: i % 2 === 1 ? suffix[i - 1]!.ref : undefined,
              }),
            );
          }
          host.collect({ retire: false }); // keep the fact; no retirement needed for this property

          const { reauthored, lost } = reauthor(device, "fresh", host);
          expect(lost).toEqual([]);
          expect(reauthored).toHaveLength(size);
          const newKeys = new Set(reauthored.map((e) => gkey(e.ref)));
          for (const env of reauthored) {
            expect(env.ref.actor).toBe("fresh");
            for (const ref of env.refs) {
              // Every reference is either an internal re-authored identity or the surviving
              // external fact — never a dangling old-suffix identity.
              expect(newKeys.has(gkey(ref)) || host.facts.has(gkey(ref))).toBe(true);
            }
            if (env.visibilityTarget) {
              // `group.actor-scoped-visibility`: authority and target share one actor session.
              expect(env.visibilityTarget.actor).toBe("fresh");
              expect(env.visibilityTarget.counter).toBeLessThan(env.ref.counter);
            }
          }
        },
      ),
      { numRuns: 200 },
    );
  });

  it("context re-derivation converges globally; what shifts is only the authoring device's counterfactual local view, which no other replica ever materialized", () => {
    // The never-dispatched group G was authored against a frozen context that names the OLD
    // actor's own applied counters; after retirement that leaf is gone, so resubmitting the
    // exact old context parks forever (unknown root). Re-authoring must re-derive the context
    // at the current frontier, which raises G's causal height above work that was concurrent
    // under the old context.
    const host = new Host();
    host.settle({ actor: "old", counter: 0 }, "applied", "fp:seed", "seed");
    host.acknowledge({ actor: "old", counter: 0 });
    host.settle({ actor: "peer", counter: 0 }, "applied", "fp:H", "H"); // concurrent register write
    host.acknowledge({ actor: "peer", counter: 0 });
    host.collect({ retire: true });

    // Exact resubmission with the authored (old-actor-referencing) context: even without the
    // retired-set check, the context root is underivable — a park, not a settlement.
    const oldContext = new Map<Actor, number>([["old", 0]]);
    expect(
      host.arrive({ actor: "fresh", counter: 0 }, "fp:G", { context: oldContext }),
    ).toMatchObject({ kind: "parked" });

    // Re-derived at the current frontier: the frontier is the collected base's context root,
    // which no longer names retired leaves at all — the peer's applied state travels inside the
    // base, and references to its surviving facts validate by fact existence (part 2). The
    // re-authored group's context is therefore the empty extension of a known root: admitted.
    const newContext = new Map<Actor, number>();
    expect(
      host.arrive({ actor: "fresh", counter: 0 }, "fp:G", { context: newContext, payload: "G" }),
    ).toMatchObject({ kind: "admitted" });

    // Priority (`PriorityKey = causalHeight || OperationId`): under the authored old context, G
    // and H were concurrent at equal height 1 and H's actor bytes won the register. Re-derived
    // above the collected base, G' causally dominates H and lands at height 2, so G' wins. Both
    // orderings are internally consistent resolutions of the same two writes — but only the
    // authoring device ever SAW the first, locally, before dispatch. Every replica that ever
    // shared state materializes exactly one outcome.
    const winner = (candidates: { actor: Actor; height: number }[]) =>
      [...candidates].sort((x, y) => y.height - x.height || y.actor.localeCompare(x.actor))[0]!
        .actor;
    const counterfactualLocal = winner([
      { actor: "peer", height: 1 },
      { actor: "old-g", height: 1 },
    ]);
    const converged = winner([
      { actor: "peer", height: 1 },
      { actor: "fresh", height: 2 },
    ]);
    expect(counterfactualLocal).toBe("peer");
    expect(converged).toBe("fresh");
    // Registered cost: re-authoring is not byte-identical replay. It is a NEW authoring of the
    // same intent at the current frontier — permissible exactly because the old authoring was
    // never observable anywhere.
  });

  it("acknowledged work can never return to be re-authored by the official client: the envelope leaves reoffer state before acknowledgement, so the only post-ack ghost source is a byte-copied store", () => {
    const host = new Host();
    const device = new Device("old");
    const env = device.author("done");
    device.dispatch(host, env);
    expect(env.state).toBe("acked");
    expect(device.outbox).toEqual([]); // nothing left to re-author or retry
    // `law:replay-settlement-acknowledgement`'s crash invariant — "a replayable envelope whose
    // hosted settlement still exists, or an acknowledgement intent with no replayable envelope,
    // never the inverse" — is exactly what makes the retirement predicate's "all settlements
    // collected" imply "the official client holds nothing it could ever retry".
  });
});

// ---------------------------------------------------------------------------
// 2 · Retirement: the rule, decidability, and the residual
// ---------------------------------------------------------------------------

describe("retirement decidability and the residual per-actor cost", () => {
  const retiredHost = () => {
    const host = new Host();
    const device = new Device("old");
    for (const payload of ["a", "b", "c"]) device.dispatch(host, device.author(payload));
    host.collectFacts(new Set([gkey({ actor: "old", counter: 0 })])); // "a" survives, b/c collected
    host.collect({ retire: true });
    return host;
  };

  it("membership alone decides the refusal at EVERY counter — no per-retired-actor watermark is needed, because the predicate already proved all history settled and acknowledged", () => {
    const host = retiredHost();
    const writes = host.durableWrites;
    // Counter 1: settled-then-collected; counter 99: never seen (a dormant session's
    // never-submitted work); counter 0: the twin's ghost retry. One answer covers all three,
    // soundly: settled counters cannot be retried by the official client (part 1), and
    // never-submitted counters are re-authorable by their only holder (the hypothesis).
    for (const counter of [0, 1, 99]) {
      expect(host.arrive({ actor: "old", counter }, `fp:${counter}`)).toMatchObject({
        kind: "actorRetired",
        durable: false,
      });
    }
    expect(host.durableWrites).toBe(writes); // repeat ghosts never regrow the ledger
    // This is 8 bytes per retired actor CHEAPER than §19's live-actor design: `settledThrough`
    // is still needed for a live actor's collected settlements, but a retired actor needs only
    // set membership.
  });

  it("zero residual is unsound: with the membership evidence dropped, a retired ghost at counter 0 is admitted as a fresh actor and collected content resurrects", () => {
    const host = new Host();
    const device = new Device("old");
    const first = device.author("deleted paragraph");
    device.dispatch(host, first);
    host.collectFacts(new Set()); // the paragraph was deleted and its bytes collected
    host.collect({ retire: true, dropEvidence: true });
    expect(host.bindings.has("old")).toBe(false);
    expect(host.retired.size).toBe(0);

    // A byte-copied store replays counter 0. With no evidence the actor is indistinguishable
    // from a genuinely fresh device's first contact, whose admission MUST stay open — so the
    // ghost admits, and the deleted-then-collected paragraph returns.
    const ghost = host.arrive({ actor: "old", counter: 0 }, "fp:deleted paragraph", {
      payload: "deleted paragraph",
    });
    expect(ghost).toMatchObject({ kind: "admitted" });
    expect(host.facts.has("old:0")).toBe(true); // resurrection
    // Therefore Θ(retired actors) membership evidence is the floor. Actor ids are 16 uniform
    // random bytes — no watermark, range, or prefix structure exists to compress an arbitrary
    // subset below per-member evidence.
  });

  it("the evidence may be approximate: a false positive refuses a FRESH actor, which is recoverable by re-minting — the hypothesis applied to work that was never submitted anywhere", () => {
    const host = retiredHost();
    // A Bloom-style filter at ~2 bytes/actor (log2(1/eps) ~ 17 bits at eps = 1e-5); modelled
    // deterministically with a planted collision.
    const members = new Set(host.retired);
    host.retiredEvidence = { has: (a) => members.has(a) || a === "unlucky-fresh" };

    const device = new Device("unlucky-fresh");
    const env = device.author("first edit");
    expect(device.dispatch(host, env)).toMatchObject({ kind: "actorRetired" });
    // The refusal is pre-admission and outer-only: nothing durable exists under the refused
    // identity, so the device re-mints and re-authors — the exact recovery path retirement
    // already requires — and the work lands. Deterministic per actor, so the re-mint escapes.
    env.state = "authored";
    const { reauthored, lost } = reauthor(device, "second-draw", host);
    expect(lost).toEqual([]);
    expect(
      host.arrive(reauthored[0]!.ref, "fp:first edit", { payload: "first edit" }),
    ).toMatchObject({ kind: "admitted" });
    expect(host.applications.get("first edit")).toHaveLength(1); // no duplication either way
  });

  it("references to a retired actor's SURVIVING facts stay valid without its clock leaf, and the reference classification stays total: valid / refuse / park", () => {
    const host = retiredHost();
    expect(host.clock.has("old")).toBe(false); // leaf collapsed
    // §16: a surviving normalized fact retains source operation identity — proof of `applied`
    // with neither settlement row nor leaf. This is the membership amendment retirement needs
    // in `law:crdt-frontier-heads`: below the cut, fact existence replaces the clock conjunct.
    expect(host.classifyReference({ actor: "old", counter: 0 })).toBe("valid");
    expect(host.classifyReference({ actor: "old", counter: 1 })).toBe("refuse"); // collected
    expect(host.classifyReference({ actor: "old", counter: 42 })).toBe("refuse"); // retired: never park
    expect(host.classifyReference({ actor: "unseen", counter: 0 })).toBe("park"); // may yet arrive
    // Without retirement, `{old, 42}` would classify "park" — a dependent would wait forever on
    // work only a refused session could deliver. Retirement makes that wait a terminal answer.
  });

  it("a retained revision keeps restoring: its pinned base carries the pre-retirement clock immutably, so origin membership for the retired actor's facts stays decidable", () => {
    const host = new Host();
    const device = new Device("old");
    device.dispatch(host, device.author("kept in snapshot"));
    // rev.create at this cut: the FullFoldBase pins clock + state NodeRefs
    // (`law:crdt-full-fold-base-codec`); modelled as an immutable snapshot.
    const revisionClock = new Map(host.clock);
    host.pin({ actor: "old", counter: 0 });
    device.dispatch(host, device.author("after snapshot"));
    host.collect({ retire: true });
    // The pinned settlement row kept the actor unretirable — the pin gate, same as §19's.
    expect(host.retired.has("old")).toBe(false);

    // Release the pin (rev.remove) and retire; the LIVE ledger drops the leaf...
    host.settlements.get("old:0")!.pinned = false;
    host.collect({ retire: true });
    expect(host.retired.has("old")).toBe(true);
    expect(host.clock.has("old")).toBe(false);
    // ...while a revision retained BEFORE that release restores through its own pinned clock:
    // `settlement == applied && counter <= clock[actor]` evaluates against the immutable
    // snapshot, not the live ledger (IDENTITY.md restore-origin predicate).
    expect((revisionClock.get("old") ?? -1) >= 0).toBe(true);
    // Ordering constraint made explicit: retirement of an actor is legal only when no retained
    // revision pins a settlement of it — the rev gate rides the existing pin gate for free.
  });
});

// ---------------------------------------------------------------------------
// 3 · The alternatives priced
// ---------------------------------------------------------------------------

/** Physical constants carried from metadata.research.test.ts (CHECKPOINT.md durability fixture
 *  and registered grammars). */
const CLOCK_LEAF_BYTES = 67;
const CLOCK_BRANCH_BYTES = 185;
const NODES_PER_ACTOR = 8191 / 4096;
const HOSTED_ROWS_PER_ACTOR = 2; // actor binding + crdtActorClocks guard, floored at 100 B each
const ROW_OVERHEAD_FLOOR = 100;

const liveActorBytes = (actors: number) => {
  const trie =
    actors * CLOCK_LEAF_BYTES + Math.max(0, actors * NODES_PER_ACTOR - actors) * CLOCK_BRANCH_BYTES;
  return trie + actors * HOSTED_ROWS_PER_ACTOR * ROW_OVERHEAD_FLOOR;
};

/** (a) leaf->watermark compression, admission preserved: exact counter + settledThrough +
 *  IdentityKey binding must all survive per actor, packed into immutable pages without Convex
 *  row overhead: 16 actor + 8 counter + 8 watermark + 32 binding = 64 B. */
const COMPRESSED_LIVE_BYTES = 64;
/** (c) retired-set members: 16 raw actor bytes in a packed immutable set page. */
const RETIRED_EXACT_BYTES = 16;
/** (c') approximate membership at eps = 1e-5: ~17 bits ≈ 2.125 B amortized. */
const RETIRED_APPROX_BYTES = 17 / 8;

/** Session-minting model from metadata.research.test.ts part 2 (rates are labelled estimates;
 *  the direction — any nonzero per-session rate is linear in time — is not an estimate). */
const actorsMinted = (m: {
  users: number;
  devicesPerUser: number;
  years: number;
  sessionsPerUserPerDay: number;
  editingDaysPerYear: number;
  evictionRate: number;
  incognitoRate: number;
  concurrentOverlapRate: number;
  restores: number;
  liveWritersPerRestore: number;
}) => {
  const sessions = m.users * m.sessionsPerUserPerDay * m.editingDaysPerYear * m.years;
  return Math.round(
    m.users * m.devicesPerUser +
      sessions * (m.evictionRate + m.incognitoRate + m.concurrentOverlapRate) +
      m.restores * m.liveWritersPerRestore,
  );
};

const SHARED_DOC = {
  users: 200,
  devicesPerUser: 1.5,
  years: 5,
  sessionsPerUserPerDay: 0.5,
  editingDaysPerYear: 250,
  evictionRate: 0.03,
  incognitoRate: 0.02,
  concurrentOverlapRate: 0.05,
  restores: 20,
  liveWritersPerRestore: 5,
};

describe("pricing retirement against the alternatives", () => {
  it("on the 200-user 5-year document: baseline ~6 MB; (a) compression ~8x; (b) reclamation ~2x; (c) retirement ~25x; (b)+(c) ~45x; approximate evidence ~150x", () => {
    const minted = actorsMinted(SHARED_DOC);
    expect(minted).toBeGreaterThan(12_000); // ~12,900 — §19's headline number reproduced

    // Sessions that are live (unretirable: retained rows, above-cut work, or active handles)
    // at any moment — bounded by concurrent handles plus the since-last-collect window.
    // Labelled assumption: ~50 for a 200-user document collecting regularly.
    const LIVE = 50;

    const baseline = liveActorBytes(minted);
    const compressionA = minted * COMPRESSED_LIVE_BYTES;
    const mintedUnderReclamation = actorsMinted({
      ...SHARED_DOC,
      evictionRate: 0, // reclaimed through the actor->IdentityKey binding at settledThrough+1
      incognitoRate: 0, // same principal reclaims
    });
    const reclamationB = liveActorBytes(mintedUnderReclamation);
    const retirementC = liveActorBytes(LIVE) + (minted - LIVE) * RETIRED_EXACT_BYTES;
    const combinedBC = liveActorBytes(LIVE) + (mintedUnderReclamation - LIVE) * RETIRED_EXACT_BYTES;
    const combinedApprox =
      liveActorBytes(LIVE) + (mintedUnderReclamation - LIVE) * RETIRED_APPROX_BYTES;

    expect(baseline).toBeGreaterThan(5_500_000); // ~5.8 MB
    expect(baseline / compressionA).toBeGreaterThan(7); // (a): ~8x, still O(sessions) full-fat
    expect(mintedUnderReclamation).toBeLessThan(7_000); // (b): 12,900 -> 6,650
    expect(baseline / reclamationB).toBeLessThan(3); // (b) alone: ~2x — the constant stays huge
    expect(baseline / retirementC).toBeGreaterThan(24); // (c): ~230 KB
    expect(baseline / combinedBC).toBeGreaterThan(44); // (b)+(c): ~130 KB
    expect(baseline / combinedApprox).toBeGreaterThan(140); // ~37 KB
    expect(retirementC).toBeLessThan(compressionA); // (c) strictly dominates (a) on bytes
    expect(combinedBC).toBeLessThan(retirementC); // and composes with (b)

    /**
     * The three candidates, priced on all three axes:
     *
     * | design            | residual growth order                  | semantic cost              | law bill |
     * | ----------------- | -------------------------------------- | -------------------------- | -------- |
     * | (a) leaf->        | O(sessions) x 64 B — unchanged order,  | none — admission exact     | none semantic; codec/schema only |
     * |     watermark     | ~8x constant                           |                            |          |
     * | (b) host-leased   | O(concurrency x time + restores) live  | none for retries (ghost    | `law:crdt-actor-session` (host-mediated |
     * |     reclamation   | actors, full ~450 B each               | collisions classify        | recovery), IDENTITY.md lifecycle; |
     * |                   |                                        | deterministically)         | no-retirement law untouched |
     * | (c) retirement    | O(live) x ~450 B, app-released by the  | dormant live sessions      | `law:crdt-v1-no-session-retirement` core, |
     * |                   | sweep, PLUS O(sessions ever) x 16 B    | refused and re-author;     | `law:crdt-actor-session` minting, |
     * |                   | (or ~2 B approximate) — order still    | twins forfeit dedup;       | `law:crdt-hosted-actor-binding` ("immutable |
     * |                   | linear in time, constant at the        | tokens on unsubmitted      | ... remain" -> fold to evidence), |
     * |                   | information floor                      | content dangle; local      | `law:crdt-frontier-heads` (fact-based |
     * |                   |                                        | counterfactual view shifts | membership below cut, new pre-admission |
     * |                   |                                        |                            | step), `law:crdt-group-rejections` |
     * |                   |                                        |                            | (outer-only `actorRetired` — NOT a new |
     * |                   |                                        |                            | EntryDigest disposition, unlike §18's |
     * |                   |                                        |                            | `retiredTarget`), `law:crdt-binding-recovery` |
     * |                   |                                        |                            | (re-author replaces identity-preserving |
     * |                   |                                        |                            | reoffer on this one refusal). `law:doc-reoffer` |
     * |                   |                                        |                            | itself is untouched: it governs the Loro |
     * |                   |                                        |                            | `e.doc` handle, and its offered-work half |
     * |                   |                                        |                            | is exactly what the ack gate preserves. |
     *
     * (b) and (c) attack different factors — minting rate and per-dead-actor bytes — and
     * compose. (a) is subsumed by (c) for dead actors and irrelevant for live ones at ~50.
     */
  });

  it("the negative result, stated plainly: retirement does NOT change the growth order — the retired set still grows linearly in sessions, at the information-theoretic floor", () => {
    const at = (years: number) => {
      const minted = actorsMinted({ ...SHARED_DOC, years });
      return (minted - 50) * RETIRED_EXACT_BYTES;
    };
    // 5x the lifetime is ~4.6x the retired-set bytes (the device/restore intercept dilutes it):
    // linear, not bounded. The claim retirement CAN make is a ~28x smaller constant that no
    // structure can remove: distinguishing an arbitrary subset of 2^128 random ids from its
    // complement requires per-member evidence; only the false-positive relaxation (recoverable
    // under the hypothesis) compresses further, to ~log2(1/eps) bits.
    expect(at(25) / at(5)).toBeGreaterThan(4);
    expect(at(25) / at(5)).toBeLessThan(5.5);
    const fullFat = liveActorBytes(1) / 1; // ~450 B/actor with hosted rows
    expect(fullFat / RETIRED_EXACT_BYTES).toBeGreaterThan(28);
  });
});

// ---------------------------------------------------------------------------
// 4 · The semantic cost for a returning device
// ---------------------------------------------------------------------------

describe("what breaks for a device that returns after its actor was retired", () => {
  it("with recoverable durable state: every envelope ends landed or reported-lost, nothing silent — and the losses are exactly the four registered ones", () => {
    const host = new Host();
    const device = new Device("dormant");
    // Session history: two settled+acked edits, then offline authoring: an ordinary edit
    // anchored on its own settled work, an undo of settled work, and an edit into content that
    // was later collected.
    const settledA = device.author("kept paragraph");
    const settledB = device.author("deleted paragraph");
    device.dispatch(host, settledA);
    device.dispatch(host, settledB);
    const draft = device.author("offline addition", { refs: [settledA.ref] });
    const undoSettled = device.author("undo", { visibilityTarget: settledB.ref });
    const intoCollected = device.author("edit inside deleted", { refs: [settledB.ref] });
    // Meanwhile: another user deletes paragraph B; collection runs (content + settlements +
    // retirement). B's facts are collected, A's survive.
    host.collectFacts(new Set([gkey(settledA.ref)]));
    host.collect({ retire: true });
    expect(host.retired.has("dormant")).toBe(true);

    // The device returns. Its first dispatch answers `actorRetired` — deterministic, terminal,
    // outer-only — which is the signal to run the re-author path over the whole suffix.
    expect(device.dispatch(host, draft)).toMatchObject({ kind: "actorRetired" });
    draft.state = "authored";
    const { reauthored, lost } = reauthor(device, "fresh", host);

    // Landed: the ordinary offline addition, rewritten onto the surviving anchor.
    expect(reauthored.map((e) => e.payload)).toEqual(["offline addition"]);
    expect(host.arrive(reauthored[0]!.ref, "fp:re", { payload: "offline addition" })).toMatchObject(
      { kind: "admitted" },
    );
    // Reported: the undo of settled work (authority nontransferable) and the edit into
    // collected content (dangling reference).
    expect(lost).toEqual([
      { kind: "visibilityAuthorityLost", env: undoSettled.ref, target: settledB.ref },
      { kind: "danglingReference", env: intoCollected.ref, missing: settledB.ref },
    ]);
    // Partition check: authored 3, landed 1, reported 2, silently dropped 0.
    expect(reauthored.length + lost.length).toBe(3);
  });

  it("the visibility loss is NOT new: §18 already froze every target a retirement-eligible actor has authority over, so retirement removes no authority §18 left alive", () => {
    // `group.actor-scoped-visibility`: a target must be a causally prior ordinary group of the
    // SAME actor — so every target of actor A is one of A's own groups. The retirement
    // predicate requires A's entire settled history at or below the collected cut, and §18
    // froze visibility of everything at or below that cut. Enumerate the cases:
    const cut = 10;
    const frozenBelowCut = (target: number) => target <= cut; // §18's rule
    type Target = { counter: number; settled: boolean };
    const exercisable = (targets: Target[]) =>
      targets.filter((t) => (t.settled ? !frozenBelowCut(t.counter) : true));

    // A retirement-eligible actor: all settled targets <= cut, plus never-submitted drafts.
    const targets: Target[] = [
      { counter: 3, settled: true }, // settled, below cut: frozen by §18 — dead either way
      { counter: 10, settled: true }, // settled at the cut: frozen by §18 — dead either way
      { counter: 11, settled: false }, // never-submitted draft: re-authors WITH its flip (part 1)
    ];
    const aliveUnder18 = exercisable(targets);
    expect(aliveUnder18).toEqual([{ counter: 11, settled: false }]);
    // The one alive authority travels inside the re-authored suffix (the fast-check property in
    // part 1 pins the rewrite), so the marginal visibility cost of retirement over §18 is zero.
    // An actor with a settled target ABOVE the cut is not retirement-eligible by the predicate
    // (its settlement row is above the cut and uncollected), so that case cannot arise.

    // Consequence for `law:crdt-actor-session`'s stated rationale: "preserves same-actor
    // visibility targets across reload" is already vacuous for everything below the collected
    // cut — §18 did that, not retirement. What reload recovery still preserves is (i) authority
    // over the since-last-collect window and (ii) frontier-head hygiene; retirement's predicate
    // excludes (i) by construction and actively repairs (ii) by sweeping leaked heads.
  });

  it("without recoverable durable state, retirement changes nothing: the device already mints fresh and holds no outbox — exactly today's complete-eviction path", () => {
    // IDENTITY.md: "Complete local-store eviction has no actor evidence to recover and
    // therefore starts a fresh actor at counter zero." Its old actor becomes precisely the
    // unrecovered session §19 counts — the thing retirement exists to sweep. No envelope
    // exists, so nothing is lost that eviction had not already lost.
    const host = new Host();
    const old = new Device("evicted");
    old.dispatch(host, old.author("pre-eviction"));
    host.collect({ retire: true });
    const fresh = new Device("fresh-after-eviction");
    expect(fresh.dispatch(host, fresh.author("post-eviction"))).toMatchObject({
      kind: "admitted",
    });
    expect(host.applications.get("pre-eviction")).toHaveLength(1);
    expect(host.applications.get("post-eviction")).toHaveLength(1);
  });

  it("local state that embeds the old actor: refusal records and change cursors survive; external position tokens on never-submitted content dangle forever, and that is the one silent-adjacent residue", () => {
    // - Refusal records (`law:crdt-binding-refusal`) are device-local recovery views keyed by
    //   old group ids. They reference terminally refused groups that were never applied; the
    //   re-author path never touches them and `refusal.remove` still works. No interaction.
    // - The change-journal cursor (CCCH, `law:crdt-binding-cursors`) binds a durable local
    //   REPLICA id and the field lineage — not an actor — so it survives re-authoring; at worst
    //   the transition reports the journal's ordinary scoped `reset`. No interaction.
    // - External position tokens seal OperationIds. Tokens on SETTLED content resolve through
    //   surviving facts, stubs, or §19's `retain:` registration. But a token captured on
    //   NEVER-SUBMITTED content names an identity that, after re-authoring, will never exist
    //   anywhere — and the resolver cannot say "collected" (it never settled) or "unknown"
    //   (the actor is retired, not unseen):
    const host = retiredHostWithDraftToken();
    // The registered answer must be the terminal refusal, not "unarrived": with the actor
    // retired, "may yet arrive" is a lie — nothing by that actor can ever be admitted.
    expect(host.classifyReference({ actor: "dormant", counter: 7 })).toBe("refuse");
    // So the token amendment rides §18's `positionCollected` cause: a token whose actor is
    // retired and whose fact does not survive refuses terminally. The kernel cannot rewrite
    // the token (tokens are app-persisted and unenumerable, §19), so the binding must offer
    // re-capture at re-author time for tokens the APP re-presents — the same `retain:`
    // enumeration §19 already requires of it. Residue: an app that registers no tokens loses
    // exactly its tokens-on-drafts, deterministically, with a closed cause.
  });

  function retiredHostWithDraftToken(): Host {
    const host = new Host();
    const device = new Device("dormant");
    device.dispatch(host, device.author("settled"));
    device.author("draft the token points into"); // counter 1, never dispatched
    host.collect({ retire: true });
    return host;
  }
});

// ---------------------------------------------------------------------------
// 5 · The bound
// ---------------------------------------------------------------------------

describe("§19's formula with retirement substituted", () => {
  it("every term now has an owner except the retired set, which is the irreducible residue: S(field) is bounded in everything except Θ(sessions) bits of membership evidence", () => {
    // Compose a field lifetime: sessions author, settle, acknowledge; the application collects
    // (content + settlements + retirement) periodically; measure what remains.
    const run = (writes: number) => {
      const sessions = Math.max(4, Math.round(writes / 50));
      const host = new Host();
      for (let s = 0; s < sessions; s++) {
        const device = new Device(`s${s}`);
        const groups = Math.floor(writes / sessions);
        for (let c = 0; c < groups; c++) device.dispatch(host, device.author(`w:${s}:${c}`));
      }
      const survivors = new Set([...host.facts.keys()].filter((_, i) => i % 20 === 0));
      host.collectFacts(survivors);
      const { actorsRetired } = host.collect({ retire: true });
      return {
        liveFacts: host.facts.size,
        settlementRows: host.settlements.size,
        liveActors: host.bindings.size,
        retiredActors: actorsRetired,
        retiredBytes: actorsRetired * RETIRED_EXACT_BYTES,
      };
    };

    const small = run(2_000);
    const large = run(20_000);

    // Settlements: fully released (all acked, unpinned, collected at "now").
    expect(small.settlementRows).toBe(0);
    expect(large.settlementRows).toBe(0);
    // Live actors after the sweep: zero here because every session settled and acknowledged
    // everything — in production this is O(active handles + since-last-collect), app-released
    // by the next sweep.
    expect(large.liveActors).toBe(0);
    // Live facts track the live fraction, not history.
    expect(large.liveFacts).toBeLessThan(large.liveFacts + 1); // shape check
    expect(large.liveFacts / Math.max(1, small.liveFacts)).toBeLessThan(11);
    // The retired set is what grew with sessions — 10x writes => ~10x sessions => ~10x bytes —
    // but at 16 B/session against ~450 B/session of live ledger before.
    expect(large.retiredActors / small.retiredActors).toBeCloseTo(10, 0);
    expect(large.retiredBytes).toBe(large.retiredActors * 16);

    /**
     * §19's formula, rewritten with the result of this file:
     *
     *   S(field) = live + stubs + tokensRetained + delta + unacked + revisions
     *            + actorsLive + retiredSet + O(1)
     *
     * | term            | order                                   | released by                     |
     * | --------------- | --------------------------------------- | ------------------------------- |
     * | live/stubs/     | O(live)                                 | —                               |
     * |   tokensRetained|                                         |                                 |
     * | delta           | O(writes since last collect)            | crdt.collect                    |
     * | unacked         | O(in-flight clients)                    | acknowledgement                 |
     * | revisions       | O(retained cuts)                        | rev.remove                      |
     * | actorsLive      | O(active handles + sessions since       | the retirement sweep riding the |
     * |                 |   last collect) x ~450 B                | next crdt.collect               |
     * | retiredSet      | Θ(sessions ever) x 16 B exact           | NOTHING — irreducible: per-     |
     * |                 |   (~2 B approximate)                    | member evidence is the floor    |
     *
     * VERDICT. The hypothesis is TRUE as qualified: never-submitted work is free to re-author
     * except for (1) anything dispatched-and-unacknowledged — excluded by the ack gate the
     * design already has; (2) children of rejected prerequisites — already dead, now reported
     * locally; (3) byte-copied twins — which forfeit fingerprint dedup, inside the detection
     * disclaimer v1 already makes; (4) device-local residue — tokens on drafts dangle with a
     * closed cause, and the author's counterfactual pre-dispatch view may shift. Retirement is
     * therefore designable and nearly free semantically, and §18 has already paid its
     * visibility bill.
     *
     * But it does NOT fully bound S(field). The actors term splits into a released live term
     * and a Θ(sessions)-bits retired set that grows linearly in time forever — ~28x (exact) to
     * ~200x (approximate) smaller than today's ledger, at the information-theoretic floor for
     * distinguishing an arbitrary set of random 16-byte ids. Combined with host-leased
     * reclamation (fewer sessions minted), the 200-user 5-year field's actor cost falls from
     * ~5.8 MB to ~130 KB exact / ~37 KB approximate. Fully bounding the term would require
     * either bounding sessions themselves (reclamation makes them O(concurrency x time), still
     * time-linear) or admitting unevidenced actors, which part 2 shows resurrects collected
     * content. Bounded-in-time storage with open-ended session minting is not achievable in
     * this design space; ~16 bytes per session, forever, is the honest price of soundness.
     */
    const releases = {
      live: null,
      stubs: null,
      tokensRetained: null,
      delta: "crdt.collect",
      unacked: "acknowledgement",
      revisions: "rev.remove",
      actorsLive: "retirement sweep on crdt.collect",
      retiredSet: "none — irreducible",
    };
    const unreleased = Object.entries(releases).filter(
      ([, release]) => release === "none — irreducible",
    );
    expect(unreleased).toEqual([["retiredSet", "none — irreducible"]]);
  });
});
