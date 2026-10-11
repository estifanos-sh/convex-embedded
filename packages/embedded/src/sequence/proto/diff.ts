/**
 * The compile of a written text against its base: the common prefix and suffix trimmed, the
 * window between one delete and one insert. `crates/proto/src/diff.rs` is the same. It compares
 * UTF-16 units and steps back off a split surrogate pair, so it allocates only the window.
 */
import { advance, scalars } from "./delta";
import type { Change } from "./op";

const HIGH = 0xd800;
const LOW = 0xdc00;

export class Diff {
  static changes(base: string, written: string): Change[] {
    let prefix = 0;
    while (
      prefix < base.length &&
      prefix < written.length &&
      base.charCodeAt(prefix) === written.charCodeAt(prefix)
    )
      prefix++;
    if (prefix > 0) {
      const code = base.charCodeAt(prefix - 1);
      if (code >= HIGH && code < LOW) prefix--;
    }
    let suffix = 0;
    while (
      suffix < base.length - prefix &&
      suffix < written.length - prefix &&
      base.charCodeAt(base.length - 1 - suffix) === written.charCodeAt(written.length - 1 - suffix)
    )
      suffix++;
    if (suffix > 0) {
      const code = base.charCodeAt(base.length - suffix);
      if (code >= LOW && code <= 0xdfff) suffix--;
    }
    const rank = scalars(base, 0, prefix);
    const removed = scalars(base, prefix, base.length - suffix);
    const changes: Change[] = [];
    if (removed > 0) changes.push({ kind: "delete", rank, len: removed });
    if (written.length - suffix > prefix)
      changes.push({ kind: "insert", rank, text: written.slice(prefix, written.length - suffix) });
    return changes;
  }

  /** The text `changes`' deletes take from `base`, in order, each against the state before it. */
  static removed(base: string, changes: readonly Change[]): string {
    let text = base;
    let removed = "";
    for (const change of changes) {
      const from = advance(text, 0, change.rank);
      if (change.kind === "delete") {
        const to = advance(text, from, change.len);
        removed += text.slice(from, to);
        text = text.slice(0, from) + text.slice(to);
      } else text = text.slice(0, from) + change.text + text.slice(from);
    }
    return removed;
  }
}
