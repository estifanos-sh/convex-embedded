import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";
import { expect, test } from "vitest";

import { revisionSections } from "../src/lib/revisions";

const settings = {
  testCases: 300,
  derandomize: true,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};
const ORIGINS = ["savepoint", "conflict", "rejected", "displaced", "delete"] as const;
const KINDS = ["conflict", "rejected", "savepoint", "other"] as const;

/**
 * The revisions panel over drawn revision lists: every retained revision is listed exactly once,
 * under the section its origin names (refused writes first), each section newest first, no
 * section empty, and the row's active revision nowhere.
 */
test("the panel lists every retained revision once, under its origin, newest first", () => {
  hegel.test((tc) => {
    const drawn = tc.draw(
      gs.arrays(
        gs.tuples(
          gs.sampledFrom(ORIGINS),
          gs.booleans(),
          gs.integers({ minValue: 0, maxValue: 20 }),
        ),
        { maxSize: 24 },
      ),
    );
    const revisions: EmbeddedRevision[] = drawn.map(([origin, active, createdAt], index) => ({
      revId: `rev${index}`,
      groupId: `group${index}`,
      table: "documents",
      rowId: "row",
      origin,
      status: active ? "active" : "retained",
      createdAt,
      deleted: origin === "delete",
      merge: [],
    }));
    const sections = revisionSections(revisions);
    const listed = sections.flatMap((section) => section.entries.map((entry) => entry.revId));
    const retained = revisions.filter((revision) => revision.status === "retained");
    expect([...listed].sort()).toEqual(retained.map((revision) => revision.revId).sort());
    expect(sections.map((section) => section.kind)).toEqual(
      KINDS.filter((kind) => sections.some((section) => section.kind === kind)),
    );
    for (const section of sections) {
      expect(section.entries.length).toBeGreaterThan(0);
      for (const entry of section.entries) {
        const kind =
          entry.origin === "displaced" || entry.origin === "delete" ? "other" : entry.origin;
        expect(kind).toBe(section.kind);
      }
      const times = section.entries.map((entry) => entry.createdAt);
      expect(times).toEqual([...times].sort((left, right) => right - left));
    }
  }, settings);
});
