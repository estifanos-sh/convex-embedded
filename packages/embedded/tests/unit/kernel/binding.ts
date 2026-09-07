import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { FieldView } from "../../../src/kernel/binding.js";
import { type Scenario } from "../../../src/kernel/state.js";

const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const behavior = readJson("binding/behavior.json") as {
  sources: {
    id: string;
    field: string;
    epoch: string;
    path: string;
    containerId: string;
    delivery?: string[];
  }[];
  expected: Record<string, any>;
  surface: Record<string, string[]>;
};

/**
 * Open one corpus source through the binding.
 *
 * A source names a merge case, a container inside it, and optionally the delivery order to open at.
 * The delivery is what makes the prefix sources meaningful: the same case read at a partial
 * delivery is a different state, and a binding that ignored it would report the converged answer
 * for a replica that has not converged.
 */
const open = (id: string): FieldView => {
  const source = behavior.sources.find((each) => each.id === id);
  if (source === undefined) throw new Error(`unknown source ${id}`);
  const scenario = readJson(source.path) as Scenario & { deliveries: string[][] };
  return FieldView.open(scenario, source.delivery ?? scenario.deliveries[0]!, source.containerId);
};

describe("scalar container reads", () => {
  it("reports the register's winner and which operation wrote it", () => {
    const entry = open("register").registerGet();
    expect(entry).toEqual(behavior.expected.register.entry);
  });

  it("reports an exact count", () => {
    expect(open("count").countGet()).toBe(behavior.expected.count.value);
  });

  it("pages a set in its canonical order and answers membership", () => {
    const view = open("set");
    const { values } = behavior.expected.set;
    expect(view.setList(64).page).toEqual(values);
    expect(view.setList(64).isDone).toBe(true);
    for (const value of values) expect(view.setHas(value)).toBe(true);
    expect(view.setHas({ type: "string", value: "absent" })).toBe(false);
  });

  it("pages a map with provenance and resolves one key", () => {
    const view = open("map");
    const { entries } = behavior.expected.map;
    expect(view.mapList(64).page).toEqual(entries);
    expect(view.mapGet(entries[0].key)).toEqual(entries[0]);
    expect(view.mapGet("absent")).toBeNull();
  });
});

describe("ordered container reads", () => {
  it("pages a sequence, naming the placement that put each element where it is", () => {
    const view = open("sequence");
    const { entries } = behavior.expected.sequence;
    expect(view.sequenceList(64).page).toEqual(entries);
    expect(view.sequenceGet(entries[0].id)).toEqual(entries[0]);
    expect(view.sequenceGet("ghost:1:0")).toBeNull();
  });

  it("captures and locates a sequence gap, round-tripping every one", () => {
    const view = open("sequence");
    const { captures, locates } = behavior.expected.sequence;
    expect(captures.map((_: unknown, index: number) => view.sequenceCapture(index))).toEqual(
      captures,
    );
    for (const [anchor, index] of locates) expect(view.sequenceLocate(anchor)).toBe(index);
    // Capture and locate are inverse over the gaps that exist.
    for (const [index, anchor] of captures.entries()) {
      expect(view.sequenceLocate(anchor)).toBe(index);
    }
  });

  it("locates an anchor whose element is no longer visible", () => {
    // A hidden group's element contributes nothing to the sequence, but a token anchored on it
    // still resolves — to the gap it would have occupied.
    const view = open("hidden-sequence");
    const { entries, captures, locates } = behavior.expected.hiddenSequence;
    expect(view.sequenceList(64).page).toEqual(entries);
    expect(captures.map((_: unknown, index: number) => view.sequenceCapture(index))).toEqual(
      captures,
    );
    for (const [anchor, index] of locates) expect(view.sequenceLocate(anchor)).toBe(index);
  });

  it("pages text in Unicode scalars, carrying each scalar's identity", () => {
    const view = open("text");
    const { runs, gets, absent, captures, locates } = behavior.expected.text;
    const listed = view.textList(64).page;
    expect(listed.map((scalar) => scalar.value).join("")).toBe(runs[0].text);
    expect(listed.map((scalar) => scalar.id)).toEqual(runs[0].scalarIds);
    for (const { id, value } of gets) expect(view.textGet(id)).toEqual({ id, value });
    // A scalar id inside another scalar's span names nothing: ids come from the read, never from
    // arithmetic on an index.
    expect(view.textGet(absent)).toBeNull();
    expect(captures.map((_: unknown, index: number) => view.textCapture(index))).toEqual(captures);
    for (const [anchor, index] of locates) expect(view.textLocate(anchor)).toBe(index);
  });

  it("pages marks separately from the text they cover", () => {
    const view = open("marks");
    const { scalarId, entries } = behavior.expected.marks;
    expect(view.textMarkList(scalarId, 64).page).toEqual(entries);
    expect(view.textMarkGet(scalarId, entries[0].key)).toEqual(entries[0]);
    expect(view.textMarkGet(scalarId, "absent")).toBeNull();
  });

  it("lists one tree parent's direct children and no descendants", () => {
    const view = open("tree");
    const { roots, parent, children } = behavior.expected.tree;
    expect(view.treeList(null, 64).page).toEqual(roots);
    expect(view.treeList(parent, 64).page).toEqual(children);
    // The roots carry children of their own, and none of them appear in the root listing.
    expect(view.treeList(null, 64).page.map((entry) => entry.id)).not.toContain(children[0].id);
  });

  it("locates a losing placement under a hidden parent", () => {
    const view = open("hidden-tree");
    const { parent, children, losingPosition, locatedIndex } = behavior.expected.hiddenTree;
    expect(view.treeList(parent, 64).page).toEqual(children);
    expect(view.treeLocate(parent, losingPosition)).toBe(locatedIndex);
  });

  it("locates a placement suppressed for closing a cycle", () => {
    const view = open("cycle-tree");
    const { parent, children, suppressedPosition, locatedIndex } = behavior.expected.cycleTree;
    expect(view.treeList(parent, 64).page).toEqual(children);
    expect(view.treeLocate(parent, suppressedPosition)).toBe(locatedIndex);
  });
});

/**
 * Three rules the binding corpus's own sources cannot separate, driven through the same surface
 * against merge cases that can.
 *
 * Its sequence source never moves a surviving element, so an element's id and its placement id
 * coincide there; its tree sources list a parent with no children either way; and its mark source
 * carries one key, which no ordering can distinguish. Each is a gap in what the sources witness
 * rather than in the rule.
 */
describe("rules the binding sources coincide on", () => {
  const openCase = (path: string, containerId: string, delivery?: number): FieldView => {
    const scenario = readJson(path) as Scenario & { deliveries: string[][] };
    return FieldView.open(scenario, scenario.deliveries[delivery ?? 0]!, containerId);
  };

  it("names the move that placed an element, not the element", () => {
    const view = openCase("cases/sequence/concurrent-move-winner.json", "items");
    const moved = view.sequenceList(64).page.find((entry) => entry.positionId !== entry.id);
    expect(moved, "a moved element whose move survives").toBeDefined();
    // The element keeps its identity across the move; only where it sits changed.
    expect(moved!.id).not.toBe(moved!.positionId);
    expect(view.sequenceGet(moved!.id)).toEqual(moved);
  });

  it("takes a retracted node's descendants with it", () => {
    const view = openCase("cases/tree/retract-descendant.json", "outline");
    const roots = view.treeList(null, 64).page;
    expect(roots.length).toBeGreaterThan(0);
    // Every root lists no children: the retracted node is gone and so is everything beneath it.
    for (const root of roots) expect(view.treeList(root.id, 64).page).toEqual([]);
    // And the retracted node is not itself reachable as a child of anything that remains.
    const listed = new Set(roots.map((root) => root.id));
    for (const root of roots) {
      for (const child of view.treeList(root.id, 64).page) expect(listed.has(child.id)).toBe(true);
    }
  });

  it("orders several mark keys on one scalar by their bytes", () => {
    const view = openCase("cases/text/marks-affinity.json", "body");
    const scalars = view.textList(64).page;
    const many = scalars
      .map((scalar) => view.textMarkList(scalar.id, 64).page)
      .find((marks) => marks.length > 1);
    expect(many, "a scalar carrying more than one mark key").toBeDefined();
    const keys = many!.map((mark) => mark.key);
    expect(keys).toEqual([...keys].sort());
    expect(new Set(keys).size).toBe(keys.length);
  });
});

describe("container references", () => {
  it("distinguishes active, dormant, and never-created", () => {
    const view = open("container");
    const { active, dormant, unknown } = behavior.expected.container;
    expect(view.containerGet(active.id)).toEqual(active);
    // Dormant is not unknown: the container exists and its content is retained, it just lost the
    // ownership race. Reporting it as absent would say the data was gone.
    expect(view.containerGet(dormant.id)).toEqual(dormant);
    expect(view.containerGet(unknown.id)).toBeNull();
  });

  it("reads the state a partial delivery actually exposes", () => {
    // The same case at a prefix delivery: the other replacement won, so active and dormant swap.
    const view = open("prefix-container");
    const { active, dormant } = behavior.expected.prefixContainer;
    expect(view.containerGet(active.id)).toEqual(active);
    expect(view.containerGet(dormant.id)).toEqual(dormant);
    expect(active.id).not.toBe(behavior.expected.container.active.id);
  });
});

describe("the surface the binding publishes", () => {
  it("names no read namespace", () => {
    expect(behavior.surface.forbiddenNamespaces).toContain("read");
    expect(Object.getOwnPropertyNames(FieldView.prototype)).not.toContain("read");
  });

  it("offers every registered observation verb and no unbounded accessor", () => {
    const methods = Object.getOwnPropertyNames(FieldView.prototype);
    for (const [container, verbs] of Object.entries(behavior.surface)) {
      if (container === "forbiddenNamespaces" || container === "position") continue;
      for (const verb of verbs) {
        if (!["get", "has", "list"].includes(verb)) continue;
        const name = `${container}${verb[0]!.toUpperCase()}${verb.slice(1)}`;
        expect(methods, `${container}.${verb}`).toContain(name);
      }
    }
    // No full-text, full-sequence, or recursive-tree read exists to be called by accident.
    for (const forbidden of ["textAll", "sequenceAll", "treeDescendants", "read"]) {
      expect(methods).not.toContain(forbidden);
    }
  });
});
