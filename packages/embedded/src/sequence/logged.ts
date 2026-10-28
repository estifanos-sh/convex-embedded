/**
 * A record's write of one field as the deployment logs it ({@link LoggedLaw}): one row of its
 * batch's log page, which is one Convex document, measured as Convex measures it
 * (`DocumentSize`). The row holds the entry (its envelope and the ops placed, none larger than the
 * edits they place) and the record's edits, a text's insert texts left to the entry. A write whose
 * row could pass `documentBytes` on a page of its own is refused when it is authored, on the
 * device and in the deployment's compile alike. `crates/sequence/src/logged.rs` is the same.
 */
import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import type { Edit } from "./v2/ops";
import type { Logged as LoggedLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** A key and its terminator, as a document holds it. */
const key = (name: string): number => name.length + 1;
const NUMBER = 9;
const OBJECT = 2;
const bytes = (len: number): number => 2 + len;
/** A writer's bytes. */
const WRITER = 17;
/** A field's lineage name: 32 bytes in hex. */
const FIELD = 64;

/**
 * A log page holding no rows: `field`, `first`, `last`, `rows`, its `_id` (the longest a hosted
 * id takes) and `_creationTime`.
 */
const PAGE =
  OBJECT +
  key("field") +
  bytes(FIELD) +
  key("first") +
  NUMBER +
  key("last") +
  NUMBER +
  key("rows") +
  OBJECT +
  4 +
  2 +
  LIMITS.longestId +
  14 +
  NUMBER;

/** A row with every key a record's row takes, its `changes` and `entry` empty. */
const ROW =
  OBJECT +
  key("seq") +
  NUMBER +
  key("base") +
  NUMBER +
  key("writer") +
  bytes(WRITER) +
  key("counter") +
  NUMBER +
  key("head") +
  OBJECT +
  key("writer") +
  bytes(WRITER) +
  key("counter") +
  NUMBER +
  key("changes") +
  bytes(0) +
  key("pin") +
  NUMBER +
  key("clock") +
  NUMBER +
  key("entry") +
  bytes(0);

/**
 * An entry's envelope: seq, writer, counter, a Head's record, its root, and its count of old-form
 * ops; its ops' count and bytes are the edits'.
 */
const ENTRY = 8 + WRITER + 8 + (1 + WRITER + 8) + (1 + 32) + 1;

const encoder = new TextEncoder();

export class Logged {
  /** The bytes a length prefix of `len` takes. */
  static prefix(this: void, len: number): number {
    let out = 1;
    for (let rest = Math.floor(len / 128); rest > 0; rest = Math.floor(rest / 128)) out += 1;
    return out;
  }

  /**
   * What the log row of a record's write of one field takes, on a page of its own: `written`, its
   * edits' bytes, and `kept`, those bytes but what the entry alone holds.
   */
  static row(this: void, written: number, kept: number): number {
    return PAGE + ROW + ENTRY + written + kept;
  }

  /** The bytes of `edit` a text's (`text`) row leaves to the entry: an insert's text but one. */
  static spared(this: void, text: boolean, edit: Edit): number {
    if (!text || edit.form.kind !== "text" || edit.form.edit.kind !== "insert") return 0;
    const len = encoder.encode(edit.form.edit.text).length;
    return Logged.prefix(len) + len - 1;
  }

  /**
   * Refuses `edits`, a record's write of one field of a text (`text`) or another kind, whose log
   * row could pass `documentBytes`: `limitExceeded`, naming the bound. `changes` is their
   * `resolvedBytes`, which the caller keeps.
   */
  static check(this: void, text: boolean, edits: readonly Edit[], changes: Uint8Array): void {
    const written = changes.length;
    let kept = written;
    for (const edit of edits) kept -= Logged.spared(text, edit);
    if (Logged.row(written, kept) > LIMITS.documentBytes)
      throw new EmbeddedInadmissibleError("limitExceeded", {
        message: `a record's write of a field is more than ${LIMITS.documentBytes} bytes as the log keeps it`,
      });
  }
}
