/**
 * The compile of a written text against its base: the common prefix and suffix trimmed, the
 * window between one delete and one insert. `crates/proto/src/diff.rs` is the same.
 */
import type { Change } from "./op";

export class Diff {
  static changes(base: string, written: string): Change[] {
    const old = Array.from(base);
    const now = Array.from(written);
    let prefix = 0;
    while (prefix < old.length && prefix < now.length && old[prefix] === now[prefix]) prefix++;
    let suffix = 0;
    while (
      suffix < old.length - prefix &&
      suffix < now.length - prefix &&
      old[old.length - 1 - suffix] === now[now.length - 1 - suffix]
    )
      suffix++;
    const changes: Change[] = [];
    const removed = old.length - prefix - suffix;
    if (removed > 0) changes.push({ kind: "delete", rank: prefix, len: removed });
    if (now.length - suffix > prefix)
      changes.push({
        kind: "insert",
        rank: prefix,
        text: now.slice(prefix, now.length - suffix).join(""),
      });
    return changes;
  }
}
