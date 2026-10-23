import type { JSONValue } from "convex/values";

import { Value } from "../client/value";
import { base64url, unbase64url } from "./base64";
import { EmbeddedInvalidArgumentError } from "./error";
import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";

/** What a cursor pages: a kind of read, so a cursor of one kind never names a place in another. */
export type CursorKind = "query" | "revisions" | "devtools";

/** One value of a cursor's position: a field of the order its read walks, `undefined` when missing. */
export interface CursorEntry {
  readonly field: string;
  readonly value: unknown;
}

/**
 * A paged read's position, scoped to the read it continues: a place in its order, or its end,
 * which a done page answers and which may name the page it pinned at (`pin`). Every cursor of the
 * package is one, written one way (base64url of a JSON record), and read back only for the scope
 * that minted it: a cursor of another read is refused as Convex refuses one of another query.
 * Nothing seals it: a cursor positions a read its handler already authorizes, so a forged one
 * discloses nothing that read would not.
 */
export class Cursor {
  private constructor(
    readonly scope: string,
    readonly position: readonly CursorEntry[] | undefined,
    readonly pin: string | undefined,
  ) {}

  /** The scope of a read of `kind` described by `read`, as every cursor of that read carries it. */
  static scope(kind: CursorKind, read: string): string {
    return Hex.encode(new Hasher(Domain.CURSOR_SCOPE).text(kind).text(read).finish()).slice(0, 32);
  }

  static at(scope: string, position: readonly CursorEntry[]): Cursor {
    return new Cursor(scope, position, undefined);
  }

  /** The end of the read's range; `pin` names the page whose end it stands at, until it pins. */
  static end(scope: string, pin?: string): Cursor {
    return new Cursor(scope, undefined, pin);
  }

  get end(): boolean {
    return this.position === undefined;
  }

  /** The position's values in order, `undefined` at the end. */
  get key(): unknown[] | undefined {
    return this.position?.map(({ value }) => value);
  }

  encode(): string {
    const body: Record<string, JSONValue> = { s: this.scope };
    if (this.position !== undefined)
      body.k = this.position.map(({ field, value }) =>
        value === undefined ? [field] : [field, Value.convexJson(Value.check(value))],
      );
    if (this.pin !== undefined) body.p = this.pin;
    return base64url(JSON.stringify(body));
  }

  /** The cursor `value` spells, or `undefined` for anything that is not one. */
  static decode(value: unknown): Cursor | undefined {
    if (typeof value !== "string") return undefined;
    try {
      const body = Value.parse(unbase64url(value));
      if (body === null || typeof body !== "object" || Array.isArray(body)) return undefined;
      if (typeof body.s !== "string") return undefined;
      const { s: scope, k: entries, p: pin } = body;
      if (pin !== undefined && typeof pin !== "string") return undefined;
      if (entries === undefined) return new Cursor(scope, undefined, pin);
      if (!Array.isArray(entries) || pin !== undefined) return undefined;
      const position: CursorEntry[] = [];
      for (const entry of entries) {
        if (!Array.isArray(entry) || entry.length > 2) return undefined;
        const [field, json] = entry;
        if (typeof field !== "string") return undefined;
        position.push({ field, value: json === undefined ? undefined : Value.convex(json) });
      }
      return new Cursor(scope, position, undefined);
    } catch {
      return undefined;
    }
  }

  /**
   * The cursor a request for a read of `scope` carries: one that is not a cursor, or that another
   * read minted, is refused with Convex's own text.
   */
  static read(text: string | null | undefined, scope: string): Cursor | undefined {
    if (text === null || text === undefined) return undefined;
    const cursor = Cursor.decode(text);
    if (cursor === undefined)
      throw new EmbeddedInvalidArgumentError(`invalid pagination cursor: ${text}`, true);
    if (cursor.scope !== scope)
      throw new EmbeddedInvalidArgumentError(
        "Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
        true,
      );
    return cursor;
  }

  /**
   * Whether this and `other` stand at one place: the end of one read, or one row at the same
   * values, ignoring the field `ignored` (a creation time either may have read the row at).
   */
  same(other: Cursor, ignored?: string): boolean {
    if (this.scope !== other.scope) return false;
    const [a, b] = [this.position, other.position];
    if (a === undefined || b === undefined) return a === b && this.pin === other.pin;
    return (
      a.length === b.length &&
      a.every(
        ({ field, value }, index) =>
          field === b[index]?.field &&
          (field === ignored || Value.compare(value, b[index]?.value) === 0),
      )
    );
  }
}
