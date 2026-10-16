/**
 * An editing trace in `josephg/editing-traces`' sequential format, flattened to its patches: each
 * `[index, remove, insert]` splices the text as `Array.prototype.splice` would, indexes counting
 * code points.
 */
export type Patch = readonly [index: number, remove: number, insert: string];

export interface Trace {
  readonly name: string;
  readonly patches: readonly Patch[];
  readonly end: string;
  /** Whether its transactions stand on concurrent branches, which no engine here races. */
  readonly concurrent: boolean;
}

/** One engine's measurements on one trace; the native race writes the same row. */
export interface Row {
  readonly engine: string;
  readonly trace: string;
  readonly host: string;
  readonly patches: number;
  /** The characters of the text the engine reached. */
  readonly chars: number;
  /** Replaying every patch as its own transaction. */
  readonly applyMs: number;
  /** Replaying again, encoding each transaction's update. */
  readonly updateMs: number;
  readonly updateBytes: number;
  /** What the page's agent cluster grew by while the document was held, where Chromium measures. */
  readonly residentBytes: number | null;
  readonly saveMs: number;
  readonly saveBytes: number;
  readonly loadMs: number;
}

/** A trace as the page reads it from the tool's cache, or `undefined` for any other shape. */
export function decodeTrace(name: string, text: string): Trace | undefined {
  const loaded: unknown = JSON.parse(text);
  if (typeof loaded !== "object" || loaded === null) return undefined;
  const { txns, endContent } = loaded as { txns?: unknown; endContent?: unknown };
  if (!Array.isArray(txns) || typeof endContent !== "string") return undefined;
  const patches: Patch[] = [];
  for (const txn of txns as { patches?: unknown }[]) {
    if (!Array.isArray(txn.patches)) return undefined;
    for (const patch of txn.patches as unknown[]) {
      if (!Array.isArray(patch)) return undefined;
      const [index, remove, insert] = patch as unknown[];
      if (typeof index !== "number" || typeof remove !== "number" || typeof insert !== "string")
        return undefined;
      patches.push([index, remove, insert]);
    }
  }
  const concurrent = (loaded as { kind?: unknown }).kind === "concurrent";
  return { name, patches, end: endContent, concurrent };
}
