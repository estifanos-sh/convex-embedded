/** docs/spec/sync/peers.yaml, Room */
import { compare } from "../../lib/compare";
import { Hex } from "../../lib/digest";
import type { Reader } from "../../lib/reader";
import type { Writer } from "../../lib/writer";

export type Scope =
  | { readonly kind: "account"; readonly root: Uint8Array }
  | { readonly kind: "audience"; readonly audience: string };

export function decodeScope(input: Reader): Scope {
  return input.tag(2) === 0
    ? { kind: "account", root: input.take(32).slice() }
    : { kind: "audience", audience: input.str() };
}

/** The scope a room's name names (`crates/remote/src/link/room/mod.rs`, `named`): an account
 * scope's is its root in hex, an audience's its row id, which is never 64 hex digits. */
export function decodeNamed(room: string): Scope {
  const root = /^[0-9a-f]{64}$/.test(room) ? Hex.decode(room) : undefined;
  return root === undefined ? { kind: "audience", audience: room } : { kind: "account", root };
}

export function encodeScope(out: Writer, scope: Scope): void {
  if (scope.kind === "account") {
    out.count(0);
    out.raw(scope.root.subarray(0, 32));
  } else {
    out.count(1);
    out.str(scope.audience);
  }
}

export function compareScope(a: Scope, b: Scope): number {
  if (a.kind === "account") return b.kind === "account" ? bytes(a.root, b.root) : -1;
  return b.kind === "account" ? 1 : points(a.audience, b.audience);
}

function bytes(a: Uint8Array, b: Uint8Array): number {
  for (let at = 0; at < Math.min(a.length, b.length); at++) {
    const order = compare(a[at] ?? 0, b[at] ?? 0);
    if (order !== 0) return order;
  }
  return compare(a.length, b.length);
}

function points(a: string, b: string): number {
  const left = a[Symbol.iterator]();
  const right = b[Symbol.iterator]();
  for (;;) {
    const x = left.next();
    const y = right.next();
    if (x.done === true || y.done === true)
      return compare(x.done === true ? 0 : 1, y.done === true ? 0 : 1);
    const order = compare(x.value.codePointAt(0) ?? 0, y.value.codePointAt(0) ?? 0);
    if (order !== 0) return order;
  }
}
