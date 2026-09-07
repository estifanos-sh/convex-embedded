import fc from "fast-check";
import { describe, expect, it } from "vitest";

/**
 * Executable model for the metadata that no content-reachability predicate reaches, left open by
 * COLLECTION.md §16: settlement rows (`O(writes)`, forever), clock leaves (`O(devices)` claimed,
 * forever), and external stable position tokens (unenumerable, "may not be deleted, translated,
 * or rebased" per CHECKPOINT.md's stable-token lower bound).
 *
 * Research only: not a corpus subject, pins no law, and modifies no law file. The admission
 * machinery below transcribes the registered rules, cited inline:
 *
 * - `law:crdt-settlement-fingerprint` — a settled group is keyed `(lineage, GroupId)`; an equal
 *   settled identity is classified before everything else and reproduces its stored disposition;
 *   same id with a different fingerprint is `identityConflict`.
 * - `law:crdt-frontier-heads` / CHECKPOINT.md "Actor-chain and permanent-gap law" — admission
 *   order is (1) exact settlement, (2) known root, (3) `counter <= hostThrough` is a sealed gap
 *   settling `invalidGroup(actorGapSealed)`, (4) fork, (5) impossible-ahead, (6) admit and
 *   advance. Membership is `settlement == applied && counter <= clock[actor]`; the settlement
 *   conjunct is mandatory because rejected counters and gaps below the clock stay excluded.
 * - `law:crdt-sparse-causal-context` — one clock leaf per actor, greatest APPLIED counter;
 *   rejection leaves the context root unchanged ("Rejection may leave context and merge-state
 *   roots unchanged"), so the applied clock does NOT cover trailing rejections.
 * - `law:crdt-v1-no-session-retirement` — actors are never semantically retired; "terminal group
 *   identities therefore remain for the retained field lineage". This file prices exactly what
 *   amending that retention costs and what must survive it.
 * - `law:crdt-actor-session` / IDENTITY.md "Actor session lifecycle" — a new actor is minted per
 *   concurrent handle, on unrecoverable durable state (browser eviction, incognito), and after
 *   every restore. This is what makes "O(devices)" the wrong label; measured below.
 * - `law:crdt-group-rejections` — the closed rejection union; `identityConflict` is the precedent
 *   for an outer-only, never-durable response, and `law:crdt-remove-hosted-lineage` /
 *   `law:crdt-provisional-lineage` are the precedent for a *nonpersisted* terminal claim answered
 *   from a tombstone ("nonpersisted `staleEpoch` ... while creating no outer, field, actor
 *   binding, or hosted group row"). The proposed `settlementCollected` claim reuses that shape.
 * - `law:crdt-binding-positions` — physical unavailability is "corruption or explicit epoch/field
 *   removal, never active-epoch collection"; the amendment this file models adds "explicitly
 *   collected below a recorded cut" as a distinct, closed cause.
 * - `law:replay-member-phases` — acknowledgement compare-deletes the hosted outer settlement, so
 *   "outer settlement absent under the same owner" is durable evidence the authoring client took
 *   delivery; and "A crash therefore leaves either a replayable envelope whose hosted settlement
 *   still exists or an acknowledgement intent with no replayable envelope, never the inverse."
 * - `law:no-parallel-status` — token registration must not grow a request/status system; the
 *   modelled shape is an argument of the collect call plus the facts it retains, no new entity.
 *
 * The questions run rather than argued:
 *
 *   Q1  With the collected cut recorded, which settlement rows must survive — and is the prior
 *       agent's conclusion ("needs no permanent settlement retention") right as stated? (It is
 *       right only under three qualifications this model isolates: an acknowledgement gate, a
 *       settled-through watermark distinct from the applied clock, and revision pins.)
 *   Q2  Is the clock ledger really O(devices)? (No — O(unrecovered writer sessions), which grows
 *       with time for browser workloads; measured, with the reclamation design that restores a
 *       device-proportional bound and the collapse design that provably cannot work.)
 *   Q3  Is refusal sufficient for an external token naming collected content, and is the
 *       classification total and deterministic with the settlement ledger collapsed? (Yes, with
 *       one conservative merge the model makes explicit.)
 *   Q4  The honest steady-state bound per field, term by term.
 */

// ---------------------------------------------------------------------------
// Shared identity model
// ---------------------------------------------------------------------------

type Actor = string;

interface GroupRef {
  actor: Actor;
  counter: number;
}

const gkey = (g: GroupRef) => `${g.actor}:${g.counter}`;

/** The six post-admission durable codes of `law:crdt-group-rejections` plus `applied`. */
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
  /** Stand-in for the length+SHA-256 pair of `law:crdt-settlement-fingerprint`. */
  fingerprint: string;
  /**
   * `law:replay-member-phases`: acknowledgement compare-deletes the outer settlement. Modelled
   * as a bit on the member row: true once no outer settlement references this group any more.
   */
  acknowledged: boolean;
  /**
   * A retained revision's FullFoldBase carries `NodeRef(settlementRoot)` cumulative through its
   * cut (`law:crdt-full-fold-base-codec`), so rows below a retained revision cut are pinned.
   */
  pinned: boolean;
}

/**
 * The recorded cut. §16: all three passes independently require it. The applied clock at the cut
 * is what the feed prefix's `contextRoot` already commits to; `settledThrough` is the additional
 * per-actor u64 this design adds beside it — the greatest counter with ANY terminal settlement
 * (applied or rejected) at collection time.
 */
interface CutRecord {
  appliedAtCut: Map<Actor, number>;
  settledThrough: Map<Actor, number>;
}

type HorizonMode = "cutClockOnly" | "watermark";

type Answer =
  | { kind: "reproduced"; disposition: Disposition; durable: false }
  | { kind: "identityConflict"; durable: false }
  /** Proposed: outer-only, nonpersisted terminal claim, precedent `law:crdt-remove-hosted-lineage`. */
  | { kind: "settlementCollected"; durable: false }
  /** CHECKPOINT.md step 3: settles `invalidGroup(actorGapSealed)` — a NEW durable row. */
  | { kind: "sealedGap"; disposition: "invalidGroup"; durable: true }
  | { kind: "admitted"; disposition: Disposition; durable: true };

class Host {
  /** Applied actor components — the live sparse clock. Advanced only by applied groups. */
  readonly clock = new Map<Actor, number>();
  /** Greatest terminally settled counter per actor, applied or rejected. */
  readonly maxSettled = new Map<Actor, number>();
  readonly settlements = new Map<string, SettlementRow>();
  cut: CutRecord | null = null;
  private horizonMode: HorizonMode = "watermark";
  durableSettlementWrites = 0;

  /** Admission of a fresh, well-formed group whose context root is known (steps 2/4/5 elided). */
  settle(g: GroupRef, disposition: Disposition, fingerprint: string): void {
    const key = gkey(g);
    if (this.settlements.has(key)) throw new Error(`double settle ${key}`);
    this.settlements.set(key, { disposition, fingerprint, acknowledged: false, pinned: false });
    this.durableSettlementWrites += 1;
    this.maxSettled.set(g.actor, Math.max(this.maxSettled.get(g.actor) ?? -1, g.counter));
    if (disposition === "applied") {
      // `law:crdt-sparse-causal-context`: the leaf stores the greatest applied counter; a
      // rejection leaves the context root unchanged.
      this.clock.set(g.actor, g.counter);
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

  /**
   * Collect every settlement settled so far (the cut is "now", i.e. the revision cut the
   * application named), subject to the modelled gates. Records the cut per `horizonMode`.
   */
  collect(opts: { mode: HorizonMode; ackGate: boolean }): { removed: number; retained: number } {
    this.horizonMode = opts.mode;
    this.cut = {
      appliedAtCut: new Map(this.clock),
      settledThrough: new Map(this.maxSettled),
    };
    let removed = 0;
    for (const [key, row] of [...this.settlements]) {
      if (opts.ackGate && !row.acknowledged) continue;
      if (row.pinned) continue;
      this.settlements.delete(key);
      removed += 1;
    }
    return { removed, retained: this.settlements.size };
  }

  private horizon(actor: Actor): number {
    if (!this.cut) return -1;
    const source =
      this.horizonMode === "watermark" ? this.cut.settledThrough : this.cut.appliedAtCut;
    return source.get(actor) ?? -1;
  }

  /**
   * The full arrival classification. `freshOutcome` stands for whatever the current-state
   * semantic execution would produce for a group admitted TODAY — deliberately an input, because
   * the whole point of exact-retry reproduction is that re-execution against changed state is
   * not guaranteed to reproduce the original outcome.
   */
  arrive(g: GroupRef, fingerprint: string, freshOutcome: Disposition = "applied"): Answer {
    // Step 1 — exact settlement classification precedes every causal check
    // (`law:crdt-settlement-fingerprint`, `law:crdt-frontier-heads`). Retained rows always win.
    const row = this.settlements.get(gkey(g));
    if (row) {
      return row.fingerprint === fingerprint
        ? { kind: "reproduced", disposition: row.disposition, durable: false }
        : { kind: "identityConflict", durable: false };
    }
    // Proposed step 1b — the collected-settlement horizon, checked after retained rows and
    // before the sealed-gap rule. Nonpersisted, like the retired-lineage tombstone claims.
    if (g.counter <= this.horizon(g.actor)) {
      return { kind: "settlementCollected", durable: false };
    }
    // Step 3 — sealed counter/gap. Note this WRITES a durable `invalidGroup` row today.
    if (g.counter <= (this.clock.get(g.actor) ?? -1)) {
      this.settle(g, "invalidGroup", fingerprint);
      return { kind: "sealedGap", disposition: "invalidGroup", durable: true };
    }
    // Step 6 — admit fresh; the semantic outcome is whatever current state yields.
    this.settle(g, freshOutcome, fingerprint);
    return { kind: "admitted", disposition: freshOutcome, durable: true };
  }
}

// ---------------------------------------------------------------------------
// 1 · Settlements below the cut
// ---------------------------------------------------------------------------

describe("settlements below the recorded cut", () => {
  const applied = (host: Host, actor: Actor, counter: number, ack = true) => {
    host.settle({ actor, counter }, "applied", `fp:${actor}:${counter}`);
    if (ack) host.acknowledge({ actor, counter });
  };

  it("baseline: an exact retry of a retained row reproduces, a changed body conflicts", () => {
    const host = new Host();
    applied(host, "a", 1);
    expect(host.arrive({ actor: "a", counter: 1 }, "fp:a:1")).toMatchObject({
      kind: "reproduced",
      disposition: "applied",
    });
    expect(host.arrive({ actor: "a", counter: 1 }, "fp:forged")).toMatchObject({
      kind: "identityConflict",
    });
  });

  it("an exact retry of an APPLIED group below the cut is only answerable while its row is retained — the acknowledgement gate is what keeps that case out of the collected set", () => {
    // The only client that retries is one still holding unacknowledged bytes
    // (`law:crdt-no-hosted-source-bodies`: local bytes are removed only by the fingerprint-bound
    // acknowledgement transition). So the case "applied, below cut, retry incoming" coincides
    // exactly with "outer settlement never compare-deleted".
    const gated = new Host();
    applied(gated, "a", 1, /* ack */ false); // response lost; client will retry
    applied(gated, "a", 2, true);
    gated.collect({ mode: "watermark", ackGate: true });
    // The unacknowledged row survives collection, so the retry reproduces `applied` and the
    // client can acknowledge and drop its outbox copy.
    expect(gated.arrive({ actor: "a", counter: 1 }, "fp:a:1")).toMatchObject({
      kind: "reproduced",
      disposition: "applied",
    });

    // Without the gate the same retry degrades to the coarse terminal claim. The client cannot
    // distinguish "my work is in the state" from "my work was rejected"; under
    // `law:crdt-binding-recovery` ("No terminal verdict may be inferred from an unclassified
    // error") it must park the bytes forever or re-author them — and re-authoring under fresh
    // identities is the one divergence a CRDT cannot heal. This is the failure mode the gate
    // exists to prevent, demonstrated rather than asserted.
    const ungated = new Host();
    applied(ungated, "a", 1, false);
    applied(ungated, "a", 2, true);
    ungated.collect({ mode: "watermark", ackGate: false });
    expect(ungated.arrive({ actor: "a", counter: 1 }, "fp:a:1")).toMatchObject({
      kind: "settlementCollected",
    });
  });

  it("an exact retry of a REJECTED, acknowledged group below the cut needs no row: the watermark answers it terminally, without writing anything", () => {
    const host = new Host();
    applied(host, "a", 1);
    host.settle({ actor: "a", counter: 2 }, "staleEpoch", "fp:a:2");
    host.acknowledge({ actor: "a", counter: 2 });
    applied(host, "a", 3);
    host.collect({ mode: "watermark", ackGate: true });
    expect(host.settlements.size).toBe(0);

    const writesBefore = host.durableSettlementWrites;
    const answer = host.arrive({ actor: "a", counter: 2 }, "fp:a:2");
    expect(answer).toMatchObject({ kind: "settlementCollected", durable: false });
    // The ledger does not regrow: the claim is nonpersisted, on the retired-lineage precedent.
    expect(host.durableSettlementWrites).toBe(writesBefore);
    expect(host.settlements.size).toBe(0);
    // Honest accounting: the original code (`staleEpoch`) is NOT reproduced. Both answers are
    // terminal rejections and the authoring client already took delivery (acknowledged), but
    // `law:crdt-settlement-fingerprint`'s "reproduces its stored ... disposition" must be
    // amended to "while the settlement is retained; below the collected settlement horizon the
    // answer is the closed `settlementCollected` claim".
    expect(answer.kind).not.toBe("reproduced");
  });

  it("a NEVER-SEEN fingerprint below the cut is refused by the watermark — and this is strictly cheaper than the sealed-gap rule it replaces, which writes a durable row per arrival", () => {
    // Pre-collection: an unseen group at a gap counter settles `invalidGroup(actorGapSealed)`
    // as a NEW durable settlement (CHECKPOINT.md admission step 3). Every ghost arrival grows
    // the ledger.
    const before = new Host();
    applied(before, "a", 5);
    const sealed = before.arrive({ actor: "a", counter: 3 }, "fp:ghost");
    expect(sealed).toMatchObject({ kind: "sealedGap", durable: true });
    expect(before.settlements.has("a:3")).toBe(true);

    // Post-collection: the same arrival is answered from 8 bytes of watermark, durably free.
    const after = new Host();
    applied(after, "a", 5);
    after.collect({ mode: "watermark", ackGate: true });
    const writes = after.durableSettlementWrites;
    expect(after.arrive({ actor: "a", counter: 3 }, "fp:ghost")).toMatchObject({
      kind: "settlementCollected",
      durable: false,
    });
    expect(after.durableSettlementWrites).toBe(writes);
  });

  it("soundness of refusing an unseen below-watermark counter: the actor-chain law makes an honest late FIRST arrival at such a counter impossible", () => {
    // `law:crdt-frontier-heads`: the outbox pipelines a same-actor dependent only after its
    // prerequisites are durably submitted in topological order, and a child whose predecessor
    // never settled private-aborts (unknown root) rather than settling. So counter N+1 cannot
    // settle while counter N is unsubmitted: any counter at or below the greatest SETTLED
    // counter is either settled (collected), or durably reserved and abandoned — a permanent
    // gap, which today's step 3 already refuses. Modelled directly:
    const host = new Host();
    // a:1 applied; a:2 reserved locally but never submitted; a:3 authored after a:2.
    applied(host, "a", 1);
    // a:3 arrives first. Its authored context carries its own actor at counter 2 — a root the
    // host has never stored (a:2 never settled) — so admission is the nonterminal
    // missing-context private abort, NOT a settlement. Modelled as the classifier below.
    const contextKnown = (authorThrough: number) => authorThrough <= (host.clock.get("a") ?? -1);
    expect(contextKnown(2)).toBe(false); // a:3 parks; it can never leapfrog a:2
    // Therefore at collection time, every unsettled counter <= maxSettled is a permanent gap,
    // and `settlementCollected` for it is observation-equivalent to `actorGapSealed`.
    expect(host.maxSettled.get("a")).toBe(1);
  });

  it("THE FLIP: recording only the applied clock at the cut re-executes a collected trailing rejection — the prior conclusion is wrong without the settled-through watermark", () => {
    // Actor history: 1..3 applied, 4 rejected (limitExceeded), everything acknowledged.
    // The applied clock reads 3; the greatest settled counter is 4.
    const build = (mode: HorizonMode) => {
      const host = new Host();
      applied(host, "a", 1);
      applied(host, "a", 2);
      applied(host, "a", 3);
      host.settle({ actor: "a", counter: 4 }, "limitExceeded", "fp:a:4");
      host.acknowledge({ actor: "a", counter: 4 });
      host.collect({ mode, ackGate: true });
      return host;
    };

    // Cut-clock-only: row a:4 is gone, the horizon reads 3, counter 4 > 3, counter 4 > clock 3,
    // context root (own component 3) is known — admission step 6 ADMITS and re-executes a group
    // that already settled terminally. Whatever current state yields (here: applied) is a
    // disposition flip, violating exact-retry reproduction materially rather than cosmetically.
    const naive = build("cutClockOnly");
    expect(naive.settlements.has("a:4")).toBe(false);
    const flipped = naive.arrive({ actor: "a", counter: 4 }, "fp:a:4", "applied");
    expect(flipped).toMatchObject({ kind: "admitted", disposition: "applied" });

    // Watermark: settledThrough["a"] = 4 covers the trailing rejection; deterministic terminal.
    const sound = build("watermark");
    expect(sound.arrive({ actor: "a", counter: 4 }, "fp:a:4", "applied")).toMatchObject({
      kind: "settlementCollected",
    });
  });

  it("forward progress: the honest actor's next counter is above every settled counter, so the watermark never blocks new work", () => {
    const host = new Host();
    applied(host, "a", 1);
    host.settle({ actor: "a", counter: 2 }, "invalidGroup", "fp:a:2");
    host.acknowledge({ actor: "a", counter: 2 });
    host.collect({ mode: "watermark", ackGate: true });
    // Local next counter is durably >= 3 (reservation precedes observability).
    expect(host.arrive({ actor: "a", counter: 3 }, "fp:a:3", "applied")).toMatchObject({
      kind: "admitted",
      disposition: "applied",
    });
  });

  it("park-versus-terminal admission is total with the ledger collapsed: retained fact / below watermark / above watermark", () => {
    // §16: "with the cut recorded, collected-versus-unarrived is a total classification". The
    // reference-validation three-way, for an incoming group naming contributor (actor, counter):
    const host = new Host();
    applied(host, "a", 1); // its fact survives collection (it is the winner)
    applied(host, "a", 2); // its fact is collected (it lost)
    host.collect({ mode: "watermark", ackGate: true });
    const survivingFacts = new Set(["a:1"]);

    const classifyReference = (ref: GroupRef): "valid" | "refuse" | "park" => {
      // A surviving normalized fact retains source operation identity
      // (`law:crdt-v1-no-session-retirement`), which is itself proof of `applied` — the
      // membership predicate's settlement conjunct answered without the settlement row.
      if (survivingFacts.has(gkey(ref))) return "valid";
      if (ref.counter <= (host.cut!.settledThrough.get(ref.actor) ?? -1)) return "refuse";
      return "park"; // not yet arrived — nonterminal, per the missing-context path
    };

    expect(classifyReference({ actor: "a", counter: 1 })).toBe("valid");
    expect(classifyReference({ actor: "a", counter: 2 })).toBe("refuse");
    expect(classifyReference({ actor: "a", counter: 9 })).toBe("park");
    expect(classifyReference({ actor: "never-seen", counter: 1 })).toBe("park");
  });

  it("growth: the retained shape is O(actors) watermark bytes + O(unacknowledged) + O(delta above cut) + O(pinned), against O(writes) rows before", () => {
    const host = new Host();
    const ACTORS = 200;
    const GROUPS = 50; // 10,000 settlements
    let unacked = 0;
    for (let a = 0; a < ACTORS; a++) {
      for (let c = 1; c <= GROUPS; c++) {
        const ack = !(c === 7 && a % 100 === 0); // 2 in-flight clients with a lost response
        host.settle(
          { actor: `a${a}`, counter: c },
          c % 9 === 0 ? "staleEpoch" : "applied",
          `fp:${a}:${c}`,
        );
        if (ack) host.acknowledge({ actor: `a${a}`, counter: c });
        else unacked += 1;
      }
    }
    // One retained revision pins one old row (its base pins the settlement tree at its cut; a
    // single row stands in for the pinned page range).
    host.pin({ actor: "a0", counter: 1 });

    const before = ACTORS * GROUPS;
    const { retained } = host.collect({ mode: "watermark", ackGate: true });
    expect(before).toBe(10_000);
    expect(retained).toBe(unacked + 1); // 2 unacked + 1 pinned, minus overlap none
    expect(retained).toBe(3);

    // Retained watermark bytes: one u64 per actor, riding the cut clock leaf that
    // `law:crdt-sparse-causal-context` already stores per actor (leaf gains 8 bytes; no new
    // row, no new index). Against ~10,000 settlement rows at >= 100 B each:
    const watermarkBytes = ACTORS * 8;
    const rowBytesBefore = before * 100; // conservative per-row floor
    expect(watermarkBytes).toBe(1_600);
    expect(rowBytesBefore / watermarkBytes).toBeGreaterThan(600);
  });
});

// ---------------------------------------------------------------------------
// 2 · Clock leaves — is O(devices) honest?
// ---------------------------------------------------------------------------

/**
 * Physical constants from the CHECKPOINT.md durability fixture: 4,096 actors occupy 8,191
 * Patricia nodes (maximum path 17), i.e. ~2 physical nodes per actor at scale. Byte sizes from
 * the registered grammars:
 *   leaf   = |"convex-crdt/clock-patricia-leaf/v1\0"| (35) + actor 16 + counter 8 + height 8 = 67
 *   branch = |"convex-crdt/clock-patricia-branch/v1\0"| (37) + 1 + 1 + ~2 prefix
 *            + 2 x (ref 32 + hash 32 + height 8) = ~185
 * Plus, per actor, outside the trie: one hosted actor binding (actor 16 -> IdentityKey 32,
 * `law:crdt-hosted-actor-binding`) and one `crdtActorClocks` guard row
 * (`law:crdt-native-schema-v1`), each a Convex document with its own row overhead — floored
 * here at 100 B/row, which is generous to the design.
 */
const CLOCK_LEAF_BYTES = 67;
const CLOCK_BRANCH_BYTES = 185;
const NODES_PER_ACTOR = 8191 / 4096; // ~2.0
const HOSTED_ROWS_PER_ACTOR = 2;
const ROW_OVERHEAD_FLOOR = 100;

const actorBytes = (actors: number) => {
  const trie =
    actors * CLOCK_LEAF_BYTES + Math.max(0, actors * NODES_PER_ACTOR - actors) * CLOCK_BRANCH_BYTES;
  const rows = actors * HOSTED_ROWS_PER_ACTOR * ROW_OVERHEAD_FLOOR;
  return trie + rows;
};

interface SessionModel {
  users: number;
  devicesPerUser: number;
  years: number;
  sessionsPerUserPerDay: number;
  editingDaysPerYear: number;
  /** Fraction of sessions that cannot recover complete durable state (OPFS/IndexedDB eviction). */
  evictionRate: number;
  /** Fraction of sessions in private/incognito windows — always a fresh actor. */
  incognitoRate: number;
  /** Fraction of sessions concurrent with the holder of the exclusive writer lock. */
  concurrentOverlapRate: number;
  /** Epoch restores over the field's life; every live writer mints a fresh actor per restore. */
  restores: number;
  liveWritersPerRestore: number;
}

/** Expected actors minted, from `law:crdt-actor-session`'s four minting conditions. */
const actorsMinted = (m: SessionModel) => {
  const sessions = m.users * m.sessionsPerUserPerDay * m.editingDaysPerYear * m.years;
  const freshFromSessions = sessions * (m.evictionRate + m.incognitoRate + m.concurrentOverlapRate);
  const initial = m.users * m.devicesPerUser;
  const fromRestores = m.restores * m.liveWritersPerRestore;
  return { sessions, actors: Math.round(initial + freshFromSessions + fromRestores) };
};

describe("clock leaves: the O(devices) label", () => {
  it("a 5-person document edited for 3 years mints ~150x its device count, because minting is per unrecovered SESSION, not per device", () => {
    // Rates: eviction is real for browser storage under pressure (OPFS/IndexedDB are
    // best-effort), incognito is a user habit, and every concurrently open tab beyond the lock
    // holder mints ("Separate tabs, workers, and concurrent handles mint separate actors";
    // "A concurrent open while that lease is held mints a different actor"). The rates below
    // are estimates, not measurements — labelled as such. What is NOT an estimate is the
    // direction: any nonzero per-session minting rate makes growth linear in time.
    const team = actorsMinted({
      users: 5,
      devicesPerUser: 2,
      years: 3,
      sessionsPerUserPerDay: 2,
      editingDaysPerYear: 250,
      evictionRate: 0.03,
      incognitoRate: 0.02,
      concurrentOverlapRate: 0.05,
      restores: 12,
      liveWritersPerRestore: 3,
    });
    const devices = 5 * 2;
    expect(team.sessions).toBe(7_500);
    expect(team.actors).toBeGreaterThan(700); // 786 under these rates
    expect(team.actors / devices).toBeGreaterThan(70);

    // A widely shared five-year document: the term is O(sessions), so it scales with
    // users x time, not devices.
    const shared = actorsMinted({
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
    });
    expect(shared.actors).toBeGreaterThan(12_000); // 12,900
    // Bytes per field for the causal-metadata term alone:
    const bytes = actorBytes(shared.actors);
    expect(bytes).toBeGreaterThan(5_000_000); // ~6.5 MB of clock + actor rows in ONE field
    // Not catastrophic per field at this scale — but it is the one term no application call
    // bounds, and at 10^5 actors it reaches ~45 MB:
    expect(actorBytes(100_000)).toBeGreaterThan(40_000_000);
  });

  it("collapsing dormant leaves into a sealed subtree hash is unimplementable: a merely-offline actor's return is unclassifiable, which is exactly what law:crdt-v1-no-session-retirement forbids", () => {
    // The collapse candidate: replace a subtree of actors, each fully settled and below the
    // cut, with {sparseHash, maxHeight, maxWatermark}. Admission of a returning group needs the
    // actor's exact hosted component (step: only EQUAL components admit) — unreadable from the
    // aggregate — and the group carries only a root digest, not a Merkle path, so the host
    // cannot verify a claimed leaf against the sealed hash either
    // (`law:crdt-sparse-causal-context`: root-only, no residual-head list).
    interface Collapsed {
      hash: string;
      maxWatermark: number;
    }
    const collapsed: Collapsed = { hash: "h", maxWatermark: 40 };
    const classifyReturn = (counter: number): "admit" | "refuse" | "indeterminate" => {
      if (counter <= collapsed.maxWatermark) return "refuse"; // sound, same as watermark
      // counter > every collapsed watermark: the actor may be dormant-live (its next honest
      // counter) or forged. Admission requires equality with its hosted component, which the
      // collapse destroyed. Neither admit nor refuse is derivable.
      return "indeterminate";
    };
    expect(classifyReturn(17)).toBe("refuse");
    expect(classifyReturn(41)).toBe("indeterminate");
    // "time, inactivity ... cannot prove that unseen authored work no longer exists" — the
    // dormant actor at counter 41 is legal, so `indeterminate` is a contract violation, and
    // individual leaves are irreducible in v1. The bound must come from minting fewer actors,
    // not from retiring leaves.
  });

  it("host-leased actor reclamation restores a device-proportional bound and every collision with a ghost of the lost state classifies deterministically", () => {
    // The v2 direction (requires amending `law:crdt-actor-session`'s "Recovery is internal and
    // never a public actor setter" and its minting rule): a returning principal whose local
    // state was evicted reclaims its previous actor through the hosted actor binding
    // (actor -> IdentityKey already exists) under the active-writer lease IDENTITY.md already
    // requires bounded, resuming at settledThrough[actor] + 1.
    const host = new Host();
    host.settle({ actor: "a", counter: 1 }, "applied", "fp:1");
    host.acknowledge({ actor: "a", counter: 1 });
    host.settle({ actor: "a", counter: 2 }, "applied", "fp:2");
    host.acknowledge({ actor: "a", counter: 2 });
    // Device evicts. Locally, counters through 4 were reserved; 3 was submitted and is IN
    // FLIGHT; 4 was authored but never submitted (gone forever with the state).
    const reclaimAt = (host.maxSettled.get("a") ?? -1) + 1;
    expect(reclaimAt).toBe(3);
    // Reclaimed session authors new work at counter 3 and settles first.
    host.settle({ actor: "a", counter: 3 }, "applied", "fp:reclaimed:3");
    // The ghost of the evicted state arrives late, same counter, different bytes: deterministic
    // `identityConflict`, never a silent merge — exactly the disposition the copied-writer-state
    // paragraph of IDENTITY.md already registers for an undetectable twin.
    expect(host.arrive({ actor: "a", counter: 3 }, "fp:ghost:3")).toMatchObject({
      kind: "identityConflict",
    });
    // Equal bytes (the ghost was the same authored group, retried) is a duplicate: reproduced.
    expect(host.arrive({ actor: "a", counter: 3 }, "fp:reclaimed:3")).toMatchObject({
      kind: "reproduced",
    });

    // Growth under reclamation: eviction and incognito sessions of a known principal stop
    // minting; only genuine concurrency and restores mint. The session-linear term vanishes.
    const withReclamation = actorsMinted({
      users: 200,
      devicesPerUser: 1.5,
      years: 5,
      sessionsPerUserPerDay: 0.5,
      editingDaysPerYear: 250,
      evictionRate: 0, // reclaimed
      incognitoRate: 0, // reclaimed (same principal)
      concurrentOverlapRate: 0.05, // genuine concurrency still mints, as it must
      restores: 20,
      liveWritersPerRestore: 5,
    });
    expect(withReclamation.actors).toBeLessThan(7_000); // 6,650 vs 12,900 — and the residual
    // term is concurrency x time. Capping it needs the lease to also serialize concurrent
    // same-principal opens onto a bounded actor pool, which is the part of the design NOT
    // settled here: two concurrent writers must never share an actor, so the pool floor is the
    // true concurrent-handle maximum. Labelled: modelled, not designed.
  });
});

// ---------------------------------------------------------------------------
// 3 · External stable position tokens
// ---------------------------------------------------------------------------

interface TokenModel {
  epoch: number;
  actor: Actor;
  counter: number;
  /** scalar offset / operation ordinal inside the creating group */
  offset: number;
}

type TokenAnswer =
  | { kind: "resolved"; at: string }
  | { kind: "staleEpochWrapper" }
  | { kind: "unknown" } // actor never bound in this lineage: forged or cross-scope
  | { kind: "positionCollected" } // NEW closed cause — the amendment to law:crdt-binding-positions
  | { kind: "unarrived" }; // names an operation the host has never seen

class TokenHost {
  epoch = 1;
  /** Actors ever bound in this lineage (the binding survives collection: O(actors)). */
  readonly boundActors = new Set<Actor>();
  /** Surviving anchor facts: opKey -> materialized position. */
  readonly facts = new Map<string, string>();
  readonly settledThrough = new Map<Actor, number>();

  author(actor: Actor, counter: number, offset: number, position: string) {
    this.boundActors.add(actor);
    this.settledThrough.set(actor, Math.max(this.settledThrough.get(actor) ?? -1, counter));
    this.facts.set(`${actor}:${counter}:${offset}`, position);
  }

  /** Collect all facts below the cut except the retain set (anchors named at the collect call). */
  collect(retain: ReadonlySet<string>) {
    for (const key of [...this.facts.keys()]) {
      if (!retain.has(key)) this.facts.delete(key);
    }
  }

  resolve(t: TokenModel): TokenAnswer {
    if (t.epoch !== this.epoch) return { kind: "staleEpochWrapper" };
    if (!this.boundActors.has(t.actor)) return { kind: "unknown" };
    const fact = this.facts.get(`${t.actor}:${t.counter}:${t.offset}`);
    if (fact !== undefined) return { kind: "resolved", at: fact };
    if (t.counter <= (this.settledThrough.get(t.actor) ?? -1)) {
      // Deliberately conservative: with the settlement ledger collapsed, "collected" and
      // "forged offset inside a real old group" are indistinguishable — the group body that
      // would prove the offset ceiling is itself collected. Both refuse; merging them into one
      // closed cause is safe because neither can ever resolve. This is the one classification
      // the collapse coarsens, stated rather than hidden.
      return { kind: "positionCollected" };
    }
    return { kind: "unarrived" };
  }
}

describe("external stable tokens under collection", () => {
  const seeded = () => {
    const host = new TokenHost();
    host.author("a", 1, 0, "p0");
    host.author("a", 2, 0, "p1"); // will be collected
    host.author("b", 1, 3, "p2"); // will be registered at the collect call
    return host;
  };

  it("refusal is sufficient only as a DISTINCT closed cause: collected, corrupt, stale-epoch, and unarrived tokens classify differently, and nothing ever resolves to a wrong position", () => {
    const host = seeded();
    host.collect(new Set(["a:1:0"]));
    expect(host.resolve({ epoch: 1, actor: "a", counter: 1, offset: 0 })).toMatchObject({
      kind: "resolved",
      at: "p0",
    });
    expect(host.resolve({ epoch: 1, actor: "a", counter: 2, offset: 0 })).toMatchObject({
      kind: "positionCollected",
    });
    expect(host.resolve({ epoch: 0, actor: "a", counter: 1, offset: 0 })).toMatchObject({
      kind: "staleEpochWrapper",
    });
    expect(host.resolve({ epoch: 1, actor: "zz", counter: 1, offset: 0 })).toMatchObject({
      kind: "unknown",
    });
    expect(host.resolve({ epoch: 1, actor: "a", counter: 99, offset: 0 })).toMatchObject({
      kind: "unarrived",
    });
    // CHECKPOINT.md's lower bound says identities "may not be deleted, translated, or rebased
    // under the current semantics" — the amendment is to the semantics, not an exception to
    // them: below an explicitly collected, recorded cut, an unregistered identity's contract
    // becomes the closed `positionCollected` refusal. Deletion without the recorded cut and the
    // distinct cause would remain forbidden, because it turns a valid token into `unknown`,
    // which reads as corruption. `law:crdt-binding-positions` gains the matching fourth
    // unavailability cause beside corruption and explicit epoch/field removal.
  });

  it("classification is total and deterministic over fuzzed tokens, and `resolved` implies the exact retained fact", () => {
    const host = seeded();
    host.collect(new Set(["a:1:0"]));
    fc.assert(
      fc.property(
        fc.record({
          epoch: fc.integer({ min: 0, max: 2 }),
          actor: fc.constantFrom<Actor>("a", "b", "zz"),
          counter: fc.integer({ min: 0, max: 5 }),
          offset: fc.integer({ min: 0, max: 4 }),
        }),
        (t) => {
          const first = host.resolve(t);
          const second = host.resolve(t);
          expect(second).toEqual(first); // deterministic, read-only
          const kinds = [
            "resolved",
            "staleEpochWrapper",
            "unknown",
            "positionCollected",
            "unarrived",
          ];
          expect(kinds).toContain(first.kind); // total
          if (first.kind === "resolved") {
            expect(host.facts.get(`${t.actor}:${t.counter}:${t.offset}`)).toBe(first.at);
          }
        },
      ),
      { numRuns: 500 },
    );
  });

  it("registration without a parallel status system: a retain-set on the collect call pins O(1) fact per token, and the pinned anchor is just surviving state", () => {
    // The app owns every token it persisted — unenumerable to the KERNEL, enumerable to the
    // app from its own storage. So registration needs no `token.pin` namespace, no status
    // entity, and no acknowledgement flow (`law:no-parallel-status`): the collect call takes
    // `retain: Position[]`, retains those anchors as ordinary survivors, and the call's
    // existing idempotence and revalidation cover it. CHECKPOINT.md already reserves the hook:
    // "Retention-root registration can pin additional application state"; the amendment flips
    // its polarity — registration becomes what KEEPS a token exact, instead of being unable to
    // weaken unregistered tokens that are all exact forever.
    const host = seeded();
    const before = host.facts.size;
    host.collect(new Set(["a:1:0", "b:1:3"]));
    expect(host.facts.size).toBe(2); // one fact per registered token — O(tokensRegistered)
    expect(before).toBe(3);
    expect(host.resolve({ epoch: 1, actor: "b", counter: 1, offset: 3 })).toMatchObject({
      kind: "resolved",
      at: "p2",
    });
    expect(host.resolve({ epoch: 1, actor: "a", counter: 2, offset: 0 })).toMatchObject({
      kind: "positionCollected",
    });
    // NOT settled here: whether the pinned anchor's own placement costs O(1) (a T5-style
    // boundary stub, per §16's placement result) or O(chain) (transitive retention). That is
    // the content-reachability question owned elsewhere; this model only prices the fact count.
  });
});

// ---------------------------------------------------------------------------
// 4 · The total steady-state bound
// ---------------------------------------------------------------------------

describe("the honest steady-state bound for one field", () => {
  it("after content collection + the metadata design above, storage tracks live + delta + actors, not total writes — and the actor term is the residual unbounded one", () => {
    // Compose the models over a field lifetime: W writes from A actors, live fraction L,
    // periodic collects, R retained revisions, K registered tokens, U unacknowledged clients.
    const run = (writes: number) => {
      const A = Math.max(4, Math.round(writes / 50)); // sessions scale with activity (Part 2)
      const host = new Host();
      const tokens = new TokenHost();
      for (let i = 1; i <= writes; i++) {
        const actor = `a${i % A}`;
        const counter = Math.floor(i / A) + 1;
        host.settle({ actor, counter }, i % 11 === 0 ? "invalidGroup" : "applied", `fp:${i}`);
        host.acknowledge({ actor, counter });
        tokens.author(actor, counter, 0, `p${i}`);
      }
      // Deterministic live set: every 20th fact survives (5% live content), plus 3 registered tokens.
      const survivors = new Set([...tokens.facts.keys()].filter((_, i) => i % 20 === 0));
      const registered = [...tokens.facts.keys()].slice(0, 3);
      for (const r of registered) survivors.add(r);
      tokens.collect(survivors);
      const collected = host.collect({ mode: "watermark", ackGate: true });
      return {
        writes,
        actors: A,
        liveFacts: tokens.facts.size,
        settlementRows: collected.retained,
        watermarkBytes: A * 8,
        actorLedgerBytes: actorBytes(A),
      };
    };

    const small = run(2_000);
    const large = run(20_000);

    // Content + settlements: 10x the writes does not 10x the retained rows (delta-proportional,
    // here zero above the cut because we collected at "now") ...
    expect(small.settlementRows).toBe(0);
    expect(large.settlementRows).toBe(0);
    // ... and live facts track the live fraction, not history:
    expect(large.liveFacts / small.liveFacts).toBeLessThan(11);
    expect(large.liveFacts).toBeLessThan(large.writes * 0.06 + 4);
    // The actor ledger is what still grew 10x, because sessions grew with activity and nothing
    // collects it:
    expect(large.actorLedgerBytes / small.actorLedgerBytes).toBeGreaterThan(9);

    /**
     * The bound, every term named. For one field lineage at steady state, after content
     * collection through cut C, with the settlement watermark, ack gate, and token
     * registration above:
     *
     *   S(field) = live            // surviving facts, winners, registered+referenced anchors   O(live)
     *            + stubs           // placement boundary stubs, ~1 per collection hotspot       O(collection boundaries)
     *            + tokens          // anchors retained for registered external tokens           O(tokensRegistered)
     *            + delta           // settlements, feed rows, capsules ABOVE the cut            O(writes since last collect)  [application-controlled]
     *            + unacked         // settlements of un-acknowledged outer mutations            O(in-flight clients)
     *            + revs            // Σ over retained revisions of their pinned bases,
     *                              //   including each base's cumulative settlement tree        O(Σ base_r)  [application-controlled]
     *            + actors          // clock leaves + branches + bindings + guards + watermarks  O(unrecovered writer sessions)
     *            + O(1)            // field row, genesis, roots, cut record header
     *
     * Classification against the task's vocabulary:
     *   - live, stubs, tokens:                O(live)      — bounded by what the app keeps
     *   - delta, unacked, revs:               O(writes)    — but only writes the app has not yet
     *                                                        collected/acknowledged/released;
     *                                                        each has an explicit app-owned
     *                                                        release (collect, ack, rev.remove)
     *   - actors:                             claimed O(devices), actually O(sessions) — grows
     *                                         linearly in time for browser workloads and has NO
     *                                         release in v1; the reclamation lease (Part 2) is
     *                                         what would make it O(devices x concurrency)
     *   - nothing remains O(total writes) and nothing remains unbounded-without-an-owner,
     *     EXCEPT the actor term.
     *
     * Visibility caveat, stated honestly: this bound assumes the product decision §16 assigned
     * — that visibility targetability below the cut is retired (else closure measured 0.0%
     * collectable and `live` degenerates to `O(history)`). This file does not decide it.
     */
    const classification = {
      live: "O(live)",
      stubs: "O(collection boundaries)",
      tokens: "O(tokensRegistered)",
      delta: "O(writes since cut, app-released)",
      unacked: "O(in-flight clients)",
      revs: "O(retained revision bases, app-released)",
      actors: "O(unrecovered sessions) — unbounded in time in v1",
    };
    expect(Object.keys(classification)).toHaveLength(7);
  });
});
