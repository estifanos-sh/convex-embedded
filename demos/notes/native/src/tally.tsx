import type { ReactNode } from "react";

import { Empty, Loading } from "./ui";

/**
 * What a screen of one region per space shows so far, carried from each region to the next:
 * `shown` once one has rows, `asked` while one has not answered, `empty` once each answered with
 * none.
 */
export type Tally = { kind: "empty" } | { kind: "asked" } | { kind: "shown" };

export const none: Tally = { kind: "empty" };

/** `before` with one more region's answer: its row count, or `undefined` while it is asked. */
export function counted(before: Tally, rows: number | undefined): Tally {
  if (before.kind === "shown" || (rows !== undefined && rows > 0)) return { kind: "shown" };
  return rows === undefined ? { kind: "asked" } : before;
}

/**
 * What stands after the last region: a spinner while one is asked, then `more` while the caller has
 * spaces still to list, and `empty` only once every space answered with none.
 */
export function Told({
  tally,
  more,
  empty,
}: {
  tally: Tally;
  more: ReactNode;
  empty: { title: string; body?: string };
}) {
  if (tally.kind === "asked") return <Loading />;
  if (more !== null) return more;
  if (tally.kind === "empty") return <Empty body={empty.body} title={empty.title} />;
  return null;
}
