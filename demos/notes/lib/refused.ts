import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import { REFUSED, REFUSED_OTHER } from "./sentences.ts";

/** A page's revision as `rev:list` answers it. */
export type Revision = FunctionReturnType<typeof api.rev.list>["page"][number];

/**
 * The write of a page the deployment refused that needs you: the page's newest revision across its
 * row and its blocks' rows (`rev:newest`), while that is a `rejected` one. A restore or a save of
 * the page lands a newer revision and so clears it; a write the device ran is refused only as that
 * revision, never by its call (docs/spec/runtime/client.yaml).
 */
export function refusal<R extends Pick<Revision, "origin">>(
  newest: R | null | undefined,
): R | undefined {
  return newest?.origin === "rejected" ? newest : undefined;
}

/** Why the deployment refused a write, in one plain sentence: the handler's own code where it
 * threw one, else the refusal's. */
export function why(revision: Pick<Revision, "code" | "data">): string {
  const data: unknown = revision.data;
  const code =
    typeof data === "object" && data !== null && "code" in data && typeof data.code === "string"
      ? data.code
      : revision.code;
  return (
    (code !== undefined && Object.hasOwn(REFUSED, code) ? REFUSED[code] : undefined) ??
    REFUSED_OTHER
  );
}
