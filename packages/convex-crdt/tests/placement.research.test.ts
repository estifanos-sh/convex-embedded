import { describe, expect, it } from "vitest";

/**
 * Attacks COLLECTION.md §15's two missed transitivity options — T5 (collection-time placement
 * rewrite) and T6 (base axiomatization) — and re-examines T2 under the physical/logical order
 * distinction.
 *
 * The model implements README.md's placement semantics exactly: a position names an older
 * position with `after` (null for the head), concurrent positions at one gap order by descending
 * priority, and document order is the DFS traversal. An element's global order is therefore the
 * lexicographic order of its root path of (gap, priority) coordinates — the classic equivalence
 * between origin-chain placement (RGA/YATA) and path placement (Treedoc/Logoot).
 *
 * T5's stub is the truncated form of that path: nearest surviving anchor, the priority of the
 * first collected chain link at that anchor's gap (the head coordinate), and a frozen dense rank
 * for everything deeper. The head coordinate is what keeps future inserts at a surviving anchor
 * interleaving exactly as full history would; the rank is frozen because nothing can ever author
 * into a collected span again (collected references are refused, per COLLECTION.md §S).
 *
 * Research only: pins no law, not a corpus subject.
 */

// mulberry32 — the densekey file's LCG has low-bit cycles (multiplier ≡ 1 mod 4) that align
// branch decisions and quietly emptied an earlier draft of this fuzz.
let seed = 0x51c0ffee;
const rnd = (n: number) => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = seed;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  const u = (t ^ (t >>> 14)) >>> 0;
  return n <= 0 ? 0 : u % n;
};

type Coord = number[];

interface El {
  id: number;
  /** Models causalHeight || OperationId: unique, arbitrary relative to arrival order. */
  priority: number;
  alive: boolean;
  /** Models a retained reference outside placement: revision cut, mark boundary, visibility target. */
  pinned: boolean;
  slot:
    | { kind: "chain"; after: number | null }
    | { kind: "stub"; anchor: number | null; coord: Coord };
}

type State = Map<number, El>;

const refOf = (el: El) => (el.slot.kind === "chain" ? el.slot.after : el.slot.anchor);

/** Sort coordinate at the element's gap. Chain children: [-priority]. Stubs: their sealed coord. */
const coordAtGap = (el: El): Coord => (el.slot.kind === "chain" ? [-el.priority] : el.slot.coord);

/** Ascending lexicographic; a strict prefix sorts first (an element precedes its span). */
const cmpCoord = (a: Coord, b: Coord) => {
  const n = Math.max(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const x = a[i];
    const y = b[i];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    if (x !== y) return x - y;
  }
  return 0;
};

/** DFS materialization. Returns every present element in document order. */
function traverse(state: State): El[] {
  const byAnchor = new Map<number | null, El[]>();
  for (const el of state.values()) {
    const key = refOf(el);
    const list = byAnchor.get(key);
    if (list) list.push(el);
    else byAnchor.set(key, [el]);
  }
  for (const list of byAnchor.values()) {
    list.sort((a, b) => cmpCoord(coordAtGap(a), coordAtGap(b)));
  }
  const out: El[] = [];
  const emit = (anchor: number | null) => {
    for (const el of byAnchor.get(anchor) ?? []) {
      out.push(el);
      emit(el.id);
    }
  };
  emit(null);
  return out;
}

const visibleOrder = (state: State) =>
  traverse(state)
    .filter((e) => e.alive)
    .map((e) => e.id);
const presentOrder = (state: State) => traverse(state).map((e) => e.id);

function insert(state: State, id: number, after: number | null, priority: number): void {
  if (after !== null && !state.has(after)) throw new Error(`collectedReference: ${after}`);
  state.set(id, { id, priority, alive: true, pinned: false, slot: { kind: "chain", after } });
}

/**
 * T5 collection. Removes every dead unpinned element; every survivor whose slot references a
 * removed element is rewritten to a stub derived only from the current state (source-free: no
 * ghost history is consulted, which is what makes generation N+1 computable from generation N's
 * output alone). Deterministic: a pure function of (state, flags), so an OCC retry re-derives
 * identical bytes.
 */
function collect(state: State): { collected: number[]; stubbed: number[] } {
  const dead = new Set<number>();
  for (const el of state.values()) if (!el.alive && !el.pinned) dead.add(el.id);

  interface Pending {
    el: El;
    anchor: number | null;
    head: Coord; // coordAtGap of the chain link adjacent to the surviving anchor
    raw: Coord; // full walked coordinate path, used only to freeze relative rank
  }
  const pending: Pending[] = [];
  for (const el of state.values()) {
    if (dead.has(el.id)) continue;
    const ref = refOf(el);
    if (ref === null || !dead.has(ref)) continue;
    const walked: El[] = [];
    let cur: number | null = ref;
    while (cur !== null && dead.has(cur)) {
      const link = state.get(cur)!;
      walked.push(link);
      cur = refOf(link);
    }
    walked.reverse(); // anchor-adjacent link first
    const raw = walked.flatMap(coordAtGap).concat(coordAtGap(el));
    pending.push({ el, anchor: cur, head: coordAtGap(walked[0]), raw });
  }

  // Compression: within one (anchor, head) group, relative order is frozen as one dense rank.
  // Ranks cannot collide across generations: a head coordinate names an element removed in this
  // generation, so no earlier generation ever minted under it (it was still present then), and no
  // later generation can walk it again (it is gone).
  const groups = new Map<string, Pending[]>();
  for (const p of pending) {
    const key = `${p.anchor}|${p.head.join(",")}`;
    const g = groups.get(key);
    if (g) g.push(p);
    else groups.set(key, [p]);
  }
  for (const g of groups.values()) {
    g.sort((a, b) => cmpCoord(a.raw, b.raw));
    g.forEach((p, i) => {
      p.el.slot = { kind: "stub", anchor: p.anchor, coord: [...p.head, i] };
    });
  }
  for (const id of dead) state.delete(id);
  return { collected: [...dead], stubbed: pending.map((p) => p.el.id) };
}

/** Deep-copy a chain-only full-history world into an independent collected world. */
const fork = (state: State): State =>
  new Map([...state].map(([id, el]) => [id, { ...el, slot: { ...el.slot } }]));

describe("T5 — collection-time placement rewrite", () => {
  it("head-coordinate interleaving: a future insert at a surviving anchor orders against a stub exactly as against the collected span it replaced", () => {
    // A(root survivor) -> C(dead, priority 10) -> F(alive). Collect C. Then insert N after A.
    const full: State = new Map();
    insert(full, 1, null, 1); // A
    insert(full, 2, 1, 10); // C
    insert(full, 3, 2, 7); // F
    full.get(2)!.alive = false;

    const world = fork(full);
    const { collected, stubbed } = collect(world);
    expect(collected).toEqual([2]);
    expect(stubbed).toEqual([3]);

    // Higher priority than the collected head: precedes the whole dead span, so precedes F.
    insert(full, 4, 1, 20);
    insert(world, 4, 1, 20);
    expect(visibleOrder(world)).toEqual(visibleOrder(full));
    expect(visibleOrder(world)).toEqual([1, 4, 3]);

    // Lower priority than the collected head: follows the span, so follows F.
    insert(full, 5, 1, 5);
    insert(world, 5, 1, 5);
    expect(visibleOrder(world)).toEqual(visibleOrder(full));
    expect(visibleOrder(world)).toEqual([1, 4, 3, 5]);
  });

  it("depth-1 truncation suffices: no future operation can need a priority deeper than the head, because anchoring inside the span is refused", () => {
    // A -> C1(p=10, dead) -> C2(p=30, dead) -> F(alive). The only ops whose order would depend on
    // p(C2) are ops anchored at C1 or C2 — both refused. Anchoring at A compares at p(C1) alone.
    const full: State = new Map();
    insert(full, 1, null, 1);
    insert(full, 2, 1, 10);
    insert(full, 3, 2, 30);
    insert(full, 4, 3, 7);
    full.get(2)!.alive = false;
    full.get(3)!.alive = false;

    const world = fork(full);
    collect(world);
    expect(() => insert(world, 9, 2, 50)).toThrow(/collectedReference/);
    expect(() => insert(world, 9, 3, 50)).toThrow(/collectedReference/);

    for (const [id, p] of [
      [5, 40],
      [6, 15],
      [7, 9],
      [8, 2],
    ] as const) {
      insert(full, id, 1, p);
      insert(world, id, 1, p);
    }
    expect(visibleOrder(world)).toEqual(visibleOrder(full));
  });

  it("survives 300 fuzzed histories through three collection generations with interleaved future suffixes", () => {
    let totalCollected = 0;
    let totalStubbed = 0;
    let deepestStub = 0;
    for (let run = 0; run < 300; run++) {
      const full: State = new Map();
      const world: State = new Map();
      let nextId = 1;
      const present = () => [...world.keys()];

      const author = (count: number) => {
        for (let i = 0; i < count; i++) {
          const ids = present();
          const after = ids.length === 0 || rnd(5) === 0 ? null : ids[rnd(ids.length)];
          const priority = rnd(1 << 28) * 8 + (nextId % 8); // unique, arrival-independent
          insert(full, nextId, after, priority);
          insert(world, nextId, after, priority);
          nextId++;
        }
      };
      const mutateFlags = () => {
        for (const id of present()) {
          const w = world.get(id)!;
          const f = full.get(id)!;
          if (w.alive && rnd(3) === 0) w.alive = f.alive = false;
          if (!w.alive && rnd(4) === 0) {
            const pin = rnd(2) === 0;
            w.pinned = f.pinned = pin;
          }
        }
      };

      author(20 + rnd(30));
      for (let generation = 0; generation < 3; generation++) {
        mutateFlags();
        const { collected, stubbed } = collect(world);
        totalCollected += collected.length;
        totalStubbed += stubbed.length;
        for (const id of stubbed) {
          const slot = world.get(id)!.slot;
          if (slot.kind === "stub") deepestStub = Math.max(deepestStub, slot.coord.length);
        }
        // Every survivor still resolves, in the exact order full history gives it.
        const keep = new Set(world.keys());
        expect(presentOrder(world)).toEqual(
          traverse(full)
            .filter((e) => keep.has(e.id))
            .map((e) => e.id),
        );
        expect(visibleOrder(world)).toEqual(visibleOrder(full));
        author(5 + rnd(15));
        expect(visibleOrder(world)).toEqual(visibleOrder(full));
      }
    }
    // Non-vacuity: the fuzz must actually collect, stub, and compose ranks across generations.
    expect(totalCollected).toBeGreaterThan(3000);
    expect(totalStubbed).toBeGreaterThan(500);
    expect(deepestStub).toBeGreaterThanOrEqual(4); // at least one multi-generation composition
  });

  it("re-stubs on a later collection: rank composes by prefix extension, retention never couples neighbouring survivors", () => {
    // Gen 1: A -> C(dead) -> F(keeper). Gen 2: F dies; G was anchored on F. G's walk passes
    // through F's sealed stub coordinate, so its new coord extends F's — no chain, no coupling.
    const full: State = new Map();
    insert(full, 1, null, 1);
    insert(full, 2, 1, 10);
    insert(full, 3, 2, 7); // F
    full.get(2)!.alive = false;
    const world = fork(full);
    collect(world);

    insert(full, 4, 3, 9); // G after F
    insert(world, 4, 3, 9);
    full.get(3)!.alive = false;
    world.get(3)!.alive = false;
    collect(world);
    expect(world.has(3)).toBe(false); // the old anchor was collectible — no retention coupling
    expect(visibleOrder(world)).toEqual(visibleOrder(full));
    const g = world.get(4)!;
    expect(g.slot.kind).toBe("stub");
    // F's coord was [-10, 0]; G extends it.
    expect((g.slot as { coord: Coord }).coord.slice(0, 2)).toEqual([-10, 0]);
  });

  it("stub depth grows with collection generations at one hotspot, not with document size or run length", () => {
    const depthAfter = (generations: number, runLength: number) => {
      const world: State = new Map();
      let nextId = 1;
      insert(world, nextId++, null, 1);
      let keeper = 1;
      for (let g = 0; g < generations; g++) {
        let anchor = keeper;
        for (let i = 0; i < runLength; i++) {
          insert(world, nextId, anchor, 1000 + g * runLength + i);
          anchor = nextId++;
        }
        const newKeeper = anchor;
        // Kill the old keeper and the whole run except its tail, then collect.
        world.get(keeper)!.alive = keeper === 1 ? true : false;
        for (const el of world.values()) {
          if (el.id !== newKeeper && el.id !== 1 && el.id > 1) el.alive = false;
        }
        collect(world);
        keeper = newKeeper;
      }
      const el = world.get(keeper)!;
      return el.slot.kind === "stub" ? (el.slot as { coord: Coord }).coord.length : 1;
    };

    const d10short = depthAfter(10, 5);
    const d10long = depthAfter(10, 200);
    const d40 = depthAfter(40, 5);
    expect(d10short).toBe(d10long); // run length (document volume) does not enter
    expect(d40 - d10short).toBeLessThanOrEqual(30); // ~1 component per generation
    expect(d40).toBeGreaterThan(d10short);
    // Contrast with T4's measured behaviour (densekey.research.test.ts): key depth there grows
    // with document volume for every pattern; here depth is generation-bound and volume-free.
  });

  it("cost is boundary-proportional: an edit-then-delete trace stubs the boundaries, not the elements", () => {
    const world: State = new Map();
    let nextId = 1;
    // Type 40 paragraphs of 100 chars, then delete 32 whole paragraphs, keeping 8 alive.
    const paragraphTails: number[] = [];
    let anchor: number | null = null;
    for (let p = 0; p < 40; p++) {
      for (let i = 0; i < 100; i++) {
        insert(world, nextId, anchor, nextId * 7 + 1);
        anchor = nextId++;
      }
      paragraphTails.push(anchor!);
    }
    let killed = 0;
    const orderBefore = traverse(world);
    for (let p = 0; p < 40; p++) {
      if (p % 5 === 0) continue; // every fifth paragraph survives
      const start = p * 100;
      for (let i = start; i < start + 100; i++) {
        orderBefore[i].alive = false;
        killed++;
      }
    }
    const { collected, stubbed } = collect(world);
    expect(collected.length).toBe(killed); // 3,200 elements collected
    expect(stubbed.length).toBeLessThanOrEqual(8); // one stub per surviving region boundary

    // Byte model: stub = anchor(25) + head PriorityKey(33) + rank components(4 each) + frame(6).
    const stubBytes = stubbed.reduce((sum, id) => {
      const coord = (world.get(id)!.slot as { coord: Coord }).coord;
      return sum + 25 + 33 + (coord.length - 1) * 4 + 6;
    }, 0);
    // T4 pays its measured ~31 B mean key on every element ever authored (densekey: sequential
    // typing at N=4,000; deeper at this N), including the 3,200 dead ones before they die.
    const t4Bytes = 4000 * 31;
    expect(stubBytes).toBeLessThan(t4Bytes / 100);
  });

  it("classifies collected against unarrived deterministically once the cut is recorded (T6's admission repair of §15/H3)", () => {
    // With the collection cut recorded as a base fact, admission distinguishes the two absences
    // the reviewer said §14.H3 could not: below-cut and absent => collected (terminal refusal);
    // above-cut => not yet arrived (nonterminal park).
    const world: State = new Map();
    insert(world, 1, null, 1);
    insert(world, 2, 1, 10);
    world.get(2)!.alive = false;
    const cut = 2; // clock: every id <= 2 is inside the collected context
    collect(world);

    const classify = (ref: number) =>
      world.has(ref) ? "resolves" : ref <= cut ? "collectedReference" : "park";
    expect(classify(1)).toBe("resolves");
    expect(classify(2)).toBe("collectedReference");
    expect(classify(7)).toBe("park");
    // Stable across time and replicas: the inputs are the durable cut and the durable fact set.
    expect(classify(2)).toBe("collectedReference");
  });
});

describe("T6 — base axiomatization without stubs", () => {
  it("drifts: a rope that keeps survivors positionally but drops the dead child-index entry misorders a future insert against a survivor", () => {
    // A -> C(dead, p=10) -> F(alive). T6-pure collects C, keeps F in the rope span where C's
    // subtree sat, and drops C from the child index. New N after A with p=20.
    //
    // Full history: p(N)=20 > p(C)=10, so N precedes C's span => order [A, N, F].
    //
    // The registered splice rule (DESIGN.md, feed cuts): "Insertion reads the adjacent child
    // there and splices its open/close pair before the next sibling's open marker, after the
    // prior sibling's close marker, or immediately before the anchor's close marker." With C
    // gone, A's child index is empty; N has no sibling and splices immediately before A's close
    // marker — the end of A's span, after F.
    const t6Order = ["A", "F", "N"];
    const fullOrder = ["A", "N", "F"];
    expect(t6Order).not.toEqual(fullOrder);

    // The same construction under T5 stubs is exact, because the stub retains p(C) as its head
    // coordinate — the one fact the splice needs and the rope no longer holds.
    const full: State = new Map();
    insert(full, 1, null, 1);
    insert(full, 2, 1, 10);
    insert(full, 3, 2, 7);
    full.get(2)!.alive = false;
    const world = fork(full);
    collect(world);
    insert(full, 4, 1, 20);
    insert(world, 4, 1, 20);
    expect(visibleOrder(world)).toEqual([1, 4, 3]);
    expect(visibleOrder(world)).toEqual(visibleOrder(full));
  });
});
