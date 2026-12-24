import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import { CALLED, CALLED_OTHER, REFUSED, REFUSED_OTHER } from "./sentences.ts";
import { LOCKED, pageTitle, type Page } from "./workspace.ts";

/** The pages of Home's Recent. */
export const RECENT = 8;

/** A page's revision as `rev:list` answers it. */
export type Revision = FunctionReturnType<typeof api.rev.list>["page"][number];

/**
 * One card of Home's "Not saved": the newest refusal at its place, a row's or a call's, as
 * `rev:unsaved` pages them (docs/spec/mutations/revisions.yaml, Refused).
 */
export type Unsaved = FunctionReturnType<typeof api.rev.unsaved>["page"][number];

/**
 * Whether a revision keeps a write that was refused, which holds the code it was refused with: one
 * kept as it was typed, where it was saved merged with another's, holds none
 * (docs/spec/mutations/revisions.yaml, Refused, Archive).
 */
export function refused(revision: Pick<Revision, "origin" | "code">): boolean {
  return revision.origin === "rejected" && revision.code !== undefined;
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

/**
 * Why a page's write was refused, in the sentences its banner says, and that History keeps it where
 * it does: History lists the page row's revisions (`rev:list`), never its blocks'.
 */
export function noticeLine(unsaved: Unsaved): string {
  return inHistory(unsaved)
    ? `${why(called(unsaved))} It’s kept in the page’s history.`
    : why(called(unsaved));
}

/** Whether History holds the refusal: a write of the page row itself, its title or settings. */
export function inHistory(unsaved: Unsaved): boolean {
  return unsaved.subject === "row" && unsaved.table === "pages";
}

/**
 * The text a refused block edit kept, for its banner to show and copy, a keystroke's call by the
 * text it typed: a sealed block's reads locked; `undefined` for any other refusal.
 */
export function keptText(unsaved: Unsaved): string | undefined {
  if (unsaved.subject === "call") {
    if (unsaved.path !== "blocks:type") return undefined;
    const typed = field(field(unsaved.data, "args"), "text");
    if (typed instanceof ArrayBuffer) return LOCKED;
    return typeof typed === "string" ? typed : undefined;
  }
  if (unsaved.table !== "blocks") return undefined;
  const content = field(unsaved.value, "content");
  if (content instanceof ArrayBuffer) return LOCKED;
  const text = field(content, "text");
  return typeof text === "string" ? text : undefined;
}

/** A field of `value` when it is an object holding one, else `undefined`. */
function field(value: unknown, name: string): unknown {
  return typeof value === "object" && value !== null && name in value
    ? Reflect.get(value, name)
    : undefined;
}

/**
 * A refusal as {@link why} and {@link unexplained} read a refused write: its code, and the data its
 * handler's error carried, a call's in its `data.failure.data`, where the handler's own code is.
 */
export function called(unsaved: Unsaved): Pick<Revision, "code" | "data"> {
  return unsaved.subject === "row"
    ? { code: unsaved.code, data: unsaved.data }
    : { code: unsaved.code, data: field(field(unsaved.data, "failure"), "data") };
}

/**
 * The page a card names, by its place: a refused page's row, a row scoped to its page, or a call
 * whose row's refusal is kept beside it.
 */
export function unsavedPage(unsaved: Unsaved): string | undefined {
  if (unsaved.subject === "call")
    return unsaved.place === unsaved.revId ? undefined : unsaved.place;
  return unsaved.table === "pages" || unsaved.scope !== undefined ? unsaved.place : undefined;
}

/**
 * A card's heading, the same in every state: a call named by the arguments its person wrote
 * ("Your new page “Plans” wasn’t saved"), a row by its table alone, never by a value it kept,
 * which may name a page its reader lost ("Your edit wasn’t saved").
 */
export function unsavedTitle(unsaved: Unsaved): string {
  const [what, title] =
    unsaved.subject === "row"
      ? [CALLED[unsaved.table] ?? CALLED_OTHER, undefined]
      : [
          CALLED[unsaved.path] ?? CALLED[unsaved.path.split(":")[0] ?? ""] ?? CALLED_OTHER,
          field(field(unsaved.data, "args"), "title"),
        ];
  return typeof title === "string" && title !== ""
    ? `Your ${what} “${title}” wasn’t saved`
    : `Your ${what} wasn’t saved`;
}

/**
 * A card's page line, under its heading: the page's name once `rev:page` answers it readable, `""`
 * while that read is out, so the line keeps its height and the card never moves (Principle 4),
 * and `undefined` for a card that names no page or whose page its reader cannot read.
 */
export function unsavedContext(
  unsaved: Unsaved,
  page: Pick<Page, "title"> | null | undefined,
): string | undefined {
  if (unsavedPage(unsaved) === undefined || page === null) return undefined;
  return page === undefined ? "" : pageTitle(page);
}
