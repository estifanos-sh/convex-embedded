import { describe, expect, it } from "vitest";

/**
 * Executable model for the refusal blast radius reopened by COLLECTION.md §15 and left open by
 * §14.B: an offline session whose first group referencing collected content is refused, and how
 * much of the session survives under each candidate disposition.
 *
 * Research only: this is not a corpus subject and pins no law. The admission machinery below is a
 * direct transcription of the registered rules, cited inline:
 *
 * - `law:crdt-sparse-causal-context` — one engine-derived sparse context root per group; each
 *   actor leaf stores the greatest applied counter; never a caller-selected dependency array.
 * - `law:crdt-frontier-heads` — membership is `settlement == applied && counter <= clock[actor]`;
 *   settlement classification precedes the clock comparison, so "a rejected dependency remains
 *   `dependencyRejected`"; actor histories are linear; only equal own-actor components admit.
 * - `law:crdt-group-rejections` — `dependencyRejected` is a durable terminal member of the closed
 *   rejection union.
 * - `law:replay-causal-pipeline` — "A rejected prerequisite refuses descendants, while independent
 *   work continues."
 * - `law:crdt-binding-recovery` / `law:crdt-binding-refusal-order` — a terminal refusal blocks
 *   dependent authoring until the application removes the refused groups, dependents first.
 * - CHECKPOINT.md capsule codec — `noEffect` (tag 0x80) preserves an authored operation with no
 *   permanent merge fact; `law:crdt-full-fold-base-codec` already registers that "an applied
 *   semantic no-op advances the causal root but may leave the merge-state roots unchanged".
 *
 * The questions run rather than argued:
 *   Q1  Is the cascade really 100% of the session suffix, including groups that reference nothing
 *       collected and touch other containers?
 *   Q2  Can a vacuous collected reference (a redundant concurrent delete) settle `applied` with a
 *       registered no-effect record instead of being refused, and is that observation-equivalent?
 *   Q3  Can the dependency relation be narrowed from context membership to output reference, and
 *       at what layer (hosted admission vs local outbox)?
 *   Q4  Is relocation a guess? (Two individually deterministic boundary rules are run against the
 *       same intent and compared.)
 */

type Ref = string & {};

type Op =
  | { op: "insert"; ch: string; after: Ref | "start"; out: Ref }
  | { op: "retract"; targets: Ref[] };

interface Group {
  id: { actor: string; counter: number };
  /** Engine-derived sparse context: actor -> greatest locally applied counter. */
  context: ReadonlyMap<string, number>;
  records: Op[];
}

type Settlement =
  | { kind: "applied"; noEffect: boolean }
  | { kind: "rejected"; code: "invalidGroup" | "dependencyRejected" };

type RelocateRule = "left" | "right";

interface AdmitMode {
  /** Proposal A: a retraction whose referents are all below the collected cut is a no-effect. */
  vacuity?: boolean;
  /** D2·A-style relocation, parameterized to expose that the boundary choice is a guess. */
  relocate?: RelocateRule;
}

const gkey = (actor: string, counter: number) => `${actor}:${counter}`;

/** `law:crdt-settlement-fingerprint`: equality is over the complete canonical group bytes. */
const fingerprint = (g: Group) =>
  JSON.stringify({
    id: g.id,
    context: [...g.context.entries()].sort(([a], [b]) => (a < b ? -1 : 1)),
    records: g.records,
  });

class Host {
  clock = new Map<string, number>();
  settlements = new Map<string, Settlement>();
  elements = new Map<Ref, { ch: string; retracted: boolean }>();
  order: Ref[] = [];
  collected = new Set<Ref>();
  /** Pre-collection neighborhood, retained only so the relocation counterfactual can resolve. */
  private boundary = new Map<Ref, { left: Ref | "start"; right: Ref | null }>();

  clone(): Host {
    const h = new Host();
    h.clock = new Map(this.clock);
    h.settlements = new Map(this.settlements);
    h.elements = new Map([...this.elements].map(([k, v]) => [k, { ...v }]));
    h.order = [...this.order];
    h.collected = new Set(this.collected);
    return h;
  }

  /** COLLECTION.md §S: explicit call, removes what nothing surviving references. */
  collect(refs: Ref[]) {
    for (const ref of refs) {
      const i = this.order.indexOf(ref);
      const left = this.order.slice(0, i).findLast((r) => !refs.includes(r)) ?? "start";
      const right = this.order.slice(i + 1).find((r) => !refs.includes(r)) ?? null;
      this.boundary.set(ref, { left, right });
      this.elements.delete(ref);
      this.order.splice(i, 1);
      this.collected.add(ref);
    }
  }

  admit(group: Group, mode: AdmitMode = {}): Settlement {
    const settle = (s: Settlement): Settlement => {
      this.settlements.set(gkey(group.id.actor, group.id.counter), s);
      if (s.kind === "applied") this.clock.set(group.id.actor, group.id.counter);
      return s;
    };

    // law:crdt-frontier-heads — settlement classification precedes the clock comparison. A leaf
    // at or below the hosted applied component matches a root the host already advanced to, where
    // rejected counters are sealed gaps and not members. Only the excess above that frontier is an
    // unresolved claim, and each excess counter classifies by its settlement first: rejected is
    // terminal `dependencyRejected`, absent is the nonterminal missing-context park.
    for (const [actor, upTo] of group.context) {
      const applied = this.clock.get(actor) ?? 0;
      for (let c = applied + 1; c <= upTo; c++) {
        const s = this.settlements.get(gkey(actor, c));
        if (s?.kind === "rejected") return settle({ kind: "rejected", code: "dependencyRejected" });
        if (!s) throw new Error(`parked: unknown context root (${actor}:${c} absent)`);
      }
    }
    const own = group.context.get(group.id.actor) ?? 0;
    const hosted = this.clock.get(group.id.actor) ?? 0;
    if (own < hosted) throw new Error(`terminal actor fork: own leaf ${own} vs hosted ${hosted}`);
    if (group.id.counter <= hosted) throw new Error("sealed gap or retry");

    const staged: (() => void)[] = [];
    let anyEffect = false;
    const minted = new Set<Ref>();
    for (const record of group.records) {
      if (record.op === "insert") {
        let after = record.after;
        if (after !== "start" && this.collected.has(after)) {
          if (!mode.relocate) return settle({ kind: "rejected", code: "invalidGroup" });
          const b = this.boundary.get(after)!;
          after = mode.relocate === "left" ? b.left : (b.right ?? b.left);
          if (after !== "start" && !this.elements.has(after)) after = "start";
          // relocate-right lands *before* the right boundary: model as after its predecessor.
          if (mode.relocate === "right" && after !== "start") {
            const i = this.order.indexOf(after);
            after = i > 0 ? this.order[i - 1] : "start";
          }
        } else if (after !== "start" && !this.elements.has(after) && !minted.has(after)) {
          return settle({ kind: "rejected", code: "invalidGroup" });
        }
        minted.add(record.out);
        anyEffect = true;
        const resolved = after;
        staged.push(() => {
          this.elements.set(record.out, { ch: record.ch, retracted: false });
          const at = resolved === "start" ? 0 : this.order.indexOf(resolved) + 1;
          this.order.splice(at, 0, record.out);
        });
      } else {
        const collectedTargets = record.targets.filter((t) => this.collected.has(t));
        const survivors = record.targets.filter((t) => this.elements.has(t) || minted.has(t));
        if (collectedTargets.length + survivors.length !== record.targets.length) {
          return settle({ kind: "rejected", code: "invalidGroup" });
        }
        if (collectedTargets.length > 0 && !mode.vacuity) {
          // §S "Collected reference: refused, in all seven containers."
          return settle({ kind: "rejected", code: "invalidGroup" });
        }
        if (survivors.length > 0) anyEffect = true;
        staged.push(() => {
          for (const t of survivors) {
            const e = this.elements.get(t);
            if (e) e.retracted = true;
          }
        });
      }
    }
    for (const apply of staged) apply();
    return settle({ kind: "applied", noEffect: !anyEffect });
  }

  visible(): string {
    return this.order
      .map((r) => this.elements.get(r)!)
      .filter((e) => !e.retracted)
      .map((e) => e.ch)
      .join("");
  }
}

/**
 * An offline field session for one actor. Contexts are engine-derived from the locally applied
 * state (`law:crdt-sparse-causal-context`): the pulled base plus every earlier own group, which is
 * why the leaf for the own actor is always `counter - 1` — the session applied its own work.
 */
class Session {
  private counter = 0;
  readonly groups: Group[] = [];
  constructor(
    readonly actor: string,
    private base: ReadonlyMap<string, number>,
  ) {}

  author(records: Op[]): Group {
    this.counter += 1;
    const context = new Map(this.base);
    if (this.counter > 1) context.set(this.actor, this.counter - 1);
    const group: Group = { id: { actor: this.actor, counter: this.counter }, context, records };
    this.groups.push(group);
    return group;
  }

  mint(ord: number): Ref {
    return `${this.actor}:${this.counter + 1}:${ord}`;
  }
}

/** Outputs of `groups`, transitively closed over the session's own output references. */
function dependentClosure(groups: Group[], seeds: Group[]): Set<Group> {
  const refused = new Set(seeds);
  const outputs = new Set<Ref>();
  for (const g of refused) {
    for (const r of g.records) if (r.op === "insert") outputs.add(r.out);
  }
  let grew = true;
  while (grew) {
    grew = false;
    for (const g of groups) {
      if (refused.has(g)) continue;
      const references = g.records.some((r) =>
        r.op === "insert"
          ? r.after !== "start" && outputs.has(r.after)
          : r.targets.some((t) => outputs.has(t)),
      );
      if (references) {
        refused.add(g);
        for (const r of g.records) if (r.op === "insert") outputs.add(r.out);
        grew = true;
      }
    }
  }
  return refused;
}

/**
 * Proposal B's mechanical rebase of a never-submitted independent suffix: identical records, the
 * refused own counters dropped from the leaf. The changed leaf changes the canonical bytes, so
 * this is a replacement, not a retry (`law:crdt-settlement-fingerprint`); today only the
 * application may author one (REPLAY-BUNDLE.md: "A replacement is a new application-authored
 * mutation with new identities, never a changed fingerprint under the old bundle").
 */
function rebase(group: Group, refusedCounters: Set<number>): Group {
  let leaf = group.id.counter - 1;
  while (leaf > 0 && refusedCounters.has(leaf)) leaf -= 1;
  const context = new Map(group.context);
  if (leaf === 0) context.delete(group.id.actor);
  else context.set(group.id.actor, leaf);
  return { ...group, context };
}

/** Shared fixture: a hosted document "abcXdef" whose X was retracted by B and then collected. */
function hostedBase(): { host: Host; x: Ref; anchors: Record<string, Ref> } {
  const host = new Host();
  const b = new Session("B", new Map());
  const refs: Ref[] = [];
  let after: Ref | "start" = "start";
  for (const ch of "abcXdef") {
    const out = b.mint(0);
    host.admit(b.author([{ op: "insert", ch, after, out }]));
    refs.push(out);
    after = out;
  }
  const x = refs[3];
  host.admit(b.author([{ op: "retract", targets: [x] }]));
  host.collect([x]);
  const [a, bb, c, , d, e, f] = refs;
  return { host, x, anchors: { a, b: bb, c, d, e, f } };
}

/** One offline session of `n` groups whose group at `triggerAt` (1-based) is the trigger. */
function offlineSession(
  base: Host,
  n: number,
  triggerAt: number,
  trigger: (s: Session, x: Ref) => Op[],
  x: Ref,
  anchor: Ref,
): Session {
  const s = new Session("A", new Map(base.clock));
  let last: Ref = anchor;
  for (let i = 1; i <= n; i++) {
    if (i === triggerAt) {
      s.author(trigger(s, x));
      continue;
    }
    const out = s.mint(0);
    s.author([{ op: "insert", ch: String.fromCharCode(64 + (i % 26)), after: last, out }]);
    last = out;
  }
  return s;
}

const survival = (settled: Settlement[]) => settled.filter((s) => s.kind === "applied").length;

describe("Q1 · the cascade under v1 as written", () => {
  it("terminally rejects 100% of the session suffix after the first refusal, not a fraction", () => {
    const { host, x, anchors } = hostedBase();
    const n = 40;
    const triggerAt = 15;
    const session = offlineSession(
      host,
      n,
      triggerAt,
      (_, cx) => [{ op: "retract", targets: [cx] }],
      x,
      anchors.c,
    );

    const settled = session.groups.map((g) => host.admit(g));

    expect(settled[triggerAt - 1]).toEqual({ kind: "rejected", code: "invalidGroup" });
    for (let i = triggerAt; i < n; i++) {
      expect(settled[i]).toEqual({ kind: "rejected", code: "dependencyRejected" });
    }
    expect(survival(settled)).toBe(triggerAt - 1);
  });

  it("cascades through groups that reference nothing collected and touch other content", () => {
    const { host, x, anchors } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    s.author([{ op: "retract", targets: [x] }]);
    // A completely unrelated edit: new content anchored on surviving element `f`.
    const out = s.mint(0);
    const unrelated = s.author([{ op: "insert", ch: "Z", after: anchors.f, out }]);

    host.admit(s.groups[0]);
    const settledUnrelated = host.admit(unrelated);

    // The unrelated group names no collected identity and no refused output — its only tie to the
    // refusal is the engine-derived context leaf A->1, which is unavoidable in a linear history.
    expect(unrelated.records.every((r) => r.op === "insert" && r.after === anchors.f)).toBe(true);
    expect(unrelated.context.get("A")).toBe(1);
    expect(settledUnrelated).toEqual({ kind: "rejected", code: "dependencyRejected" });
  });

  it("the cascade position is exact: survival is always the pre-trigger prefix", () => {
    for (const triggerAt of [1, 10, 20, 39]) {
      const { host, x, anchors } = hostedBase();
      const session = offlineSession(
        host,
        40,
        triggerAt,
        (_, cx) => [{ op: "retract", targets: [cx] }],
        x,
        anchors.c,
      );
      const settled = session.groups.map((g) => host.admit(g));
      expect(survival(settled)).toBe(triggerAt - 1);
    }
  });

  it("recovery discards the whole refused suffix, dependents first, before authoring resumes", () => {
    const { host, x, anchors } = hostedBase();
    const n = 40;
    const triggerAt = 15;
    const session = offlineSession(
      host,
      n,
      triggerAt,
      (_, cx) => [{ op: "retract", targets: [cx] }],
      x,
      anchors.c,
    );
    const settled = session.groups.map((g) => host.admit(g));

    // law:crdt-binding-refusal-order — descendants before every refusal they depend on.
    const refusals = session.groups.filter((_, i) => settled[i].kind === "rejected");
    const removalOrder = [...refusals].sort((a, b) => b.id.counter - a.id.counter);
    expect(refusals).toHaveLength(n - triggerAt + 1);
    expect(removalOrder[removalOrder.length - 1].id.counter).toBe(triggerAt);
  });
});

describe("Q2 · vacuity: the redundant concurrent delete need not be terminal", () => {
  it("a retraction wholly below the collected cut settles applied as a registered no-effect", () => {
    const { host, x } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    const g = s.author([{ op: "retract", targets: [x] }]);

    const settled = host.admit(g, { vacuity: true });

    expect(settled).toEqual({ kind: "applied", noEffect: true });
    // The applied no-op advances the causal clock (law:crdt-full-fold-base-codec), which is what
    // keeps every later context leaf resolvable — the cascade never starts.
    expect(host.clock.get("A")).toBe(1);
  });

  it("removes the common trigger: the whole session survives", () => {
    const { host, x, anchors } = hostedBase();
    const n = 40;
    const session = offlineSession(
      host,
      n,
      15,
      (_, cx) => [{ op: "retract", targets: [cx] }],
      x,
      anchors.c,
    );

    const settled = session.groups.map((g) => host.admit(g, { vacuity: true }));

    expect(survival(settled)).toBe(n);
  });

  it("is observation-equivalent to the world where the content was never collected", () => {
    // World V: X retracted by B, collected, then A's redundant retract admits as no-effect.
    const v = hostedBase();
    const sv = offlineSession(
      v.host,
      12,
      4,
      (_, cx) => [{ op: "retract", targets: [cx] }],
      v.x,
      v.anchors.c,
    );
    const settledV = sv.groups.map((g) => v.host.admit(g, { vacuity: true }));

    // World W: identical history except collection never ran; the retract applies normally.
    const w = (() => {
      const host = new Host();
      const b = new Session("B", new Map());
      let after: Ref | "start" = "start";
      const refs: Ref[] = [];
      for (const ch of "abcXdef") {
        const out = b.mint(0);
        host.admit(b.author([{ op: "insert", ch, after, out }]));
        refs.push(out);
        after = out;
      }
      host.admit(b.author([{ op: "retract", targets: [refs[3]] }]));
      return { host, x: refs[3], c: refs[2] };
    })();
    const sw = offlineSession(
      w.host,
      12,
      4,
      (_, cx) => [{ op: "retract", targets: [cx] }],
      w.x,
      w.c,
    );
    const settledW = sw.groups.map((g) => w.host.admit(g));

    expect(v.host.visible()).toBe(w.host.visible());
    expect(settledV.map((s) => s.kind)).toEqual(settledW.map((s) => s.kind));
  });

  it("a mixed retraction filters to survivors without guessing: the vacuous part is proven", () => {
    const { host, x, anchors } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    const g = s.author([{ op: "retract", targets: [x, anchors.e] }]);

    const settled = host.admit(g, { vacuity: true });

    expect(settled).toEqual({ kind: "applied", noEffect: false });
    expect(host.visible()).toBe("abcdf");
  });
});

describe("Q4 · relocation is a guess: two defensible boundary rules disagree", () => {
  it("produces different documents from the same authored intent", () => {
    const build = (rule: RelocateRule) => {
      const { host, x, anchors } = hostedBase();
      // A's frozen view predates C's concurrent insert into the collapsed gap's neighborhood.
      const preClock = new Map(host.clock);
      const c = new Session("C", new Map(host.clock));
      const q = c.mint(0);
      host.admit(c.author([{ op: "insert", ch: "Q", after: anchors.c, out: q }]));
      // A authored "P immediately after X" while X still existed in A's view.
      const a = new Session("A", preClock);
      const p = a.mint(0);
      host.admit(a.author([{ op: "insert", ch: "P", after: x, out: p }]), { relocate: rule });
      return host.visible();
    };

    const left = build("left");
    const right = build("right");

    expect(left).toBe("abcPQdef");
    expect(right).toBe("abcQPdef");
    expect(left).not.toBe(right);
  });
});

describe("Q3 · narrowing the dependency relation", () => {
  it("hosted admission cannot narrow it: the context leaf is committed canonical bytes", () => {
    const { host, x, anchors } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    s.author([{ op: "retract", targets: [x] }]);
    const out = s.mint(0);
    const dependentByContextOnly = s.author([{ op: "insert", ch: "Z", after: anchors.f, out }]);
    host.admit(s.groups[0]);

    // Admitting it "with the rejected counter excluded" requires a different leaf, which is a
    // different fingerprint — a different group, not this one (law:crdt-settlement-fingerprint).
    const narrowed = rebase(dependentByContextOnly, new Set([1]));
    expect(fingerprint(narrowed)).not.toBe(fingerprint(dependentByContextOnly));
    expect(host.admit(dependentByContextOnly)).toEqual({
      kind: "rejected",
      code: "dependencyRejected",
    });
  });

  it("output-reference closure is computable from the codec: records name every referent", () => {
    const { host, x, anchors } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    const trigger = s.author([{ op: "insert", ch: "T", after: x, out: s.mint(0) }]);
    const t = trigger.records[0].op === "insert" ? trigger.records[0].out : "";
    const dep1 = s.author([{ op: "insert", ch: "U", after: t, out: s.mint(0) }]);
    const u = dep1.records[0].op === "insert" ? dep1.records[0].out : "";
    const dep2 = s.author([{ op: "retract", targets: [u] }]);
    const indep = s.author([{ op: "insert", ch: "V", after: anchors.f, out: s.mint(0) }]);

    const closure = dependentClosure(s.groups, [trigger]);

    expect(closure.has(trigger)).toBe(true);
    expect(closure.has(dep1)).toBe(true);
    expect(closure.has(dep2)).toBe(true);
    expect(closure.has(indep)).toBe(false);
  });

  it("a local rebase of the never-submitted independent suffix preserves everything but the true dependents", () => {
    const { host, x, anchors } = hostedBase();
    const n = 40;
    const s = new Session("A", new Map(host.clock));
    let last: Ref = anchors.c;
    let triggerOut = "";
    for (let i = 1; i <= n; i++) {
      if (i === 15) {
        const g = s.author([{ op: "insert", ch: "T", after: x, out: s.mint(0) }]);
        triggerOut = g.records[0].op === "insert" ? g.records[0].out : "";
      } else if (i === 16 || i === 17) {
        const g = s.author([{ op: "insert", ch: "t", after: triggerOut, out: s.mint(0) }]);
        triggerOut = g.records[0].op === "insert" ? g.records[0].out : "";
      } else {
        const out = s.mint(0);
        s.author([{ op: "insert", ch: String.fromCharCode(96 + (i % 26)), after: last, out }]);
        last = out;
      }
    }

    // The prefix and the trigger reach the host; the trigger is refused; the local scheduler holds
    // the suffix back (law:replay-causal-pipeline: a rejected prerequisite refuses descendants).
    const settledPrefix = s.groups.slice(0, 15).map((g) => host.admit(g));
    expect(settledPrefix[14]).toEqual({ kind: "rejected", code: "invalidGroup" });

    const refusedClosure = dependentClosure(s.groups, [s.groups[14]]);
    const refusedCounters = new Set([...refusedClosure].map((g) => g.id.counter));
    const suffix = s.groups.slice(15);
    const independents = suffix.filter((g) => !refusedClosure.has(g));
    const settledRebased = independents.map((g) => host.admit(rebase(g, refusedCounters)));

    expect(refusedClosure.size).toBe(3);
    expect(settledRebased.every((r) => r.kind === "applied")).toBe(true);
    expect(survival(settledPrefix) + settledRebased.length).toBe(n - 3);
  });

  it("the rebased world equals the world where the refused groups were never authored", () => {
    const build = (mode: "rebase" | "never") => {
      const { host, x, anchors } = hostedBase();
      const s = new Session("A", new Map(host.clock));
      let last: Ref = anchors.c;
      const authored: Group[] = [];
      for (let i = 1; i <= 12; i++) {
        if (i === 5) {
          authored.push(s.author([{ op: "insert", ch: "T", after: x, out: s.mint(0) }]));
        } else {
          const out = s.mint(0);
          authored.push(
            s.author([{ op: "insert", ch: String.fromCharCode(96 + i), after: last, out }]),
          );
          last = out;
        }
      }
      const refused = new Set([5]);
      for (const g of authored) {
        if (g.id.counter < 5) host.admit(g);
        else if (g.id.counter === 5 && mode === "rebase") host.admit(g);
        else if (g.id.counter > 5) host.admit(rebase(g, refused));
        // mode === "never": counter 5 is an abandoned attempt — a permanently sealed gap
        // (law:crdt-actor-session), which later groups legally skip.
      }
      return host;
    };

    const rebased = build("rebase");
    const never = build("never");

    expect(rebased.visible()).toBe(never.visible());
    // The one difference is honest: the rebased world retains the terminal refusal record.
    expect(rebased.settlements.get(gkey("A", 5))).toEqual({
      kind: "rejected",
      code: "invalidGroup",
    });
    expect(never.settlements.get(gkey("A", 5))).toBeUndefined();
  });

  it("rebase breaks same-actor causal delivery, and that cost is visible, not hidden", () => {
    const { host, x, anchors } = hostedBase();
    const s = new Session("A", new Map(host.clock));
    s.author([{ op: "insert", ch: "T", after: x, out: s.mint(0) }]);
    const out = s.mint(0);
    const later = s.author([{ op: "insert", ch: "L", after: anchors.f, out }]);

    host.admit(s.groups[0]);
    host.admit(rebase(later, new Set([1])));

    // A reader now observes L without T — a state the author never saw. Under refuse-everywhere
    // this state is unreachable; under rebase it is the price of keeping L at all.
    expect(host.visible()).toContain("L");
    expect(host.visible()).not.toContain("T");
  });
});

describe("survival summary across dispositions", () => {
  it("measures one 40-group session per disposition, trigger at group 15", () => {
    const n = 40;
    const measure = (
      trigger: (s: Session, x: Ref) => Op[],
      mode: AdmitMode,
      withRebase: boolean,
    ): number => {
      const { host, x, anchors } = hostedBase();
      const session = offlineSession(host, n, 15, trigger, x, anchors.c);
      const settled: Settlement[] = [];
      for (const g of session.groups) settled.push(host.admit(g, mode));
      if (!withRebase) return survival(settled);
      const refusedSeeds = session.groups.filter(
        (_, i) => settled[i].kind === "rejected" && i === 14,
      );
      if (refusedSeeds.length === 0) return survival(settled);
      const closure = dependentClosure(session.groups, refusedSeeds);
      const counters = new Set([...closure].map((g) => g.id.counter));
      const host2 = hostedBase().host;
      let count = 0;
      for (const g of session.groups) {
        if (closure.has(g)) {
          if (g.id.counter === 15) host2.admit(g, mode);
          continue;
        }
        const settled2 = host2.admit(rebase(g, counters), mode);
        if (settled2.kind === "applied") count += 1;
      }
      return count;
    };

    const redundantDelete = (_: Session, cx: Ref): Op[] => [{ op: "retract", targets: [cx] }];
    const dependentInsert = (s: Session, cx: Ref): Op[] => [
      { op: "insert", ch: "T", after: cx, out: s.mint(0) },
    ];

    const table = {
      "vacuous trigger · v1 refuse-everywhere": measure(redundantDelete, {}, false),
      "vacuous trigger · with no-effect admission": measure(
        redundantDelete,
        { vacuity: true },
        false,
      ),
      "dependent trigger · v1 refuse-everywhere": measure(dependentInsert, {}, false),
      "dependent trigger · with no-effect admission": measure(
        dependentInsert,
        { vacuity: true },
        false,
      ),
      "dependent trigger · with local rebase of independents": measure(
        dependentInsert,
        { vacuity: true },
        true,
      ),
      "dependent trigger · relocate (guessing)": measure(
        dependentInsert,
        { relocate: "left" },
        false,
      ),
    };

    expect(table).toEqual({
      "vacuous trigger · v1 refuse-everywhere": 14,
      "vacuous trigger · with no-effect admission": 40,
      "dependent trigger · v1 refuse-everywhere": 14,
      "dependent trigger · with no-effect admission": 14,
      "dependent trigger · with local rebase of independents": 39,
      "dependent trigger · relocate (guessing)": 40,
    });
  });
});
