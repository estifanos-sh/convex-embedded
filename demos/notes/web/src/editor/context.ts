import { createContext, useContext } from "react";

import type { Id } from "~convex/_generated/dataModel";

import type { Body } from "../lib/body";
import type { Kind } from "../../../lib/kinds";

/** What every part of the open editor reaches: its body, and the choices that open the file picker. */
export type Editor = {
  readonly body: Body;
  /** Whether the body takes edits: false for a viewer and on a locked device, which reads only. */
  readonly editable: boolean;
  /** Runs a slash menu choice; an image opens the picker. */
  readonly choose: (kind: Kind) => void;
  /** Opens the file picker, the files placed after `after` (the end of the body when null). */
  readonly pick: (after: Id<"blocks"> | null) => void;
  /** The element holding the list: it takes the keys while blocks are selected. */
  readonly list: { readonly current: HTMLElement | null };
};

export const EditorContext = createContext<Editor | null>(null);

export function useEditor(): Editor {
  const editor = useContext(EditorContext);
  if (editor === null) throw new Error("An editor part rendered outside its editor.");
  return editor;
}
