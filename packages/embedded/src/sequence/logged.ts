/**
 * A record's write of one field as the deployment logs it ({@link LoggedLaw}): one row of its
 * batch's log page, which is one Convex document, measured as Convex measures it
 * (`DocumentSize`). The row holds the entry (its envelope and the ops placed, none larger than the
 * edits they place but a placement's, whose items each carry their key) and the record's edits, a
 * text's insert texts left to the entry. A write whose
 * row could pass `documentBytes` on a page of its own, or that places more items than one Convex
 * array holds ({@link Items}), is refused when it is authored, on the device and in the
 * deployment's compile alike. `crates/sequence/src/logged.rs` is the same.
 */
import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import type { Edit } from "./v2/ops";
import type { Items, Logged as LoggedLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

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

/**
 * What an item of a placement takes in the entry past its value, at most: its tag, its key's
 * writer slot (a record's edits name fewer than 2^14 writers, `recordCommands` and three ids an
 * edit) and its key's clock step from the last the message spelled for the writer (a zigzag of
 * less than 2^54, eight bytes).
 */
const ITEM = 1 + 2 + 8;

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
  static row(this: void, written: number, kept: number, grown: number): number {
    return PAGE + ROW + ENTRY + written + kept + grown;
  }

  /** The bytes the entry's ops for `edit` take past the edit: a placement's items' keys. */
  static grown(this: void, edit: Edit): number {
    return Logged.items(Logged.placed(edit));
  }

  /** The list or tree items `edit` places. */
  static placed(this: void, edit: Edit): number {
    return edit.form.kind === "list" && edit.form.edit.kind === "place"
      ? edit.form.edit.values.length
      : 0;
  }

  /** What `count` items of a placement take in the entry past their values. */
  static items(this: void, count: number): number {
    return count * ITEM;
  }

  /** The bytes of `edit` a text's (`text`) row leaves to the entry: an insert's text but one. */
  static spared(this: void, text: boolean, edit: Edit): number {
    if (!text || edit.form.kind !== "text" || edit.form.edit.kind !== "insert") return 0;
    const len = encoder.encode(edit.form.edit.text).length;
    return Logged.prefix(len) + len - 1;
  }

  /**
   * Refuses `edits`, a record's write of one field of a text (`text`) or another kind, whose log
   * row could pass `documentBytes`, or which places more than `arrayItems` items: `limitExceeded`,
   * naming the bound. `changes` is their `resolvedBytes`, which the caller keeps.
   */
  static check(this: void, text: boolean, edits: readonly Edit[], changes: Uint8Array): void {
    const written = changes.length;
    let kept = written;
    let placed = 0;
    for (const edit of edits) {
      kept -= Logged.spared(text, edit);
      placed += Logged.placed(edit);
    }
    if (placed > LIMITS.arrayItems)
      throw new EmbeddedInadmissibleError("limitExceeded", {
        message: `a record's write of a field places more than ${LIMITS.arrayItems} items`,
      });
    if (Logged.row(written, kept, Logged.items(placed)) > LIMITS.documentBytes)
      throw new EmbeddedInadmissibleError("limitExceeded", {
        message: `a record's write of a field is more than ${LIMITS.documentBytes} bytes as the log keeps it`,
      });
  }
}
