import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import { CALLED, CALLED_OTHER, REFUSED, REFUSED_OTHER } from "./sentences.ts";
import { LOCKED } from "./workspace.ts";

/** The pages of Home's Recent, and so the pages whose newest write Home checks for a refusal. */
export const RECENT = 8;

/** A page's revision as `rev:list` answers it. */
export type Revision = FunctionReturnType<typeof api.rev.list>["page"][number];

/**
 * A call this device made that the deployment refused once no caller was left to hear it, as
 * `rev:unsaved` pages them (docs/spec/mutations/revisions.yaml, Called).
 */
export type Unsaved = FunctionReturnType<typeof api.rev.unsaved>["page"][number];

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

/** The handler's own code where it threw one, else the refusal's. */
function codeOf(revision: Pick<Revision, "code" | "data">): string | undefined {
  const code = field(revision.data, "code");
  return typeof code === "string" ? code : revision.code;
}

/** Why the deployment refused a write, in one plain sentence (`REFUSED`). */
export function why(revision: Pick<Revision, "code" | "data">): string {
  const code = codeOf(revision);
  return (
    (code !== undefined && Object.hasOwn(REFUSED, code) ? REFUSED[code] : undefined) ??
    REFUSED_OTHER
  );
}

/**
 * The code a refused write shows under Details: its own, where `REFUSED` has no sentence for it,
 * so every refusal the screen shows names its code (AGENTS.md, Typed).
 */
export function unexplained(revision: Pick<Revision, "code" | "data">): string | undefined {
  const code = codeOf(revision);
  return code !== undefined && Object.hasOwn(REFUSED, code) ? undefined : (code ?? "No code");
}

/**
 * The revisions a history strip lays out, oldest first, of the pages `rev:list` loaded so far: the
 * retained ones, each a version kept or a write refused, never the active one that is the page now.
 */
export function strip<R extends Pick<Revision, "status">>(listed: readonly R[]): R[] {
  return listed.filter((revision) => revision.status === "retained").reverse();
}

/** The title a revision kept, when its value names one in words; a sealed one's reads locked. */
export function keptTitle(revision: Pick<Revision, "value">): string | undefined {
  const value: unknown = revision.value;
  if (typeof value !== "object" || value === null) return undefined;
  const title = "title" in value ? value.title : undefined;
  if (title instanceof ArrayBuffer) return LOCKED;
  return typeof title === "string" && title !== "" ? title : undefined;
}

/** A refused write's card, titled by its page's name: "Your edit to Plans wasn’t saved". */
export function refusedTitle(page: string): string {
  return `Your edit to ${page} wasn’t saved`;
}

/** Why a write was refused, and where it is kept, in the sentences a card or banner says. */
export function refusedLine(revision: Pick<Revision, "code" | "data">): string {
  return `${why(revision)} It’s kept in the page’s history.`;
}

/** A field of `value` when it is an object holding one, else `undefined`. */
function field(value: unknown, name: string): unknown {
  return typeof value === "object" && value !== null && name in value
    ? Reflect.get(value, name)
    : undefined;
}

/**
 * A refused call as {@link why} and {@link unexplained} read a refused write: its code, and the
 * data its handler's error carried (the call's `data.failure.data`), where the handler's own code is.
 */
export function called(call: Pick<Unsaved, "code" | "data">): Pick<Revision, "code" | "data"> {
  return { code: call.code, data: field(field(call.data, "failure"), "data") };
}

/**
 * A refused call's line, named from its own arguments, never a read it waits on: "Your new page
 * “Plans” wasn’t saved", "Your edit wasn’t saved".
 */
export function unsavedTitle(call: Pick<Unsaved, "path" | "data">): string {
  const [module = ""] = call.path.split(":");
  const what = CALLED[call.path] ?? CALLED[module] ?? CALLED_OTHER;
  const title = field(field(call.data, "args"), "title");
  return typeof title === "string" && title !== ""
    ? `Your ${what} “${title}” wasn’t saved`
    : `Your ${what} wasn’t saved`;
}
