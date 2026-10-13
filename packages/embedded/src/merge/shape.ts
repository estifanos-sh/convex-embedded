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
