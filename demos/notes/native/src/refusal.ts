import type { Revision } from "../../lib/refused";

/** What a revision is, as the history strip names it. */
export function what(revision: Revision): string {
  switch (revision.origin) {
    case "savepoint":
      return "Saved version";
    case "rejected":
      return "Your edit that wasn’t saved";
    case "displaced":
      return "Replaced by a newer edit";
    default:
      return "Deleted";
  }
}
