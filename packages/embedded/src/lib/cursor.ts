import type { JSONValue } from "convex/values";

import { Value } from "../client/value";
import { base64url, unbase64url } from "./base64";
import { EmbeddedInvalidArgumentError } from "./error";
import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import type { Provisional, Scoped } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Scoped} */
export type CursorKind = "query" | "revisions" | "devtools";

/** {@link Scoped} */
export interface CursorEntry {
  readonly field: string;
  readonly value: unknown;
}

/** {@link Scoped} */
export class Cursor {
  private constructor(
    readonly scope: string,
    readonly position: readonly CursorEntry[] | undefined,
    readonly pin: string | undefined,
  ) {}

  /** {@link Scoped} */
  static scope(kind: CursorKind, read: string): string {
    return Hex.encode(new Hasher(Domain.CURSOR_SCOPE).text(kind).text(read).finish()).slice(0, 32);
  }

  static at(scope: string, position: readonly CursorEntry[]): Cursor {
    return new Cursor(scope, position, undefined);
  }

  /** {@link Provisional} */
  static end(scope: string, pin?: string): Cursor {
    return new Cursor(scope, undefined, pin);
  }

  get end(): boolean {
    return this.position === undefined;
  }

  /** {@link Scoped} */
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

  /** {@link Scoped} */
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

  /** {@link Scoped} */
  static read(
    text: string | null | undefined,
    scopes: readonly (string | undefined)[],
  ): Cursor | undefined {
    if (text === null || text === undefined) return undefined;
    const cursor = Cursor.decode(text);
    if (cursor === undefined)
      throw new EmbeddedInvalidArgumentError("Failed to parse cursor", true);
    if (!scopes.includes(cursor.scope))
      throw new EmbeddedInvalidArgumentError(
        "InvalidCursor: Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
        true,
      );
    return cursor;
  }
}
