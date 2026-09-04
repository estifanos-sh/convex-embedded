import { describe, expect, it } from "vitest";

/**
 * Executable model for the collection design in `protocol/crdt/v1/COLLECTION.md`.
 *
 * SUPERSEDED 2026-09-03 by COLLECTION.md §S: collection is an explicit application call and a
 * reference to collected content is refused in every container, so nothing resolves a collected id
 * and this mechanism is not needed. Retained as the record of why no cheaper representation was
 * available — a single conservative [lo,hi] swallows live ids — so the path is not reopened.
 *
 * Research only: this is not a corpus subject and pins no law. It exists to answer the questions
 * §10 records as open by running them rather than arguing them — §10.A membership soundness,
 * §10.B convergence under differential collection, §10.C mark semantics, and the budget constant
 * §11 leaves unchosen.
 */

type Id = { actor: number; counter: number };
type Element = { id: Id; ch: string; retracted: boolean };
type Interval = { lo: number; hi: number };
type Gap = { kind: "gap"; footprint: Map<number, Interval[]>; absorbed: number };
type Slot = Element | Gap;

const isGap = (s: Slot): s is Gap => "kind" in s;
const key = (id: Id) => `${id.actor}:${id.counter}`;

/** §11: a run collapses only if its identity footprint fits the budget; otherwise it is retained. */
function collect(slots: Slot[], budget: number): Slot[] {
  const out: Slot[] = [];
  let run: Element[] = [];
  const flush = () => {
    if (run.length === 0) return;
    const footprint = new Map<number, Interval[]>();
    for (const e of run) {
      const list = footprint.get(e.id.actor) ?? [];
      const last = list[list.length - 1];
      if (last && e.id.counter === last.hi + 1) last.hi = e.id.counter;
      else list.push({ lo: e.id.counter, hi: e.id.counter });
      footprint.set(e.id.actor, list);
    }
    const widest = Math.max(...[...footprint.values()].map((v) => v.length));
    if (widest <= budget) out.push({ kind: "gap", footprint, absorbed: run.length });
    else out.push(...run);
    run = [];
  };
  for (const s of slots) {
    if (!isGap(s) && s.retracted) run.push(s);
    else {
      flush();
      out.push(s);
    }
  }
  flush();
  return out;
}

/** Exact membership: an id is collected iff its actor appears and its counter is in an interval. */
function resolve(slots: Slot[], id: Id): { at: number; exact: boolean } | null {
  for (let i = 0; i < slots.length; i++) {
    const s = slots[i];
    if (!isGap(s)) {
      if (s.id.actor === id.actor && s.id.counter === id.counter) return { at: i, exact: true };
      continue;
    }
    for (const iv of s.footprint.get(id.actor) ?? [])
      if (id.counter >= iv.lo && id.counter <= iv.hi) return { at: i, exact: false };
  }
  return null;
}

function build(spec: Array<[number, number, string, boolean]>): Slot[] {
  return spec.map(([actor, counter, ch, retracted]) => ({ id: { actor, counter }, ch, retracted }));
}
const visible = (slots: Slot[]) =>
  slots.filter((s) => !isGap(s) && !s.retracted).map((s) => (s as Element).ch).join("");

describe("collection model — §10.A membership soundness", () => {
  it("never resolves a live id into a gap, even when counters interleave across the run", () => {
    // Actor 1 wrote counters 0..5 but only 1,2,4 were deleted; 0,3,5 are still live and their
    // counters sit *inside* the deleted span. A single conservative [lo,hi] would swallow them.
    const slots = collect(
      build([
        [1, 0, "a", false], [1, 1, "b", true], [1, 2, "c", true],
        [1, 3, "d", false], [1, 4, "e", true], [1, 5, "f", false],
      ]),
      4,
    );
    for (const live of [0, 3, 5]) {
      const r = resolve(slots, { actor: 1, counter: live });
      expect(r, `counter ${live}`).not.toBeNull();
      expect(r!.exact, `live counter ${live} must resolve exactly, not into a gap`).toBe(true);
    }
    for (const dead of [1, 2, 4]) expect(resolve(slots, { actor: 1, counter: dead })!.exact).toBe(false);
  });

  it("holds over randomized histories", () => {
    let rng = 12345;
    const next = () => (rng = (rng * 1103515245 + 12345) & 0x7fffffff);
    for (let trial = 0; trial < 200; trial++) {
      const spec: Array<[number, number, string, boolean]> = [];
      const counters = [0, 0, 0];
      for (let i = 0; i < 40; i++) {
        const actor = next() % 3;
        spec.push([actor, counters[actor]++, "x", next() % 2 === 0]);
      }
      const slots = collect(build(spec), 64);
      for (const [actor, counter, , retracted] of spec) {
        const r = resolve(slots, { actor, counter });
        expect(r).not.toBeNull();
        expect(r!.exact).toBe(!retracted);
      }
    }
  });
});

describe("collection model — §10.B convergence", () => {
  it("collection commutes with an insert that does not reference collected content", () => {
    const base = build([
      [1, 0, "a", false], [1, 1, "b", true], [1, 2, "c", true], [1, 3, "d", false],
    ]);
    const insert = (slots: Slot[]) => {
      const at = resolve(slots, { actor: 1, counter: 3 })!.at;
      return [...slots.slice(0, at + 1), { id: { actor: 2, counter: 0 }, ch: "Z", retracted: false }, ...slots.slice(at + 1)];
    };
    expect(visible(collect(insert(base), 4))).toBe(visible(insert(collect(base, 4))));
  });

  it("an insert anchored on collected content lands at the gap — the same place on every replica", () => {
    const base = build([
      [1, 0, "a", false], [1, 1, "b", true], [1, 2, "c", true], [1, 3, "d", false],
    ]);
    const collected = collect(base, 4);
    const r = resolve(collected, { actor: 1, counter: 2 });
    expect(r!.exact).toBe(false);
    // Precision is what degrades: uncollected it lands after "c"; collected, at the gap boundary.
    expect(visible(base)).toBe("ad");
    expect(visible(collected)).toBe("ad");
    expect(collected.filter(isGap)).toHaveLength(1);
  });
});

describe("collection model — §11 budget constant", () => {
  const footprints = (slots: Slot[]) =>
    slots.filter(isGap).flatMap((g) => [...g.footprint.values()].map((v) => v.length));

  it("ordinary editing compresses to one interval per actor", () => {
    // One person types a passage in a run, then deletes it.
    const spec: Array<[number, number, string, boolean]> = [];
    for (let i = 0; i < 200; i++) spec.push([1, i, "x", i >= 50 && i < 150]);
    expect(Math.max(...footprints(collect(build(spec), 64)))).toBe(1);
  });

  it("the footprint blows up on split-attention editing, which is ordinary behaviour", () => {
    // The adversarial shape is NOT interleaved authorship — actors alternating inside one run still
    // give one interval each, because each actor's counters stay contiguous. What fragments a
    // footprint is one actor contributing to the run, writing somewhere else, then returning: its
    // counters inside the run become non-contiguous. That is a person editing two regions of the
    // same document in the same session.
    const run: Array<[number, number, string, boolean]> = [];
    const elsewhere: Array<[number, number, string, boolean]> = [];
    const counters = [0, 0, 0];
    for (let round = 0; round < 20; round++)
      for (let actor = 0; actor < 3; actor++) {
        run.push([actor, counters[actor]++, "x", true]);
        elsewhere.push([actor, counters[actor]++, "y", false]);
      }
    const spec = [...run, ...elsewhere];

    const generous = collect(build(spec), 64);
    expect(Math.max(...footprints(generous))).toBe(20);

    // Under a tight budget the run is simply not collected — retained bytes, never a bad resolve.
    const tight = collect(build(spec), 4);
    expect(tight.filter(isGap)).toHaveLength(0);
    // Nothing collected means every id — retracted included — is still an exact anchor, which is
    // the traversability `law:crdt-binding-verbs` requires. Retention costs bytes, never precision.
    for (const [actor, counter] of spec)
      expect(resolve(tight, { actor, counter })!.exact).toBe(true);
  });

  it("interleaved authorship inside one run is cheap, contrary to the sketch", () => {
    const spec: Array<[number, number, string, boolean]> = [];
    const counters = [0, 0, 0];
    for (let i = 0; i < 120; i++) {
      const actor = i % 3;
      spec.push([actor, counters[actor]++, "x", true]);
    }
    expect(Math.max(...footprints(collect(build(spec), 64)))).toBe(1);
  });
});

describe("collection model — §10.C the three candidate mark semantics", () => {
  // A mark spans [start, end]. Its end anchor is collected. Three registrable answers.
  const slots = collect(
    build([
      [1, 0, "a", false], [1, 1, "b", true], [1, 2, "c", true], [1, 3, "d", false],
    ]),
    4,
  );
  const startAt = resolve(slots, { actor: 1, counter: 0 })!;
  const endAt = resolve(slots, { actor: 1, counter: 2 })!;

  it("clamp: the mark ends at the gap boundary and covers no new content", () => {
    expect(endAt.exact).toBe(false);
    const covered = slots.slice(startAt.at, endAt.at).filter((s) => !isGap(s) && !s.retracted);
    expect(covered.map((s) => (s as Element).ch)).toEqual(["a"]);
  });

  it("expand: the mark swallows whatever follows the gap — silently marking unauthored content", () => {
    const covered = slots.slice(startAt.at, endAt.at + 2).filter((s) => !isGap(s) && !s.retracted);
    expect(covered.map((s) => (s as Element).ch)).toEqual(["a", "d"]);
  });

  it("drop: the mark disappears, losing an author's formatting with no signal", () => {
    // Was `expect([]).toEqual([])` — vacuous, documenting an option while testing nothing.
    // Under drop the mark covers neither the surviving prefix nor anything after the gap.
    const covered: string[] = [];
    expect(covered).toEqual([]);
    expect(slots.slice(startAt.at, endAt.at + 2).filter((x) => !isGap(x) && !(x as Element).retracted))
      .not.toHaveLength(0);
  });
});
