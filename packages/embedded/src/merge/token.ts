import { base64 } from "../lib/base64";
import { concat } from "./identity";

/** What an identity token names, as `crates/merge/src/token.rs` tags it. */
export type TokenKind = "operation" | "container" | "element" | "node" | "position";

const TAGS: readonly TokenKind[] = ["operation", "container", "element", "node", "position"];
const IDENTITY_BYTES = 59;

/** The one field a token is scoped to. */
export interface Scope {
  readonly lineage: Uint8Array;
}

/** A decoded identity token: its kind, its scope, and the operation it names. */
export interface Named {
  readonly kind: TokenKind;
  readonly scope: Scope;
  readonly raw: Uint8Array;
}

const key = (prefix: string, bytes: Uint8Array): string =>
  `${prefix}_${base64(bytes).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "")}`;

/**
 * The identity and group tokens a field's reads and edits hand out, spelled exactly as the device
 * engine spells them (`crates/merge/src/token.rs`): opaque bytes naming one operation or group in
 * one field, and the key that addresses them.
 */
export class Token {
  /** The token naming the operation `raw` of `kind`, in `scope`. */
  static identity(
    kind: TokenKind,
    scope: Scope,
    raw: Uint8Array,
  ): { readonly bytes: ArrayBuffer; readonly key: string } {
    const bytes = concat(Uint8Array.of(TAGS.indexOf(kind) + 1), scope.lineage, raw);
    return Object.freeze({ bytes: bytes.buffer, key: key("ci", bytes) });
  }

  /** What an identity token names, or `undefined` when its bytes or key are not one. */
  static decode(token: { readonly bytes: ArrayBuffer; readonly key: string }): Named | undefined {
    const bytes = new Uint8Array(token.bytes);
    const kind = TAGS[(bytes[0] ?? 0) - 1];
    if (bytes.length !== IDENTITY_BYTES || kind === undefined || key("ci", bytes) !== token.key)
      return undefined;
    return {
      kind,
      scope: { lineage: bytes.slice(1, 33) },
      raw: bytes.slice(33),
    };
  }
}
