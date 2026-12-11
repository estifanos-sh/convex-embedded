import { createContext, useContext } from "react";

import type { Doc, Id } from "~convex/_generated/dataModel";

/** A short notice at the screen's edge, with its one action where there is one. */
export type Toast = {
  readonly text: string;
  readonly tone: "plain" | "refused";
  /** An unsaid refusal's typed code, in small type under its line. */
  readonly detail?: string;
  readonly action?: { readonly label: string; readonly run: () => void };
};

/** What the side panel beside a page shows. */
export type Inspector = "history" | "comments" | null;

/** The screen-level actions every region reaches: dialogs, panels and the sidebar. */
export type Shell = {
  /** Who is signed in: their principal and username. */
  readonly me: Pick<Doc<"people">, "user" | "name">;
  readonly compact: boolean;
  readonly sidebar: boolean;
  readonly toggleSidebar: () => void;
  readonly search: () => void;
  readonly share: (space: Id<"spaces">) => void;
  readonly newSpace: () => void;
  readonly scanJoin: () => void;
  readonly inspector: Inspector;
  readonly inspect: (inspector: Inspector) => void;
  /** A failure no region owns, shown as a toast. */
  readonly report: (error: unknown) => void;
  readonly toast: (toast: Toast) => void;
};

export const ShellContext = createContext<Shell | null>(null);

export function useShell(): Shell {
  const shell = useContext(ShellContext);
  if (shell === null) throw new Error("A region rendered outside the shell.");
  return shell;
}
