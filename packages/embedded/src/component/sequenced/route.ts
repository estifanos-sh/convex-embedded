import type { Path } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import type { Op } from "../../sequence/fold/row";
import type { Containers, Removed } from "../../../../../docs/spec/fields/log.yaml";
import type { Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

/** {@link Containers} */
export type Route =
  | { readonly kind: "text"; readonly path: Path; readonly rich: boolean }
  | { readonly kind: "map" | "set" | "count" | "cell"; readonly path: Path }
  | { readonly kind: "list"; readonly path: Path; readonly at: Kind };

/** {@link Removed} */
export const PRESENCE_SLOT = pathSlot(Schema.presence);

export function pathSlot(path: Path): string {
  return JSON.stringify(path.flatMap((step) => ("key" in step ? [step.key] : [])));
}

export function declaredKind(kind: Kind, path: Path, key: string): Kind | undefined {
  let at: Kind | undefined = kind;
  for (const step of path)
    at = at !== undefined && "key" in step ? Schema.field(at, step.key) : undefined;
  return at === undefined ? undefined : Schema.field(at, key);
}

/** {@link Unwritten} */
export function reachedSlots(kind: Kind, op: Op): string[] {
  if (Schema.present(op.path)) return [];
  const keys: string[] = [];
  let at: Kind | undefined = kind;
  for (const step of op.path) {
    if (at === undefined || at.kind !== "map" || !("key" in step)) return prefixSlots(keys);
    keys.push(step.key);
    at = Schema.field(at, step.key);
  }
  if (
    op.form.kind === "assign" &&
    at?.kind === "map" &&
    Schema.field(at, op.form.key) !== undefined
  )
    keys.push(op.form.key);
  return prefixSlots(keys);
}

export function textRoute(kind: Kind, slot: string): Route | undefined {
  const path = slotKeys(slot).map((key) => ({ key }));
  let at: Kind | undefined = kind;
  for (const { key } of path) at = at === undefined ? undefined : Schema.field(at, key);
  if (at?.kind !== "text" && at?.kind !== "rich") return undefined;
  return { kind: "text", path, rich: at.kind === "rich" };
}

export function slotKeys(slot: string): string[] {
  const keys: unknown = JSON.parse(slot);
  return Array.isArray(keys) ? keys.filter((key) => typeof key === "string") : [];
}

function prefixSlots(keys: readonly string[]): string[] {
  return keys.map((_, depth) => JSON.stringify(keys.slice(0, depth + 1)));
}

export function routeOf(kind: Kind, op: Op): Route | undefined {
  if (Schema.present(op.path)) return { kind: "cell", path: op.path };
  let at: Kind | undefined = kind;
  for (const [depth, step] of op.path.entries()) {
    if (at === undefined) return undefined;
    if (at.kind === "list" || at.kind === "tree")
      return { kind: "list", path: op.path.slice(0, depth), at };
    at = "key" in step ? Schema.field(at, step.key) : Schema.item(at);
  }
  switch (at?.kind) {
    case "text":
      return { kind: "text", path: op.path, rich: false };
    case "rich":
      return { kind: "text", path: op.path, rich: true };
    case "list":
    case "tree":
      return { kind: "list", path: op.path, at };
    case "map":
    case "set":
    case "count":
    case "cell":
      return { kind: at.kind, path: op.path };
    default:
      return undefined;
  }
}
