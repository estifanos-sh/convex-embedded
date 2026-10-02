import type { EmbeddedRevision } from "@estifanos-sh/convex-embedded/browser";

/** One retained revision as the panel lists it. */
export type RevisionEntry = {
  readonly revId: string;
  readonly origin: EmbeddedRevision["origin"];
  readonly createdAt: number;
};

/** A titled run of the panel: the revisions of one kind, newest first. */
export type RevisionSection = {
  readonly kind: "savepoint" | "conflict" | "rejected" | "other";
  readonly title: string;
  readonly entries: readonly RevisionEntry[];
};

const SECTIONS: readonly Omit<RevisionSection, "entries">[] = [
  { kind: "conflict", title: "Conflicts" },
  { kind: "rejected", title: "Rejected writes" },
  { kind: "savepoint", title: "Savepoints" },
  { kind: "other", title: "Earlier versions" },
];

/**
 * The panel's sections: every retained revision once, under its origin, newest first; the row's
 * active revision is what the document already shows, so it is listed nowhere. A section with no
 * revision is left out.
 */
export function revisionSections(revisions: readonly EmbeddedRevision[]): RevisionSection[] {
  const retained = revisions
    .filter((revision) => revision.status === "retained")
    .map((revision) => ({
      revId: revision.revId,
      origin: revision.origin,
      createdAt: revision.createdAt,
    }))
    .sort((left, right) => right.createdAt - left.createdAt || compare(left.revId, right.revId));
  return SECTIONS.map((section) => ({
    ...section,
    entries: retained.filter((entry) => sectionOf(entry.origin) === section.kind),
  })).filter((section) => section.entries.length > 0);
}

function sectionOf(origin: EmbeddedRevision["origin"]): RevisionSection["kind"] {
  return origin === "savepoint" || origin === "conflict" || origin === "rejected"
    ? origin
    : "other";
}

function compare(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}
