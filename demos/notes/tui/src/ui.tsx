import { TextAttributes } from "@opentui/core";
import type { PaginationStatus } from "convex/react";
import { Component, useSyncExternalStore, type ReactNode } from "react";

import { detail } from "../../lib/failure.ts";
import { PAGE } from "../../lib/workspace.ts";
import type { Signal } from "../../lib/signal.ts";
import { failures } from "./lib/client.ts";

/**
 * The palette: the terminal's own foreground for text, its dim for everything secondary, and one
 * accent for what has focus. Nothing paints a background but a selection.
 */
export const tone = {
  accent: "#6cb6ff",
  muted: "#7d8590",
  faint: "#3d444d",
  refused: "#f47067",
  live: "#57ab5a",
  away: "#c69026",
} as const;

export const DIM = TextAttributes.DIM;
export const BOLD = TextAttributes.BOLD;
export const INVERSE = TextAttributes.INVERSE;

/**
 * The loaded row `by` rows from `at` in a paginated list a key moves through, clamped to the rows
 * loaded, asking the list's next page once `by` reaches past them.
 */
export function stepped<T>(
  list: { results: T[]; status: PaginationStatus; loadMore: (numItems: number) => void },
  at: number,
  by: number,
): T | undefined {
  const rows = list.results;
  if (at + by >= rows.length && list.status === "CanLoadMore") list.loadMore(PAGE);
  return rows[Math.max(0, Math.min(rows.length - 1, at + by))];
}

/** A thrown value as one line: the app's sentence for its code, else the typed code itself. */
export function said(error: unknown): string {
  return detail(failures.decode(error));
}

type BoundaryState =
  | { readonly kind: "fine" }
  | { readonly kind: "failed"; readonly error: unknown };

/**
 * What a query's hook threw, shown in place of what it would have rendered, as Convex's hooks
 * throw into the nearest boundary.
 */
export class Boundary extends Component<
  { children: ReactNode; fallback: (error: unknown) => ReactNode },
  BoundaryState
> {
  override state: BoundaryState = { kind: "fine" };

  static getDerivedStateFromError(error: unknown): BoundaryState {
    return { kind: "failed", error };
  }

  override render(): ReactNode {
    return this.state.kind === "failed"
      ? this.props.fallback(this.state.error)
      : this.props.children;
  }
}

/** One key and what it does, as the hint line reads it. */
export type Hint = readonly [key: string, does: string];

/** The bottom line's keys, each key bright and its verb dim. */
export function Hints(props: { hints: readonly Hint[] }): ReactNode {
  return (
    <text>
      {props.hints.map(([key, does], at) => (
        <span key={key}>
          {at === 0 ? "" : "  "}
          <span fg={tone.accent}>{key}</span>
          <span fg={tone.muted}> {does}</span>
        </span>
      ))}
    </text>
  );
}

/** A dim line, for loading and empty states. */
export function Quiet(props: { children: ReactNode }): ReactNode {
  return <text fg={tone.muted}>{props.children}</text>;
}

/**
 * What follows a paginated list: a line the cursor moves past to read the next page, and the
 * indicator while it loads.
 */
export function Further(props: { status: PaginationStatus }): ReactNode {
  if (props.status === "CanLoadMore") return <Quiet> ↓ more</Quiet>;
  if (props.status === "LoadingMore") return <Quiet> …</Quiet>;
  return null;
}

/** One line of a list: the focused pane's current row inverse, another pane's current row accented. */
export function Row(props: {
  text: string;
  muted?: boolean;
  glyph?: string;
  current: boolean;
  focused: boolean;
}): ReactNode {
  const { current, focused } = props;
  return (
    <text
      truncate
      wrapMode="none"
      attributes={current && focused ? INVERSE : 0}
      fg={current ? (focused ? undefined : tone.accent) : props.muted ? tone.muted : undefined}
    >
      {" "}
      {props.glyph === undefined ? "" : <span fg={tone.muted}>{props.glyph} </span>}
      {props.text}{" "}
    </text>
  );
}

/** A signal's value, rendering again when it changes. */
export function useSignal<T>(signal: Signal<T>): T {
  return useSyncExternalStore(signal.subscribe, signal.get);
}
