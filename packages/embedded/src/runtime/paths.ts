import type { MergeFieldDef } from "../storage/types";

/**
 * A table's collaborative fields compiled into a trie of their dotted paths, once per schema: a
 * walk over a row's keys finds each key's node in one lookup, never by splitting and filtering
 * every path at every key.
 */
export class Paths {
  private readonly children = new Map<string, Paths>();
  /** The field at exactly this path, when one is. */
  field: MergeFieldDef | undefined;
  /** The first field at or below this path. */
  first: MergeFieldDef | undefined;

  static compile(fields: readonly MergeFieldDef[] | undefined): Paths {
    const root = new Paths();
    for (const field of fields ?? []) {
      let node = root;
      for (const part of field.field.split(".")) {
        let next = node.children.get(part);
        if (next === undefined) node.children.set(part, (next = new Paths()));
        next.first ??= field;
        node = next;
      }
      node.field ??= field;
    }
    return root;
  }

  /** The node of `key` beneath this one. */
  child(key: string): Paths | undefined {
    return this.children.get(key);
  }
}
