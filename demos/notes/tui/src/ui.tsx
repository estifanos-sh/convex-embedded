import { EmbeddedError } from "@estifanos-sh/convex-embedded/bun";
import { TextAttributes } from "@opentui/core";
import { ConvexError } from "convex/values";
import { Component, type ReactNode } from "react";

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

/** The demo's own refusal codes, as a line of the status bar says them. */
const SAID: Readonly<Record<string, string>> = {
  EMBEDDED_UNHELD: "Not on this device yet. Try again online.",
  EMBEDDED_INVALID_ARGUMENT: "That code or link isn't valid.",
  EMBEDDED_OFFLINE: "Needs the internet.",
  NOT_FOUND: "It's gone.",
  FORBIDDEN: "Your role can't do that.",
  LOCKED: "The page is locked.",
  ALREADY_MEMBER: "Already a member.",
  INVALID_NAME: "Give it a name.",
  INVALID_TOKEN: "That link isn't valid.",
  LAST_OWNER: "A space keeps one owner.",
  SEALED: "Sealed spaces need this device added (d).",
  MOVED: "Someone moved that block.",
};

/** A thrown value as one line: the demo's copy for a code it names, else the typed code itself. */
export function said(error: unknown): string {
  const code = decodeCode(error);
  if (code !== undefined) return SAID[code] ?? code;
  if (error instanceof ConvexError && typeof error.data === "string") return error.data;
  return "That didn't work.";
}

/** The typed code a refusal carries: an `EmbeddedError`'s, or a handler's `ConvexError` `{ code }`. */
export function decodeCode(error: unknown): string | undefined {
  if (error instanceof EmbeddedError) return error.code;
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    if (typeof data !== "object" || data === null) return undefined;
    const code: unknown = Reflect.get(data, "code");
    return typeof code === "string" ? code : undefined;
  }
  return undefined;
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
