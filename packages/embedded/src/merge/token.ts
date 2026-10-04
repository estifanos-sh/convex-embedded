import { base64 } from "../lib/base64";
import { compareBytes, concat } from "./identity";

/** What an identity token names, as `crates/merge/src/token.rs` tags it. */
export type TokenKind = "operation" | "container" | "element" | "node" | "position";

const TAGS: readonly TokenKind[] = ["operation", "container", "element", "node", "position"];
const IDENTITY_BYTES = 67;
const GROUP_BYTES = 68;
const GROUP_MAGIC = new TextEncoder().encode("CCGI");

/** One field and epoch a token is scoped to. */
export interface Scope {
  readonly lineage: Uint8Array;
  readonly epoch: bigint;
}

/** A decoded identity token: its kind, its scope, and the operation it names. */
export interface Named {
  readonly kind: TokenKind;
  readonly scope: Scope;
  readonly raw: Uint8Array;
}

const epochBytes = (epoch: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, epoch, false);
  return out;
};

const key = (prefix: string, bytes: Uint8Array): string =>
  `${prefix}_${base64(bytes).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "")}`;

/**
 * The identity and group tokens a field's reads and edits hand out, spelled exactly as the device
 * engine spells them (`crates/merge/src/token.rs`): opaque bytes naming one operation or group in
 * one field and epoch, and the key that addresses them.
 */
export class Token {
  /** The token naming the operation `raw` of `kind`, in `scope`. */
  static identity(
    kind: TokenKind,
    scope: Scope,
    raw: Uint8Array,
  ): { readonly bytes: ArrayBuffer; readonly key: string } {
    const bytes = concat(
      Uint8Array.of(TAGS.indexOf(kind) + 1),
      scope.lineage,
      epochBytes(scope.epoch),
      raw,
    );
    return Object.freeze({ bytes: bytes.slice().buffer, key: key("ci", bytes) });
  }

  /** The token naming the group `raw` in `scope`. */
  static group(
    scope: Scope,
    raw: Uint8Array,
  ): { readonly bytes: ArrayBuffer; readonly key: string } {
    const bytes = concat(GROUP_MAGIC, scope.lineage, epochBytes(scope.epoch), raw);
    return Object.freeze({ bytes: bytes.slice().buffer, key: key("cg", bytes) });
  }

  /** The scalar `offset` of the write an operation token names, as a read spells its id. */
  static scalar(
    operation: { readonly bytes: ArrayBuffer; readonly key: string },
    offset: number,
  ): { readonly bytes: ArrayBuffer; readonly key: string } {
    const bytes = concat(
      new Uint8Array(operation.bytes),
      Uint8Array.of(offset >> 8, offset & 0xff),
    );
    return Object.freeze({ bytes: bytes.slice().buffer, key: key("cs", bytes) });
  }

  /** What an identity token names, or `undefined` when its bytes or key are not one. */
  static decode(token: { readonly bytes: ArrayBuffer; readonly key: string }): Named | undefined {
    const bytes = new Uint8Array(token.bytes);
    const kind = TAGS[(bytes[0] ?? 0) - 1];
    if (bytes.length !== IDENTITY_BYTES || kind === undefined || key("ci", bytes) !== token.key)
      return undefined;
    return {
      kind,
      scope: {
        lineage: bytes.slice(1, 33),
        epoch: new DataView(bytes.buffer, bytes.byteOffset).getBigUint64(33, false),
      },
      raw: bytes.slice(41),
    };
  }

  /** The group a group token names, or `undefined` when its bytes or key are not one. */
  static decodeGroup(token: {
    readonly bytes: ArrayBuffer;
    readonly key: string;
  }): { readonly scope: Scope; readonly raw: Uint8Array } | undefined {
    const bytes = new Uint8Array(token.bytes);
    if (
      bytes.length !== GROUP_BYTES ||
      compareBytes(bytes.slice(0, 4), GROUP_MAGIC) !== 0 ||
      key("cg", bytes) !== token.key
    )
      return undefined;
    return {
      scope: {
        lineage: bytes.slice(4, 36),
        epoch: new DataView(bytes.buffer, bytes.byteOffset).getBigUint64(36, false),
      },
      raw: bytes.slice(44),
    };
  }
}
