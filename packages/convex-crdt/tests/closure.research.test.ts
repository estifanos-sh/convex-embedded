import { describe, expect, it } from "vitest";

/**
 * Executable model for the collection predicate COLLECTION.md §S stated and §15 attacked:
 *
 *   "An element is collectible only if nothing surviving references it."
 *
 * §15 found the predicate circular ("surviving" is its own output) and the reference enumeration
 * (placement anchor, mark boundary, revision cut) incomplete. This file answers the question that
 * decides viability: under the COMPLETE reference set, does anything actually collect?
 *
 * 1. It fixes the predicate as a least-fixed-point set closure and demonstrates it is well-defined,
 *    computable, and different from the greatest-fixed-point reading exactly where §15 said.
 * 2. It models the complete reference set from the actual codec — placement anchors and fallbacks
 *    (DESIGN.md "sequence subtrees retain every placement and fallback", "tree indexes retain every
 *    placement fallback"; CHECKPOINT.md §Stable-token lower bound), move targets (DESIGN.md
 *    "losing moves must remain addressable"), frozen retraction coverage (DESIGN.md coverage
 *    chunks; CHECKPOINT.md page-kind-three retraction aggregates), mark boundary anchors and
 *    author-cut provenance (PRIMITIVES.md §Text-mark boundary affinity; CHECKPOINT.md
 *    "History retains ... stable scalar-gap anchors ... author-context membership"), visibility
 *    targets (PRIMITIVES.md §group.actor-scoped-visibility; DESIGN.md "A visibility capsule
 *    identifies the bounded facts contributed by its target group"), revision cuts
 *    (DESIGN.md crdtRootPins/revisionFields), and the standing hideability of every applied group
 *    (law:noun-crdt: "no retirement horizon after which an older group ceases to be a legal
 *    target"; law:crdt-v1-no-session-retirement: actors are never retired).
 * 3. It measures collection yield on realistic workloads under four nested reference tiers, from
 *    the incomplete enumerated set §S wrote down to the set v1's own semantics force.
 *
 * Research only: not a corpus subject, pins no law. Do not modify COLLECTION.md from this file;
 * it exists to run the argument rather than have it.
 */

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

type FactKind =
  | "textRun" // one textInsert: a run of scalars under one OperationId
  | "seqInsert" // sequence element + its initial placement
  | "move" // a new placement fact for an existing element (old placement retained as fallback)
  | "retract" // frozen-coverage retraction (text/sequence)
  | "markAssign" // text mark with derived boundary anchors and author-cut provenance
  | "registerAssign" // one register/map candidate for a semantic key
  | "visibilityAssign"; // control group targeting a prior ordinary group

interface Fact {
  id: number;
  kind: FactKind;
  group: number;
  actor: number;
  bytes: number;
  /** placement anchor: the fact whose scalar/position this insert or move is placed after */
  anchor?: number;
  /** move: the moved element; visibilityAssign: the target group id */
  target?: number;
  /** retract: covered content facts (frozen coverage set) */
  coverage?: readonly number[];
  /** mark: derived zero-width boundary anchor facts (may lie OUTSIDE the covered range) */
  boundaryAnchors?: readonly number[];
  /** mark: covered text-insert operations (author-cut provenance / initial coverage) */
  provenance?: readonly number[];
  /** register/map: semantic key; higher fact id = higher priority (later assign wins) */
  key?: string;
  /** move: the placement fact this move supersedes (retained as fallback) */
  supersedes?: number;
  visible?: boolean; // visibilityAssign payload
}

class History {
  facts: Fact[] = [];
  private nextGroup = 0;

  group(): number {
    return this.nextGroup++;
  }

  private push(f: Omit<Fact, "id">): number {
    const id = this.facts.length;
    this.facts.push({ ...f, id });
    return id;
  }

  textRun(actor: number, group: number, anchor: number | undefined, chars: number): number {
    return this.push({ kind: "textRun", group, actor, bytes: 30 + chars, anchor });
  }

  seqInsert(actor: number, group: number, anchor: number | undefined): number {
    return this.push({ kind: "seqInsert", group, actor, bytes: 60, anchor });
  }

  move(actor: number, group: number, element: number, anchor: number, supersedes: number): number {
    return this.push({
      kind: "move",
      group,
      actor,
      bytes: 55,
      target: element,
      anchor,
      supersedes,
    });
  }

  retract(actor: number, group: number, coverage: readonly number[]): number {
    return this.push({ kind: "retract", group, actor, bytes: 30 + 27 * coverage.length, coverage });
  }

  markAssign(
    actor: number,
    group: number,
    provenance: readonly number[],
    boundaryAnchors: readonly number[],
  ): number {
    return this.push({
      kind: "markAssign",
      group,
      actor,
      bytes: 90 + 27 * boundaryAnchors.length,
      provenance,
      boundaryAnchors,
    });
  }

  registerAssign(actor: number, group: number, key: string): number {
    return this.push({ kind: "registerAssign", group, actor, bytes: 70, key });
  }

  visibilityAssign(actor: number, group: number, targetGroup: number, visible: boolean): number {
    return this.push({
      kind: "visibilityAssign",
      group,
      actor,
      bytes: 60,
      target: targetGroup,
      visible,
    });
  }
}

/** Facts needed to render the CURRENT materialized view: the minimal "live" set. */
function renderSet(h: History): Set<number> {
  const retracted = new Set<number>();
  for (const f of h.facts) if (f.kind === "retract") for (const c of f.coverage!) retracted.add(c);

  const hiddenGroups = new Set<number>();
  for (const f of h.facts) {
    if (f.kind !== "visibilityAssign") continue;
    if (f.visible) hiddenGroups.delete(f.target!);
    else hiddenGroups.add(f.target!);
  }

  const live = new Set<number>();
  const winners = new Map<string, number>();
  const currentPlacement = new Map<number, number>(); // element -> latest move fact
  for (const f of h.facts) {
    if (f.kind === "move") currentPlacement.set(f.target!, f.id);
  }
  for (const f of h.facts) {
    if (hiddenGroups.has(f.group)) continue;
    if ((f.kind === "textRun" || f.kind === "seqInsert") && !retracted.has(f.id)) live.add(f.id);
    if (f.kind === "registerAssign") winners.set(f.key!, f.id); // last visible assign wins
    if (f.kind === "markAssign" && f.provenance!.some((p) => live.has(p))) live.add(f.id);
  }
  for (const w of winners.values()) live.add(w);
  for (const [element, mv] of currentPlacement) if (live.has(element)) live.add(mv);
  return live;
}

// ---------------------------------------------------------------------------
// Reference edges, by kind
// ---------------------------------------------------------------------------

type EdgeKind =
  | "placementAnchor" // DESIGN.md child-index Anchor (PositionId/ScalarId); origin-reference placement
  | "placementFallback" // DESIGN.md:490,494; CHECKPOINT.md:975 — every superseded placement retained
  | "moveTarget" // a move fact names the element it moved
  | "retractCoverage" // DESIGN.md coverage chunks; frozen coverage names covered ids
  | "markBoundary" // PRIMITIVES.md derived start/end anchors (zero-width, outside the range)
  | "markProvenance" // PRIMITIVES.md "retain enough author-cut provenance"; CHECKPOINT.md:161
  | "suppression" // retained-but-retracted content needs its retractors retained, or it resurrects
  | "visibilityTarget" // DESIGN.md:550 — a visibility capsule identifies its target group's facts
  | "siblingCandidate" // DESIGN.md:393 hidden-leader fallback; CHECKPOINT.md:149 retractor revival
  | "revisionCut"; // DESIGN.md crdtRootPins — modeled as roots, not edges, in this file

interface Graph {
  /** adjacency: node -> referenced nodes. Virtual cluster nodes get ids >= facts.length. */
  adj: Map<number, number[]>;
  nodeCount: number;
}

function buildGraph(h: History, kinds: ReadonlySet<EdgeKind>): Graph {
  const adj = new Map<number, number[]>();
  let nodeCount = h.facts.length;
  const edge = (from: number, to: number) => {
    let list = adj.get(from);
    if (!list) adj.set(from, (list = []));
    list.push(to);
  };

  const groupFacts = new Map<number, number[]>();
  for (const f of h.facts) {
    let list = groupFacts.get(f.group);
    if (!list) groupFacts.set(f.group, (list = []));
    list.push(f.id);
  }

  for (const f of h.facts) {
    if (kinds.has("placementAnchor") && f.anchor !== undefined) edge(f.id, f.anchor);
    if (kinds.has("moveTarget") && f.kind === "move") edge(f.id, f.target!);
    if (kinds.has("placementFallback") && f.kind === "move") {
      // The element's identity keeps every placement fallback addressable; retaining the element
      // therefore retains its whole move history, and each retained move re-enters via moveTarget.
      edge(f.target!, f.id);
      edge(f.id, f.supersedes!);
    }
    if (kinds.has("retractCoverage") && f.kind === "retract")
      for (const c of f.coverage!) edge(f.id, c);
    if (kinds.has("suppression") && f.kind === "retract")
      // If a covered fact is retained (as an anchor, fallback, or provenance target), the
      // retraction that keeps it absent must be retained with it; collecting the retraction alone
      // resurrects deleted content. The edge runs target -> retractor so a wholly dead cluster
      // (targets and retraction together) still collects as a set.
      for (const c of f.coverage!) edge(c, f.id);
    if (kinds.has("markBoundary") && f.kind === "markAssign")
      for (const a of f.boundaryAnchors!) edge(f.id, a);
    if (kinds.has("markProvenance") && f.kind === "markAssign")
      for (const p of f.provenance!) edge(f.id, p);
    if (kinds.has("visibilityTarget") && f.kind === "visibilityAssign")
      for (const t of groupFacts.get(f.target!) ?? []) edge(f.id, t);
  }

  if (kinds.has("siblingCandidate")) {
    // Register/map keys: hiding the current winner's group must promote the next surviving
    // candidate (DESIGN.md:393-395), so retaining any candidate for a key retains them all.
    const byKey = new Map<string, number[]>();
    for (const f of h.facts) {
      if (f.kind !== "registerAssign") continue;
      let list = byKey.get(f.key!);
      if (!list) byKey.set(f.key!, (list = []));
      list.push(f.id);
    }
    for (const candidates of byKey.values()) {
      if (candidates.length < 2) continue;
      const cluster = nodeCount++;
      for (const c of candidates) {
        edge(c, cluster);
        edge(cluster, c);
      }
    }
    // Overlapping retractors: hiding one of two retractors covering the same target must keep the
    // target absent, and hiding the second must revive it (CHECKPOINT.md:149-151) — so retaining
    // any retractor of a target retains every retractor of that target, and the target's bytes.
    const byTarget = new Map<number, number[]>();
    for (const f of h.facts) {
      if (f.kind !== "retract") continue;
      for (const c of f.coverage!) {
        let list = byTarget.get(c);
        if (!list) byTarget.set(c, (list = []));
        list.push(f.id);
      }
    }
    for (const [target, retractors] of byTarget) {
      if (retractors.length < 2) continue;
      const cluster = nodeCount++;
      edge(cluster, target);
      for (const r of retractors) {
        edge(r, cluster);
        edge(cluster, r);
      }
    }
  }

  return { adj, nodeCount };
}

function reach(roots: Iterable<number>, g: Graph): Set<number> {
  const seen = new Set<number>(roots);
  const stack = [...seen];
  while (stack.length > 0) {
    const n = stack.pop()!;
    for (const m of g.adj.get(n) ?? []) {
      if (!seen.has(m)) {
        seen.add(m);
        stack.push(m);
      }
    }
  }
  return seen;
}

/** Greatest fixed point of F(X) = R ∪ { v : some u in X references v }. */
function gfpSurvivors(roots: Set<number>, g: Graph): Set<number> {
  let x = new Set<number>();
  for (let i = 0; i < g.nodeCount; i++) x.add(i);
  for (;;) {
    const next = new Set<number>(roots);
    for (const u of x) for (const v of g.adj.get(u) ?? []) next.add(v);
    let same = next.size === x.size;
    if (same) for (const n of next) if (!x.has(n)) same = false;
    if (same) return next;
    x = next;
  }
}

/** admissible(S): S ∩ R = ∅ and no reference from outside S enters S. */
function admissible(s: Set<number>, roots: Set<number>, g: Graph): boolean {
  for (const n of s) if (roots.has(n)) return false;
  for (let u = 0; u < g.nodeCount; u++) {
    if (s.has(u)) continue;
    for (const v of g.adj.get(u) ?? []) if (s.has(v)) return false;
  }
  return true;
}

// ---------------------------------------------------------------------------
// Tiers: nested reference sets, from §S's enumeration to what v1 semantics force
// ---------------------------------------------------------------------------

const TIER0: ReadonlySet<EdgeKind> = new Set(["placementAnchor", "markBoundary"]);
const TIER1: ReadonlySet<EdgeKind> = new Set([
  ...TIER0,
  "placementFallback",
  "moveTarget",
  "retractCoverage",
  "markProvenance",
  "suppression",
]);
const TIER2: ReadonlySet<EdgeKind> = new Set([...TIER1, "visibilityTarget", "siblingCandidate"]);

interface TierResult {
  name: string;
  collectedFacts: number;
  collectedBytes: number;
  deadFacts: number;
  deadBytes: number;
  yieldByFacts: number;
  yieldByBytes: number;
}

interface MeasureOptions {
  /** application-retained undo-stack group ids: their facts become roots (PRIMITIVES.md
   * "An application composes history policy by retaining successful group id values") */
  undoStack?: readonly number[];
  /** drop origin-reference placement edges, modeling COLLECTION.md §14.T4 dense keys */
  denseKeys?: boolean;
}

function measure(h: History, opts: MeasureOptions = {}): TierResult[] {
  const live = renderSet(h);
  const dead = h.facts.filter((f) => !live.has(f.id));
  const deadBytes = dead.reduce((a, f) => a + f.bytes, 0);

  const groupFacts = new Map<number, number[]>();
  for (const f of h.facts) {
    let list = groupFacts.get(f.group);
    if (!list) groupFacts.set(f.group, (list = []));
    list.push(f.id);
  }

  const stripDense = (kinds: ReadonlySet<EdgeKind>): ReadonlySet<EdgeKind> =>
    opts.denseKeys ? new Set([...kinds].filter((k) => k !== "placementAnchor")) : kinds;

  const results: TierResult[] = [];
  const run = (name: string, kinds: ReadonlySet<EdgeKind>, extraRoots: Iterable<number>) => {
    const g = buildGraph(h, stripDense(kinds));
    const roots = new Set<number>([...live, ...extraRoots]);
    const retained = reach(roots, g);
    const collected = dead.filter((f) => !retained.has(f.id));
    const collectedBytes = collected.reduce((a, f) => a + f.bytes, 0);
    results.push({
      name,
      collectedFacts: collected.length,
      collectedBytes,
      deadFacts: dead.length,
      deadBytes,
      yieldByFacts: dead.length === 0 ? 1 : collected.length / dead.length,
      yieldByBytes: deadBytes === 0 ? 1 : collectedBytes / deadBytes,
    });
    return retained;
  };

  run("tier0 §S enumerated (anchor, mark boundary, revision cut)", TIER0, []);
  run("tier1 + fallbacks, move targets, coverage, provenance", TIER1, []);

  // Tier 2: materialized visibility. Every existing visibility fact is a root (its flip must stay
  // answerable), and application-held undo-stack group ids are roots: refusing their future
  // visibility.assign is §15's "collection eats the platform's own undo stack".
  const tier2Roots: number[] = [];
  for (const f of h.facts) if (f.kind === "visibilityAssign") tier2Roots.push(f.id);
  for (const gid of opts.undoStack ?? []) tier2Roots.push(...(groupFacts.get(gid) ?? []));
  run("tier2 + visibility targets, sibling candidates, undo stack", TIER2, tier2Roots);

  // Tier 3: standing hideability. law:noun-crdt gives visibility "no retirement horizon" and
  // law:crdt-v1-no-session-retirement never retires the actor that may author the flip, so every
  // applied ordinary group is a legal future visibility target whose reveal/hide must produce
  // correct state. Every applied fact is therefore a root.
  run(
    "tier3 + standing hideability of every applied group",
    TIER2,
    h.facts.map((f) => f.id),
  );

  return results;
}

function report(title: string, results: TierResult[]): void {
  const lines = results.map(
    (r) =>
      `  ${r.name}: collected ${r.collectedFacts}/${r.deadFacts} dead facts ` +
      `(${(100 * r.yieldByFacts).toFixed(1)}%), ${r.collectedBytes}/${r.deadBytes} dead bytes ` +
      `(${(100 * r.yieldByBytes).toFixed(1)}%)`,
  );
  // eslint-disable-next-line no-console
  console.info(`${title}\n${lines.join("\n")}`);
}

// ---------------------------------------------------------------------------
// Workloads
// ---------------------------------------------------------------------------

/** Solo writer: types `runs` runs of 20 chars, then deletes a contiguous span of whole runs. */
function typingWithDelete(runs: number, deleteFrom: number, deleteCount: number) {
  const h = new History();
  const runIds: number[] = [];
  let anchor: number | undefined;
  for (let i = 0; i < runs; i++) {
    const id = h.textRun(0, h.group(), anchor, 20);
    runIds.push(id);
    anchor = id; // sequential typing anchors on the previous visible run
  }
  const doomed = runIds.slice(deleteFrom, deleteFrom + deleteCount);
  const delGroup = h.group();
  h.retract(0, delGroup, doomed);
  return { h, runIds, doomed, delGroup };
}

/** Three actors: typing, two paragraph deletes, bold marks (one spanning a deleted region). */
function richText() {
  const h = new History();
  const runIds: number[] = [];
  let anchor: number | undefined;
  for (let i = 0; i < 120; i++) {
    const actor = i % 3;
    const id = h.textRun(actor, h.group(), anchor, 20);
    runIds.push(id);
    anchor = id;
  }
  // Bold over runs 30..40, expand affinity: boundary anchors are the runs OUTSIDE the range.
  h.markAssign(1, h.group(), runIds.slice(30, 41), [runIds[29], runIds[41]]);
  // Bold over runs 70..75 (later deleted together with its surroundings).
  h.markAssign(2, h.group(), runIds.slice(70, 76), [runIds[69], runIds[76]]);
  // Delete runs 60..79 (middle) and 100..119 (tail).
  const mid = runIds.slice(60, 80);
  const tail = runIds.slice(100, 120);
  h.retract(0, h.group(), mid);
  h.retract(1, h.group(), tail);
  // Typing resumes after the tail delete, anchored on the last visible run.
  let a2: number | undefined = runIds[99];
  for (let i = 0; i < 10; i++) a2 = h.textRun(0, h.group(), a2, 20);
  return { h, mid, tail };
}

/** Kanban-style sequence: inserts, heavy reordering, then card removal. */
function sequenceWithMoves() {
  const h = new History();
  const elements: number[] = [];
  const placements = new Map<number, number>();
  let anchor: number | undefined;
  for (let i = 0; i < 40; i++) {
    const el = h.seqInsert(i % 2, h.group(), anchor);
    elements.push(el);
    placements.set(el, el); // initial placement fact is the insert itself
    anchor = el;
  }
  for (let i = 0; i < 200; i++) {
    const el = elements[(i * 7) % elements.length];
    const target = elements[(i * 13 + 5) % elements.length];
    const mv = h.move(i % 2, h.group(), el, target, placements.get(el)!);
    placements.set(el, mv);
  }
  const removed = elements.filter((_, i) => i % 4 === 0);
  h.retract(0, h.group(), removed);
  return { h, removed };
}

/** Register/map churn: the workload §S called "nearly everything worth collecting". */
function registerChurn(assigns: number, keys: number) {
  const h = new History();
  for (let i = 0; i < assigns; i++) h.registerAssign(i % 3, h.group(), `k${i % keys}`);
  return h;
}

/** An undo-heavy editing session: typing, deletes, visibility flips, a retained undo stack. */
function undoSession() {
  const h = new History();
  const runIds: number[] = [];
  const groups: number[] = [];
  let anchor: number | undefined;
  for (let i = 0; i < 80; i++) {
    const g = h.group();
    groups.push(g);
    const id = h.textRun(0, g, anchor, 20);
    runIds.push(id);
    anchor = id;
  }
  const delGroups: number[] = [];
  for (const [from, count] of [
    [10, 5],
    [40, 8],
    [70, 6],
  ] as const) {
    const g = h.group();
    delGroups.push(g);
    h.retract(0, g, runIds.slice(from, from + count));
  }
  // The user undoes the second delete (hide its group), then redoes it (reveal), the canonical
  // PRIMITIVES.md history-policy composition.
  h.visibilityAssign(0, h.group(), delGroups[1], false);
  h.visibilityAssign(0, h.group(), delGroups[1], true);
  // The application's undo stack retains the last 30 ordinary groups plus every delete group.
  const undoStack = [...groups.slice(-30), ...delGroups];
  return { h, undoStack };
}

// ---------------------------------------------------------------------------
// 1. The predicate, made precise
// ---------------------------------------------------------------------------

describe("the predicate as a least-fixed-point set closure", () => {
  it("the maximal collectible set is exactly the complement of reach(roots), and is admissible", () => {
    const { h } = richText();
    const g = buildGraph(h, TIER1);
    const roots = renderSet(h);
    const retained = reach(roots, g);
    const maxCollect = new Set<number>();
    for (const f of h.facts) if (!retained.has(f.id)) maxCollect.add(f.id);
    expect(admissible(maxCollect, roots, g)).toBe(true);
    // Nothing larger is admissible: adding any retained non-root fact breaks admissibility.
    for (const f of h.facts) {
      if (retained.has(f.id) && !roots.has(f.id)) {
        const larger = new Set(maxCollect);
        larger.add(f.id);
        expect(admissible(larger, roots, g)).toBe(false);
        break;
      }
    }
  });

  it("admissible sets are closed under union, so the maximal set is unique", () => {
    const { h } = sequenceWithMoves();
    const g = buildGraph(h, TIER1);
    const roots = renderSet(h);
    const retained = reach(roots, g);
    const collectible = h.facts.filter((f) => !retained.has(f.id)).map((f) => f.id);
    // Split the maximal set into two halves closed under out-edges within the collectible region;
    // their union must be admissible whenever each is. Sampled rather than exhaustive.
    const inCollectible = new Set(collectible);
    const closure = (seed: number[]): Set<number> => {
      const s = new Set(seed);
      // grow until no edge from outside s (within collectible) enters s
      for (;;) {
        let grew = false;
        for (const u of inCollectible) {
          if (s.has(u)) continue;
          for (const v of g.adj.get(u) ?? []) {
            if (s.has(v)) {
              s.add(u);
              grew = true;
              break;
            }
          }
        }
        if (!grew) break;
      }
      return s;
    };
    const a = closure(collectible.slice(0, Math.floor(collectible.length / 2)));
    const b = closure(collectible.slice(Math.floor(collectible.length / 2)));
    expect(admissible(a, roots, g)).toBe(true);
    expect(admissible(b, roots, g)).toBe(true);
    expect(admissible(new Set([...a, ...b]), roots, g)).toBe(true);
  });

  it("LFP and GFP disagree exactly on reference cycles: a retracted, moved element never collects under GFP", () => {
    const h = new History();
    const keep = h.seqInsert(0, h.group(), undefined);
    const el = h.seqInsert(0, h.group(), keep);
    const mv = h.move(0, h.group(), el, keep, el); // element <-> move fact is a reference cycle
    h.retract(0, h.group(), [el]);
    const g = buildGraph(h, TIER1);
    const roots = renderSet(h);
    expect(roots.has(el)).toBe(false);

    const lfpSurvivors = reach(roots, g);
    const gfp = gfpSurvivors(roots, g);
    // Under the set-closure (LFP) reading the dead cluster {el, mv, retract} collects...
    expect(lfpSurvivors.has(el)).toBe(false);
    expect(lfpSurvivors.has(mv)).toBe(false);
    // ...but under the greatest-fixed-point reading the element/move cycle supports itself and
    // nothing ever collects — §15's "under a greatest-fixed-point reading nothing ever collects".
    expect(gfp.has(el)).toBe(true);
    expect(gfp.has(mv)).toBe(true);
  });

  it("collection is idempotent: recomputing after collecting the maximal set collects nothing", () => {
    const { h } = typingWithDelete(100, 90, 10);
    const g = buildGraph(h, TIER1);
    const roots = renderSet(h);
    const retained = reach(roots, g);
    // Rebuild a history holding only retained facts and recompute.
    const survivorGraph: Graph = {
      adj: new Map(
        [...g.adj]
          .filter(([u]) => retained.has(u))
          .map(([u, vs]) => [u, vs.filter((v) => retained.has(v))]),
      ),
      nodeCount: g.nodeCount,
    };
    const again = reach(roots, survivorGraph);
    expect(again.size).toBe(retained.size);
  });
});

// ---------------------------------------------------------------------------
// 2. Structural pins the enumerated set already implies
// ---------------------------------------------------------------------------

describe("structural behavior of the closure", () => {
  it("a middle-of-document delete is pinned whole by one surviving anchor chain (T1 transitivity)", () => {
    const { h, doomed } = typingWithDelete(100, 40, 20);
    const g = buildGraph(h, TIER0);
    const retained = reach(renderSet(h), g);
    // run 60 survives and anchors on run 59 (deleted); origin-reference placement chains through
    // the entire deleted region — the §14.T1 outcome: the chain is the document.
    for (const id of doomed) expect(retained.has(id)).toBe(true);
  });

  it("a tail delete collects as a set at tier1: interior, boundary, and retraction leave together", () => {
    const { h, doomed } = typingWithDelete(100, 90, 10);
    const g = buildGraph(h, TIER1);
    const retained = reach(renderSet(h), g);
    const collected = doomed.filter((id) => !retained.has(id));
    // Nothing surviving anchors into the deleted tail, so the run AND its retraction collect —
    // this is the set-closure predicate genuinely working.
    expect(collected.length).toBe(doomed.length);
  });

  it("a mark spanning a deleted region pins it: boundary anchors and provenance are references", () => {
    const { h, mid } = richText();
    const g = buildGraph(h, TIER1);
    const retained = reach(renderSet(h), g);
    // Runs 70..75 are dead (deleted with 60..79) but a surviving mark's provenance names them.
    for (const id of mid.slice(10, 16)) expect(retained.has(id)).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// 3. Yield under the complete reference set
// ---------------------------------------------------------------------------

describe("measured yield: does anything actually collect?", () => {
  it("workload A — solo typing with a mid-document paragraph delete", () => {
    const { h } = typingWithDelete(100, 40, 20);
    const results = measure(h);
    report("A. typing + middle delete (100 runs, delete 20 mid-document)", results);
    // tier0's only "collection" is the retraction fact itself, while the anchor chain retains the
    // runs it suppresses — that is not yield, it is a resurrection defect of the incomplete set.
    expect(results[0].collectedFacts).toBe(1);
    expect(h.facts[h.facts.length - 1].kind).toBe("retract");
    // With the suppression dependency in the set, the anchor chain pins the delete completely.
    expect(results[1].yieldByFacts).toBe(0);
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("workload A' — solo typing with a tail delete (the friendliest possible case)", () => {
    const { h } = typingWithDelete(100, 90, 10);
    const results = measure(h);
    report("A'. typing + tail delete (100 runs, delete last 10)", results);
    // tier1 collects the tail wholesale; standing hideability (tier3) takes it all back.
    expect(results[1].yieldByFacts).toBeGreaterThan(0.9);
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("workload B — three actors, marks, middle and tail deletes", () => {
    const { h } = richText();
    const results = measure(h);
    report("B. rich text (3 actors, 120 runs, 2 marks, 2 deletes)", results);
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("workload C — sequence with heavy move traffic", () => {
    const { h } = sequenceWithMoves();
    const results = measure(h);
    report("C. sequence (40 elements, 200 moves, 10 removals)", results);
    // Fallback retention makes every moved element drag its whole move history; removal of a
    // moved element collects only if its entire element/move/anchor cluster is unreferenced.
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("workload D — register churn, the case §S called 'nearly everything worth collecting'", () => {
    const h = registerChurn(500, 10);
    const results = measure(h);
    report("D. register churn (500 assigns over 10 keys)", results);
    // tier1: losing candidates are referenced by nothing enumerated — they all collect.
    expect(results[1].yieldByFacts).toBeGreaterThan(0.95);
    // tier2: the hidden-leader fallback (DESIGN.md:393, CHECKPOINT.md:147) links every candidate
    // of a key to its live winner. Yield drops to zero — the flagship case evaporates.
    expect(results[2].yieldByFacts).toBe(0);
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("workload E — an undo-heavy session with an application-retained history stack", () => {
    const { h, undoStack } = undoSession();
    const results = measure(h, { undoStack });
    report("E. undo session (80 runs, 3 deletes, undo/redo, 33-group undo stack)", results);
    // tier2's undo-stack roots retain the delete groups AND (through coverage) the deleted text:
    // undo of a delete is hide-the-retraction, which must revive the bytes.
    expect(results[2].yieldByFacts).toBe(0);
    expect(results[3].yieldByFacts).toBe(0);
  });

  it("dense keys (§14.T4) unpin anchor chains but change nothing at tier2/tier3", () => {
    const { h } = typingWithDelete(100, 40, 20);
    const withChains = measure(h);
    const withDense = measure(h, { denseKeys: true });
    report("A under §14.T4 dense keys (no origin-reference placement edges)", withDense);
    // T4 rescues the middle delete at tier1 — the codec change buys exactly this...
    expect(withChains[1].yieldByFacts).toBe(0);
    expect(withDense[1].yieldByFacts).toBeGreaterThan(0.9);
    // ...and buys nothing once visibility semantics enter the reference set.
    expect(withDense[3].yieldByFacts).toBe(0);
  });

  it("the one genuinely collectible class under full semantics: intra-group superseded candidates", () => {
    // Two assigns to one key in ONE group share visibility: the lower-ordinal candidate can never
    // win under any flip pattern, so it has no sibling dependency and no reference at all.
    // Model it as a same-group candidate pair with the sibling cluster scoped to cross-group only.
    const h = new History();
    const g0 = h.group();
    h.registerAssign(0, g0, "k"); // superseded within its own group
    h.registerAssign(0, g0, "k"); // the group's canonical candidate
    const graph = buildGraph(h, TIER1);
    const retained = reach(renderSet(h), graph);
    const dead = h.facts.filter((f) => !retained.has(f.id));
    // The intra-group loser is dead and unreferenced even before sibling clustering, and sibling
    // clustering is what tier2 adds for CROSS-group candidates; a faithful tier2 would cluster
    // per-(key, visibility-atom) and still let this one go. It is the entire honest yield.
    expect(dead.length).toBe(1);
  });
});
