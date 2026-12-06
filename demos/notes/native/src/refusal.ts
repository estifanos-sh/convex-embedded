import type { api } from "$convex/_generated/api";
import type { FunctionReturnType } from "convex/server";

export type Revision = FunctionReturnType<typeof api.rev.list>["page"][number];

/** Why the deployment refused a write, in one plain sentence, from the refusal its revision keeps. */
export function why(revision: Revision): string {
  const data: unknown = revision.data;
  const code =
    typeof data === "object" && data !== null && "code" in data && typeof data.code === "string"
      ? data.code
      : revision.code;
  switch (code) {
    case "LOCKED":
      return "Someone locked the page before it arrived.";
    case "FORBIDDEN":
      return "You could no longer edit this space when it arrived.";
    case "NOT_FOUND":
      return "What it changed was deleted on another device first.";
    case "EMBEDDED_INADMISSIBLE":
      return "It was larger than one save can hold.";
    default:
      return "The server didn’t accept it.";
  }
}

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
