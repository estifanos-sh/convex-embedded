import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  classify,
  GROUP_REJECTION_CODES,
  refusalOrder,
  requireRemovable,
  status,
  type AuthoredGroup,
  type Cause,
  type GroupRejectionCode,
  type Refusal,
} from "../../../src/kernel/recovery.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  groupRejectionCodes: string[];
  recovery: {
    groups: { id: string; dependencies: string[]; bytes: string; value: string }[];
    transientCause: Cause;
    terminalCause: Cause;
    terminalCodeSamples: GroupRejectionCode[];
    localWriteCause: Cause;
    refusalOrder: string[];
    materialized: string[];
    incomparableOrder: {
      groups: { id: string; dependencies: string[]; value: string }[];
      terminalIds: string[];
      expected: string[];
    };
  };
};

const spec = corpus.recovery;
const index = (groups: readonly AuthoredGroup[]): ReadonlyMap<string, AuthoredGroup> =>
  new Map(groups.map((group) => [group.id, group]));

const refusalsFor = (
  ids: readonly string[],
  code: GroupRejectionCode = "invalidGroup",
): Refusal[] => ids.map((id) => ({ id, code, cause: { code, message: "refused" } }));

/** Every group that is the named one or reaches it through dependencies. */
const blockedBy = (root: string, groups: readonly AuthoredGroup[]): string[] => {
  const blocked = new Set([root]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const group of groups) {
      if (!blocked.has(group.id) && group.dependencies.some((id) => blocked.has(id))) {
        blocked.add(group.id);
        grew = true;
      }
    }
  }
  return [...blocked];
};

describe("classifying a failure that rejected a write", () => {
  it("treats a terminal group disposition as a verdict", () => {
    for (const code of spec.terminalCodeSamples) {
      const verdict = classify({ code, message: "settled" });
      expect(verdict.kind).toBe("terminal");
      expect(verdict).toMatchObject({ code });
    }
  });

  it("treats an application's own refusal as a verdict", () => {
    expect(classify(spec.terminalCause, { applicationRefused: true }).kind).toBe("terminal");
  });

  it("keeps the work when the failure names no verdict", () => {
    // A replication code names an infrastructure disposition, so it is evidence for the transient
    // case rather than against it. A local commit failure carries no code at all.
    expect(classify(spec.transientCause).kind).toBe("transient");
    expect(classify(spec.localWriteCause).kind).toBe("transient");
    // The same cause, absent the application's own answer, is still transient: a verdict is never
    // inferred from a message.
    expect(classify(spec.terminalCause).kind).toBe("transient");
  });

  it("recognises exactly the registered group codes and no others", () => {
    expect([...GROUP_REJECTION_CODES]).toEqual(corpus.groupRejectionCodes);
    for (const code of corpus.groupRejectionCodes) {
      expect(classify({ code, message: "x" }).kind).toBe("terminal");
    }
    for (const code of ["EMBEDDED_REPLICATION", "EMBEDDED_RUNTIME", "EMBEDDED_DESYNC"]) {
      expect(classify({ code, message: "x" }).kind).toBe("transient");
    }
  });
});

describe("the order refusals are listed and removed in", () => {
  const groups = spec.groups.map(({ id, dependencies }) => ({ id, dependencies }));

  it("puts every descendant ahead of what it depends on", () => {
    const refused = blockedBy("local:1", groups);
    const ordered = refusalOrder(refusalsFor(refused), index(groups));
    expect(ordered.map((refusal) => refusal.id)).toEqual(spec.refusalOrder);
  });

  it("leaves an independent group alone", () => {
    // `local:4` depends on nothing that was refused, so refusing `local:1` does not block it.
    expect(blockedBy("local:1", groups)).not.toContain("local:4");
  });

  it("orders causally incomparable chains by descending group id, interleaving them", () => {
    const other = spec.incomparableOrder;
    const chains = other.groups.map(({ id, dependencies }) => ({ id, dependencies }));
    const refused = [...new Set(other.terminalIds.flatMap((id) => blockedBy(id, chains)))];
    const ordered = refusalOrder(refusalsFor(refused), index(chains));
    expect(ordered.map((refusal) => refusal.id)).toEqual(other.expected);
  });

  it("puts a descendant first even when it sorts below what it depends on", () => {
    // Both corpus vectors name ids that already descend in dependency order, so the tie-break alone
    // reproduces them and the topological rule goes unwitnessed. Here the two disagree: `aa:2`
    // depends on `bb:1` and sorts below it, so a pure descending sort would list the dependency
    // first and hand the caller a removal order that refuses on its first step.
    const inverted = [
      { id: "bb:1", dependencies: [] },
      { id: "aa:2", dependencies: ["bb:1"] },
    ];
    const ordered = refusalOrder(refusalsFor(["bb:1", "aa:2"]), index(inverted));
    expect(ordered.map((refusal) => refusal.id)).toEqual(["aa:2", "bb:1"]);
    expect(["bb:1", "aa:2"].sort().reverse()).toEqual(["bb:1", "aa:2"]);
  });

  it("is stable, so a caller walking it twice sees the same sequence", () => {
    const refused = blockedBy("local:1", groups);
    const shuffled = [...refusalsFor(refused)].reverse();
    expect(refusalOrder(shuffled, index(groups)).map((r) => r.id)).toEqual(
      refusalOrder(refusalsFor(refused), index(groups)).map((r) => r.id),
    );
  });

  it("revalidates dependents on removal, because the list is advisory", () => {
    const refused = blockedBy("local:1", groups);
    const refusals = refusalsFor(refused);
    // The order names `local:3` first, and only that one may actually go.
    expect(() => requireRemovable("local:3", refusals, index(groups))).not.toThrow();
    expect(() => requireRemovable("local:1", refusals, index(groups))).toThrow(/dependentsRemain/u);
    expect(() => requireRemovable("local:4", refusals, index(groups))).toThrow(/unknownRefusal/u);
  });

  it("unblocks the next refusal only once its dependent is gone", () => {
    const groupIndex = index(groups);
    let refusals = refusalsFor(blockedBy("local:1", groups));
    for (const id of spec.refusalOrder) {
      expect(() => requireRemovable(id, refusals, groupIndex)).not.toThrow();
      refusals = refusals.filter((refusal) => refusal.id !== id);
    }
    expect(refusals).toHaveLength(0);
  });
});

describe("what a refusal preserves", () => {
  it("keeps every authored value readable, refused ones included", () => {
    // A refusal preserves its local materialized recovery view: the application inspects what it
    // authored through ordinary reads rather than being handed raw bytes back.
    expect(spec.groups.map((group) => group.value)).toEqual(spec.materialized);
  });

  it("reports lifecycle, dirt, error and refusals as four independent facts", () => {
    const refusals = refusalsFor(["local:1"]);
    const pending = [{ id: "local:5", dependencies: [] }];
    const both = status({ closed: false, pending, error: spec.transientCause, refusals });
    // Error and refusal coexist; neither stands in for the other.
    expect(both).toEqual({
      lifecycle: "open",
      dirty: true,
      error: spec.transientCause,
      refused: 1,
    });

    const closed = status({ closed: true, pending, error: spec.transientCause, refusals });
    // Closing changes only the lifecycle. Dropping the count here would let an application close a
    // handle and conclude the work it refused had gone somewhere.
    expect(closed).toEqual({ ...both, lifecycle: "closed" });
  });
});
