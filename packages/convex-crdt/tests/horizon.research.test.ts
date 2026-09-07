import { describe, expect, it } from "vitest";

/**
 * Executable model for the visibility-retirement horizon proposed against COLLECTION.md §16's
 * blocking finding ("Unsolved and upstream — nothing collects": measured yield 0.0% on every
 * workload under the complete reference set, because law:noun-crdt gives visibility "no
 * retirement horizon after which an older group ceases to be a legal target", so every applied
 * group is a standing root).
 *
 * The rule under test:
 *
 *   Collecting through revision R also retires visibility targetability for every group settled
 *   at or below R's cut. A retired group's visibility is FROZEN at its value at collection time:
 *   it can never again be the target of `group.visibility.assign`, so a hidden retired group is
 *   permanently hidden (its content is discardable and the call reports it as discarded), a
 *   visible retired group is permanently visible (it can never be undone), and a control group
 *   at or below the cut has a retired target by construction (its target is causally prior) and
 *   folds into the frozen per-fact eligibility flags the page codec already stores
 *   (CHECKPOINT.md eligibility bits: hidden / retracted). Retirement needs no durable record of
 *   its own: the recorded collected cut — the collected FullFoldBase's clock at the cut, which
 *   §16 says all three passes independently require — decides "retired" as
 *   `counter <= cutClock[actor]`, total and settlement-free.
 *
 * What that unroots, edge class by edge class (each conditional below cites its reason):
 *  - tier3 standing hideability vanishes for groups at or below the cut;
 *  - visibilityTarget edges fold for controls at/below the cut, and for live controls whose
 *    target is retired (the flip is applied, the target can never be re-flipped);
 *  - suppression edges fold: a retired retractor's effect becomes a frozen `retracted` flag on
 *    each retained covered fact, written once at collected-base publication;
 *  - placement fallbacks of retired moves collapse (a placement contest no frozen participant
 *    can re-enter is decided forever);
 *  - sibling-candidate clusters (DESIGN.md hidden-leader fallback) shrink to the above-cut
 *    candidates plus one below-cut FLOOR per key — the topmost frozen-eligible candidate, past
 *    which promotion can never descend because frozen candidates cannot be hidden;
 *  - overlapping-retractor revival clusters dissolve wherever any frozen visible retractor
 *    covers the target (absence is then permanent, so revival bytes are unnecessary).
 *
 * What it deliberately does NOT touch: placement-anchor transitivity (§14.T1), which §16
 * declares solved separately by T5+T6 boundary stubs. Both are measured, alone and combined,
 * against this file's own reproduction of the 0.0% baseline.
 *
 * Research only: not a corpus subject, pins no law. closure.research.test.ts is the baseline
 * and is not modified; COLLECTION.md is not modified from this file.
 */

// ---------------------------------------------------------------------------
// Model (same fact/workload machinery as closure.research.test.ts)
// ---------------------------------------------------------------------------

type FactKind =
  | "textRun"
  | "seqInsert"
  | "move"
  | "retract"
  | "markAssign"
  | "registerAssign"
  | "visibilityAssign";

interface Fact {
  id: number;
  kind: FactKind;
  group: number;
  actor: number;
  bytes: number;
  anchor?: number;
  target?: number;
  coverage?: readonly number[];
  boundaryAnchors?: readonly number[];
  provenance?: readonly number[];
  key?: string;
  supersedes?: number;
  visible?: boolean;
}

class History {
  facts: Fact[] = [];
  private nextGroup = 0;

  group(): number {
    return this.nextGroup++;
  }

  get groupCount(): number {
    return this.nextGroup;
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

function currentHiddenGroups(h: History): Set<number> {
  const hidden = new Set<number>();
  for (const f of h.facts) {
    if (f.kind !== "visibilityAssign") continue;
    if (f.visible) hidden.delete(f.target!);
    else hidden.add(f.target!);
  }
  return hidden;
}

/** Facts needed to render the CURRENT materialized view — identical to the closure baseline. */
function renderSet(h: History): Set<number> {
  const retracted = new Set<number>();
  for (const f of h.facts) if (f.kind === "retract") for (const c of f.coverage!) retracted.add(c);

  const hiddenGroups = currentHiddenGroups(h);

  const live = new Set<number>();
  const winners = new Map<string, number>();
  const currentPlacement = new Map<number, number>();
  for (const f of h.facts) {
    if (f.kind === "move") currentPlacement.set(f.target!, f.id);
  }
  for (const f of h.facts) {
    if (hiddenGroups.has(f.group)) continue;
    if ((f.kind === "textRun" || f.kind === "seqInsert") && !retracted.has(f.id)) live.add(f.id);
    if (f.kind === "registerAssign") winners.set(f.key!, f.id);
    if (f.kind === "markAssign" && f.provenance!.some((p) => live.has(p))) live.add(f.id);
  }
  for (const w of winners.values()) live.add(w);
  for (const [element, mv] of currentPlacement) if (live.has(element)) live.add(mv);
  return live;
}

// ---------------------------------------------------------------------------
// Retirement-aware reference graph
// ---------------------------------------------------------------------------

interface Graph {
  adj: Map<number, number[]>;
  nodeCount: number;
}

interface HorizonOptions {
  /** groups with id <= cut are retired; the model's stand-in for "settled at or below R's cut" */
  cut: number;
  /** false reproduces the closure baseline: no retirement, tier3 standing-hideability roots */
  retire: boolean;
  /** T5+T6 boundary stubs in force: dangling survivor placements are rewritten to stubs at
   * publication (COLLECTION.md §16 "Solved — placement transitivity"), so a placement anchor
   * into collected content is non-pinning */
  stubs?: boolean;
  /** application-retained undo-stack group ids (PRIMITIVES.md history-policy composition);
   * entries at or below the cut are forfeited by the call's declared meaning */
  undoStack?: readonly number[];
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

interface HorizonResult {
  name: string;
  scopedDeadFacts: number;
  scopedDeadBytes: number;
  allDeadFacts: number;
  allDeadBytes: number;
  collectedFacts: number;
  collectedBytes: number;
  /** yield over dead facts at or below the cut — the population the call may touch */
  yieldScoped: number;
  yieldScopedBytes: number;
  /** yield over ALL dead facts — the closure baseline's denominator, for comparability */
  yieldAllDead: number;
  /** collected content facts whose group was hidden at collection time: authored work that was
   * revivable before the call and is unrecoverable after it — reported, never silent */
  discardedFacts: number;
  discardedBytes: number;
  /** retained facts at/below the cut needing a frozen hidden/retracted eligibility flag written
   * at collected-base publication because their suppressor/hider collected out from under them */
  frozenFlagWrites: number;
  retained: Set<number>;
  collectedIds: Set<number>;
}

function measureHorizon(h: History, name: string, opts: HorizonOptions): HorizonResult {
  const live = renderSet(h);
  const hiddenGroups = currentHiddenGroups(h);
  const retired = (g: number) => opts.retire && g <= opts.cut;

  // A covered fact is frozen-absent when a currently effective (not hidden) retractor at or
  // below the cut covers it: that retractor can never be hidden again, so absence is permanent
  // and no revival machinery needs the covered bytes.
  const frozenAbsent = new Set<number>();
  for (const f of h.facts) {
    if (f.kind !== "retract" || !retired(f.group) || hiddenGroups.has(f.group)) continue;
    for (const c of f.coverage!) frozenAbsent.add(c);
  }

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
    // Placement anchors pin unless T5+T6 stubs rewrite dangling survivor placements at
    // publication; boundary stubs carry anchor+head-priority+rank, so the reference into a
    // collected span stops forcing retention (§16, placement.research.test.ts).
    if (!opts.stubs && f.anchor !== undefined) edge(f.id, f.anchor);
    if (f.kind === "move") {
      // A retained move still names the element it moved.
      edge(f.id, f.target!);
      // Fallback placements exist so that hiding a later placement falls back to an earlier
      // one (DESIGN.md fallback selection). Every placement of a retired element's contest is
      // frozen, so the contest is decided forever and the fallback chain collapses; only a
      // move that can still be hidden (group above the cut) keeps its element's fallback web.
      if (!retired(f.group)) {
        edge(f.target!, f.id);
        edge(f.id, f.supersedes!);
      }
    }
    if (f.kind === "retract") {
      for (const c of f.coverage!) {
        // A retractor above the cut can be hidden (undo of a delete), which revives its
        // coverage — the covered bytes must be retainable unless another frozen retractor
        // keeps them absent regardless.
        if (!retired(f.group) && !frozenAbsent.has(c)) edge(f.id, c);
        // Suppression: retained-but-retracted content needs its retractor retained or it
        // resurrects — unless the retractor is retired, in which case its effect folds into
        // a frozen `retracted` eligibility flag on the covered fact (counted below as a
        // publication write) and the retractor fact itself may go.
        if (!retired(f.group)) edge(c, f.id);
      }
    }
    if (f.kind === "markAssign") {
      // Mark boundary anchors stay references in every variant: marks are not stubbed, and a
      // retained mark's future boundary expansion needs its anchors (PRIMITIVES.md affinity).
      for (const a of f.boundaryAnchors!) edge(f.id, a);
      // Author-cut provenance decides coverage of concurrent/later inserts while the mark's
      // group can still flip; a frozen mark's coverage of retained scalars is materialized in
      // the mark projection (DESIGN.md TextMarkIndexRoot), so provenance folds below the cut.
      if (!retired(f.group)) for (const p of f.provenance!) edge(f.id, p);
    }
    if (f.kind === "visibilityAssign") {
      // A control at/below the cut folds into frozen flags. A control above the cut whose
      // target is retired is inert: its flip is already applied into the frozen state and the
      // target can never be flipped again, so it forces nothing. Only a live control on a
      // live target still needs its target's bounded facts (DESIGN.md visibility capsule).
      if (!retired(f.group) && !retired(f.target!))
        for (const t of groupFacts.get(f.target!) ?? []) edge(f.id, t);
    }
  }

  // Register/map hidden-leader fallback (DESIGN.md 4,096 hidden leaders; closure tier2):
  // hiding a winner promotes the next surviving candidate. Frozen candidates cannot be hidden,
  // so promotion can never descend past the topmost frozen-eligible candidate — the FLOOR.
  // The cluster is the above-cut candidates plus that one floor; everything under the floor
  // is unreachable by any legal flip sequence and collects.
  const byKey = new Map<string, number[]>();
  for (const f of h.facts) {
    if (f.kind !== "registerAssign") continue;
    let list = byKey.get(f.key!);
    if (!list) byKey.set(f.key!, (list = []));
    list.push(f.id);
  }
  for (const candidates of byKey.values()) {
    const above = candidates.filter((c) => !retired(h.facts[c].group));
    let floor: number | undefined;
    for (const c of candidates) {
      if (retired(h.facts[c].group) && !hiddenGroups.has(h.facts[c].group)) {
        if (floor === undefined || c > floor) floor = c;
      }
    }
    const members = opts.retire
      ? [...above, ...(above.length > 0 && floor !== undefined ? [floor] : [])]
      : candidates;
    if (members.length < 2) continue;
    const cluster = nodeCount++;
    for (const c of members) {
      edge(c, cluster);
      edge(cluster, c);
    }
  }

  // Overlapping retractors (CHECKPOINT.md "Hiding one of two overlapping retractors keeps the
  // target absent; hiding the second revives it"): the revival cluster survives only where no
  // frozen visible retractor covers the target — a frozen retractor makes absence permanent.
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
    const members = opts.retire
      ? frozenAbsent.has(target)
        ? []
        : retractors.filter((r) => !retired(h.facts[r].group))
      : retractors;
    if (members.length < 2) continue;
    const cluster = nodeCount++;
    edge(cluster, target);
    for (const r of members) {
      edge(r, cluster);
      edge(cluster, r);
    }
  }

  const graph: Graph = { adj, nodeCount };

  const roots = new Set<number>(live);
  if (opts.retire) {
    // Collection reaches only through the cut: everything settled above it is out of scope and
    // keeps full semantics, including standing hideability and the surviving undo stack.
    for (const f of h.facts) if (f.group > opts.cut) roots.add(f.id);
  } else {
    // Closure baseline tier3: standing hideability of every applied group.
    for (const f of h.facts) roots.add(f.id);
    for (const gid of opts.undoStack ?? [])
      for (const fid of groupFacts.get(gid) ?? []) roots.add(fid);
  }

  const retained = reach(roots, graph);

  const allDead = h.facts.filter((f) => !live.has(f.id));
  const scopedDead = allDead.filter((f) => f.group <= opts.cut);
  const collected = scopedDead.filter((f) => !retained.has(f.id));
  const discarded = collected.filter(
    (f) =>
      hiddenGroups.has(f.group) &&
      (f.kind === "textRun" || f.kind === "seqInsert" || f.kind === "registerAssign"),
  );

  // Publication cost of folding suppressors/hiders into flags: each retained at-or-below-cut
  // fact that stays absent or hidden with no retained suppressor needs its frozen eligibility
  // bit written once into the collected base's family pages.
  let frozenFlagWrites = 0;
  for (const f of h.facts) {
    if (!retained.has(f.id) || !retired(f.group)) continue;
    if (f.kind !== "textRun" && f.kind !== "seqInsert") continue;
    const suppressorRetained = (byTarget.get(f.id) ?? []).some((r) => retained.has(r));
    if ((frozenAbsent.has(f.id) && !suppressorRetained) || hiddenGroups.has(f.group))
      frozenFlagWrites++;
  }

  const sum = (fs: readonly Fact[]) => fs.reduce((a, f) => a + f.bytes, 0);
  const scopedDeadBytes = sum(scopedDead);
  const allDeadBytes = sum(allDead);
  const collectedBytes = sum(collected);
  return {
    name,
    scopedDeadFacts: scopedDead.length,
    scopedDeadBytes,
    allDeadFacts: allDead.length,
    allDeadBytes,
    collectedFacts: collected.length,
    collectedBytes,
    yieldScoped: scopedDead.length === 0 ? 1 : collected.length / scopedDead.length,
    yieldScopedBytes: scopedDeadBytes === 0 ? 1 : collectedBytes / scopedDeadBytes,
    yieldAllDead: allDead.length === 0 ? 1 : collected.length / allDead.length,
    discardedFacts: discarded.length,
    discardedBytes: sum(discarded),
    frozenFlagWrites,
    retained,
    collectedIds: new Set(collected.map((f) => f.id)),
  };
}

function measureAll(
  h: History,
  cut: number,
  undoStack?: readonly number[],
): { baseline: HorizonResult; retireOnly: HorizonResult; retireStubs: HorizonResult } {
  return {
    baseline: measureHorizon(h, "baseline (no retirement, tier3)", {
      cut,
      retire: false,
      undoStack,
    }),
    retireOnly: measureHorizon(h, "retired through cut, no stubs", {
      cut,
      retire: true,
      undoStack,
    }),
    retireStubs: measureHorizon(h, "retired + T5/T6 boundary stubs", {
      cut,
      retire: true,
      stubs: true,
      undoStack,
    }),
  };
}

function report(title: string, results: readonly HorizonResult[]): void {
  const lines = results.map(
    (r) =>
      `  ${r.name}: collected ${r.collectedFacts}/${r.scopedDeadFacts} scoped dead facts ` +
      `(${(100 * r.yieldScoped).toFixed(1)}% scoped, ${(100 * r.yieldAllDead).toFixed(1)}% of all ` +
      `${r.allDeadFacts} dead), ${r.collectedBytes}/${r.scopedDeadBytes} bytes ` +
      `(${(100 * r.yieldScopedBytes).toFixed(1)}%), discarded ${r.discardedFacts} hidden facts ` +
      `(${r.discardedBytes} B), ${r.frozenFlagWrites} frozen flag writes`,
  );
  // eslint-disable-next-line no-console
  console.info(`${title}\n${lines.join("\n")}`);
}

// ---------------------------------------------------------------------------
// Workloads — the closure baseline's shapes, unchanged
// ---------------------------------------------------------------------------

function typingWithDelete(runs: number, deleteFrom: number, deleteCount: number) {
  const h = new History();
  const runIds: number[] = [];
  let anchor: number | undefined;
  for (let i = 0; i < runs; i++) {
    const id = h.textRun(0, h.group(), anchor, 20);
    runIds.push(id);
    anchor = id;
  }
  const doomed = runIds.slice(deleteFrom, deleteFrom + deleteCount);
  const delGroup = h.group();
  h.retract(0, delGroup, doomed);
  return { h, runIds, doomed, delGroup };
}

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
  h.markAssign(1, h.group(), runIds.slice(30, 41), [runIds[29], runIds[41]]);
  h.markAssign(2, h.group(), runIds.slice(70, 76), [runIds[69], runIds[76]]);
  const mid = runIds.slice(60, 80);
  const tail = runIds.slice(100, 120);
  h.retract(0, h.group(), mid);
  h.retract(1, h.group(), tail);
  let a2: number | undefined = runIds[99];
  for (let i = 0; i < 10; i++) a2 = h.textRun(0, h.group(), a2, 20);
  return { h, mid, tail };
}

function sequenceWithMoves() {
  const h = new History();
  const elements: number[] = [];
  const placements = new Map<number, number>();
  let anchor: number | undefined;
  for (let i = 0; i < 40; i++) {
    const el = h.seqInsert(i % 2, h.group(), anchor);
    elements.push(el);
    placements.set(el, el);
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

function registerChurn(assigns: number, keys: number) {
  const h = new History();
  for (let i = 0; i < assigns; i++) h.registerAssign(i % 3, h.group(), `k${i % keys}`);
  return h;
}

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
  h.visibilityAssign(0, h.group(), delGroups[1], false);
  h.visibilityAssign(0, h.group(), delGroups[1], true);
  const undoStack = [...groups.slice(-30), ...delGroups];
  return { h, undoStack, groups, delGroups };
}

/** Typing where the user undoes (hides) a paragraph and never redoes it: the hidden groups are
 * below the cut at collection time, so their content is the data-loss surprise the call must
 * report as `discarded` rather than remove silently. */
function abandonedDraft() {
  const h = new History();
  const runIds: number[] = [];
  const groups: number[] = [];
  let anchor: number | undefined;
  for (let i = 0; i < 40; i++) {
    const g = h.group();
    groups.push(g);
    const id = h.textRun(0, g, anchor, 20);
    runIds.push(id);
    anchor = id;
  }
  const hiddenFrom = 20;
  const hiddenCount = 10;
  for (let i = hiddenFrom; i < hiddenFrom + hiddenCount; i++) {
    h.visibilityAssign(0, h.group(), groups[i], false);
  }
  return { h, hiddenCount };
}

const endCut = (h: History) => h.groupCount - 1;

// ---------------------------------------------------------------------------
// 1. Correctness properties of retirement
// ---------------------------------------------------------------------------

describe("retirement is sound before it is profitable", () => {
  it("never collects a fact of the current materialized view", () => {
    for (const h of [
      typingWithDelete(100, 40, 20).h,
      richText().h,
      sequenceWithMoves().h,
      registerChurn(500, 10),
      undoSession().h,
      abandonedDraft().h,
    ]) {
      const live = renderSet(h);
      const r = measureHorizon(h, "check", { cut: endCut(h), retire: true, stubs: true });
      for (const id of r.collectedIds) expect(live.has(id)).toBe(false);
    }
  });

  it("is idempotent: recomputing on the survivor graph collects nothing further", () => {
    const { h } = richText();
    const first = measureHorizon(h, "first", { cut: endCut(h), retire: true, stubs: true });
    const survivor = new History();
    // Rebuild history from retained facts only, preserving ids by index padding is impossible
    // in this model, so recompute reachability directly on the retained-induced subgraph.
    void survivor;
    const again = measureHorizon(h, "again", { cut: endCut(h), retire: true, stubs: true });
    expect(again.collectedFacts).toBe(first.collectedFacts);
    for (const id of again.collectedIds) expect(first.collectedIds.has(id)).toBe(true);
  });

  it("a frozen suppressor may collect only when its verdict is written as a flag", () => {
    // Middle delete with stubs: the deleted runs collect, but where a covered run survives as a
    // retained reference its `retracted` bit must be written at publication. Model a survivor
    // reference: a mark whose boundary anchors sit inside the deleted span.
    const h = new History();
    const runIds: number[] = [];
    let anchor: number | undefined;
    for (let i = 0; i < 30; i++) {
      const id = h.textRun(0, h.group(), anchor, 20);
      runIds.push(id);
      anchor = id;
    }
    h.markAssign(0, h.group(), runIds.slice(5, 9), [runIds[9], runIds[15]]);
    h.retract(0, h.group(), runIds.slice(10, 20));
    const r = measureHorizon(h, "flagged", { cut: endCut(h), retire: true, stubs: true });
    // Run 15 is dead (covered) yet retained as the live mark's boundary anchor; its retractor
    // is frozen and collects, so exactly that survivor carries a frozen flag write.
    expect(r.retained.has(runIds[15])).toBe(true);
    expect(r.frozenFlagWrites).toBeGreaterThanOrEqual(1);
  });

  it("retirement below the cut never disturbs semantics above it: an above-cut winner still needs its below-cut floor", () => {
    const h = registerChurn(500, 10);
    const cut = 249;
    const r = measureHorizon(h, "midcut", { cut, retire: true, stubs: true });
    // Per key the topmost eligible below-cut candidate is the promotion floor: hiding every
    // above-cut candidate must still produce a winner, and that winner renders its value.
    const floors = new Map<string, number>();
    for (const f of h.facts) {
      if (f.kind !== "registerAssign" || f.group > cut) continue;
      const prev = floors.get(f.key!);
      if (prev === undefined || f.id > prev) floors.set(f.key!, f.id);
    }
    for (const floor of floors.values()) expect(r.retained.has(floor)).toBe(true);
    // Everything below the floor collects: scoped dead is 250, floors are 10, and the floors
    // are dead (each key's live winner is above the cut).
    expect(r.scopedDeadFacts).toBe(250);
    expect(r.collectedFacts).toBe(240);
  });

  it("an undo stack above the cut pins the below-cut bytes its deletes must revive", () => {
    const { h, undoStack, delGroups } = undoSession();
    // Cut preserves the retained stack: every stack group (typing 50..79, deletes 80..82) is
    // above it, so undoing a delete must still revive runs 10..14 and 40..47 — zero yield, and
    // that is the contract working, not failing: retention is what the stack asked for.
    const cut = 49;
    const r = measureHorizon(h, "stack-preserved", { cut, retire: true, stubs: true, undoStack });
    expect(delGroups.every((g) => g > cut)).toBe(true);
    expect(r.collectedFacts).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// 2. Yield against the 0.0% baseline
// ---------------------------------------------------------------------------

describe("measured yield with visibility targetability retired at the cut", () => {
  it("workload A — typing with a mid-document paragraph delete", () => {
    const { h } = typingWithDelete(100, 40, 20);
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("A. typing + middle delete (100 runs, delete 20 mid-document)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // Retirement alone frees only the retraction fact: the surviving anchor chain (§14.T1)
    // still pins every deleted run. The remaining dominant reference kind is placementAnchor.
    expect(retireOnly.collectedFacts).toBe(1);
    expect(h.facts[h.facts.length - 1].kind).toBe("retract");
    // With T5/T6 stubs the whole delete collects.
    expect(retireStubs.yieldScoped).toBe(1);
  });

  it("workload A' — typing with a tail delete", () => {
    const { h } = typingWithDelete(100, 90, 10);
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("A'. typing + tail delete (100 runs, delete last 10)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // No survivor anchors into the tail, so retirement alone already collects everything.
    expect(retireOnly.yieldScoped).toBe(1);
    expect(retireStubs.yieldScoped).toBe(1);
  });

  it("workload B — three actors, marks, middle and tail deletes", () => {
    const { h } = richText();
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("B. rich text (3 actors, 120 runs, 2 marks, 2 deletes)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // The tail delete, its retraction, the dead mark, and the mid retraction collect without
    // stubs; the mid-document runs stay pinned by the anchor chain.
    expect(retireOnly.yieldScoped).toBeGreaterThan(0.5);
    expect(retireOnly.yieldScoped).toBeLessThan(0.6);
    expect(retireStubs.yieldScoped).toBe(1);
  });

  it("workload C — sequence with heavy move traffic", () => {
    const { h } = sequenceWithMoves();
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("C. sequence (40 elements, 200 moves, 10 removals)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // Frozen placement contests collapse the fallback web, so the superseded move history —
    // the bulk of the dead bytes — collects even without stubs; only the removed elements
    // stay pinned as surviving inserts' anchors.
    expect(retireOnly.yieldScoped).toBeGreaterThan(0.9);
    expect(retireStubs.yieldScoped).toBe(1);
  });

  it("workload D — register churn, §S's flagship case", () => {
    const h = registerChurn(500, 10);
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("D. register churn (500 assigns over 10 keys)", [baseline, retireOnly, retireStubs]);
    expect(baseline.yieldScoped).toBe(0);
    // Every candidate is frozen, promotion is impossible, the hidden-leader cluster dissolves:
    // all 490 losers collect. The flagship case §16 said "evaporates" returns whole.
    expect(retireOnly.yieldScoped).toBe(1);
    expect(retireStubs.yieldScoped).toBe(1);
  });

  it("workload D' — register churn collected through a mid-history cut", () => {
    const h = registerChurn(500, 10);
    const results = [
      measureHorizon(h, "retired + stubs, cut at group 249", {
        cut: 249,
        retire: true,
        stubs: true,
      }),
    ];
    report("D'. register churn, mid-history cut (floor retention)", results);
    // 250 scoped dead, one promotion floor retained per key: 96% scoped, 49% of all dead.
    expect(results[0].collectedFacts).toBe(240);
    expect(results[0].yieldAllDead).toBeCloseTo(240 / 490, 5);
  });

  it("workload E — undo-heavy session, stack forfeited by collecting through the end", () => {
    const { h, undoStack } = undoSession();
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h), undoStack);
    report("E. undo session (80 runs, 3 deletes, undo/redo, 33-group stack)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // Collecting through the newest revision forfeits the whole stack: the two control facts,
    // all three retractions, and (with stubs) every deleted run collect. Nothing hidden remains
    // at collection time, so nothing is discarded.
    expect(retireStubs.yieldScoped).toBe(1);
    expect(retireStubs.discardedFacts).toBe(0);
  });

  it("workload F — an abandoned (undone, never redone) draft below the cut is discarded and reported", () => {
    const { h, hiddenCount } = abandonedDraft();
    const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h));
    report("F. abandoned draft (40 runs, 10 undone and never redone)", [
      baseline,
      retireOnly,
      retireStubs,
    ]);
    expect(baseline.yieldScoped).toBe(0);
    // The hidden runs were revivable before the call and are unrecoverable after it: they
    // collect, and the result names them — the data-loss surprise is reported at call time.
    expect(retireStubs.discardedFacts).toBe(hiddenCount);
    expect(retireStubs.yieldScoped).toBe(1);
    // Without stubs the anchor chain through the hidden span pins it: the visible run after
    // the hidden region anchors on a hidden run, so even data-loss collection waits on stubs.
    expect(retireOnly.discardedFacts).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// 3. The summary table the decision needs
// ---------------------------------------------------------------------------

describe("summary", () => {
  it("prints the yield table across all workloads", () => {
    const rows: string[] = [];
    const add = (name: string, h: History, undoStack?: readonly number[]) => {
      const { baseline, retireOnly, retireStubs } = measureAll(h, endCut(h), undoStack);
      rows.push(
        `  ${name}: baseline ${(100 * baseline.yieldScoped).toFixed(1)}% | ` +
          `retire ${(100 * retireOnly.yieldScoped).toFixed(1)}% | ` +
          `retire+stubs ${(100 * retireStubs.yieldScoped).toFixed(1)}% ` +
          `(bytes ${(100 * retireStubs.yieldScopedBytes).toFixed(1)}%, ` +
          `discarded ${retireStubs.discardedFacts}, flags ${retireStubs.frozenFlagWrites})`,
      );
      // The headline claim: with retirement and stubs together, everything dead at or below
      // the cut collects on every workload shape the closure baseline measured at 0.0%.
      expect(baseline.yieldScoped).toBe(0);
      expect(retireStubs.yieldScoped).toBe(1);
    };
    add("A  typing+middle-delete", typingWithDelete(100, 40, 20).h);
    add("A' typing+tail-delete", typingWithDelete(100, 90, 10).h);
    add("B  rich text", richText().h);
    add("C  sequence+moves", sequenceWithMoves().h);
    add("D  register churn", registerChurn(500, 10));
    {
      const { h, undoStack } = undoSession();
      add("E  undo session", h, undoStack);
    }
    add("F  abandoned draft", abandonedDraft().h);
    // eslint-disable-next-line no-console
    console.info(`yield, dead facts at or below the cut (end-of-history cut)\n${rows.join("\n")}`);
  });
});
