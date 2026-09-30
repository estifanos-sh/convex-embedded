/**
 * How a document's value is written, key by key: a plain value is replaced whole, and a nested
 * kind is the container its law diffs. A list or tree item is a map, keyed as its object is.
 */
export type Shape =
  | { readonly kind: "value" }
  | { readonly kind: "text"; readonly marks?: true }
  | { readonly kind: "count" | "set" | "cell" }
  | { readonly kind: "map"; readonly keys: Readonly<Record<string, Shape>> }
  | {
      readonly kind: "list";
      readonly item: Extract<Shape, { kind: "map" }> | Extract<Shape, { kind: "value" }>;
    }
  | { readonly kind: "tree"; readonly item: Extract<Shape, { kind: "map" }> };

/** A document shape as its metadata carries it, or `undefined` when it holds none. */
export function decodeShape(value: unknown): Extract<Shape, { kind: "map" }> | undefined {
  if (typeof value !== "object" || value === null || !("kind" in value) || !("keys" in value))
    return undefined;
  const { kind, keys } = value;
  if (kind !== "map" || typeof keys !== "object" || keys === null) return undefined;
  // Written by `mapOf` and carried as plain JSON: a map whose keys are shapes.
  return { kind, keys: keys as Readonly<Record<string, Shape>> };
}

/** Whether a shape declares a rich text anywhere in it. */
export function rich(shape: unknown): boolean {
  const pending: unknown[] = [shape];
  for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
    if (typeof next !== "object" || next === null) continue;
    if ("marks" in next && next.marks === true) return true;
    if ("item" in next) pending.push(next.item);
    if ("keys" in next && typeof next.keys === "object" && next.keys !== null)
      pending.push(...Object.values(next.keys));
  }
  return false;
}
