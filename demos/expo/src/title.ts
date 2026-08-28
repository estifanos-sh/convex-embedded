import type { TextFieldOptions } from "@estifanos-sh/convex-embedded/text";

import type { TextSplice } from "./types";

/**
 * `documents:write` arguments for one title splice. `title` is create-only once a row exists, so it
 * must never accompany `id`; an existing title moves only through guarded `splices`.
 */
export function titleSpliceArgs<Id extends string>(
  id: Id,
  splice: TextSplice,
  base: string,
): { id: Id; splices: (TextSplice & { base: string })[] } {
  return { id, splices: [{ ...splice, base }] };
}

/** The authoritative title `documents:write` returns, adopted as the next baseline. */
export type TitleWriteResult = { title: string };

export interface TitleFieldInputs {
  /** Live local title from the replicated query, re-read on every write so no diff uses a mirror. */
  read: () => string;
  write: (splice: TextSplice, base: string) => Promise<TitleWriteResult>;
  onWriteStart?: () => void;
}

/** Convergence-loop options for one document's `e.text()` title. */
export function titleFieldOptions(inputs: TitleFieldInputs): TextFieldOptions<TitleWriteResult> {
  return {
    read: inputs.read,
    write: async (splice, base) => {
      inputs.onWriteStart?.();
      return await inputs.write(splice, base);
    },
    extract: (result) => result.title,
  };
}
