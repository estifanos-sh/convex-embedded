import type { MergeField } from "../schema/define";
import { decodeShape, type Shape } from "../schema/shape";
import type { Kind } from "../sequence/schema";

/**
 * A collaborative field's kind as the sequenced engine reads it (`sequence/schema.ts`), from what
 * its schema declares: a text, a rich text, a count, a set, or a document whose shape names the
 * nested kinds of its keys, each list or tree item a map of its own (a list of plain values when
 * its items are plain). `crates/storage` derives the same from the schema the device holds.
 */
export class Kinds {
  static of(this: void, definition: MergeField): Kind {
    switch (definition.kind) {
      case "text":
        return definition.marks === true ? { kind: "rich" } : { kind: "text" };
      case "count":
        return { kind: "count" };
      case "set":
        return { kind: "set" };
      case "doc": {
        const shape = decodeShape(definition.shape);
        return shape === undefined ? { kind: "map", fields: [] } : Kinds.#shape(shape);
      }
    }
  }

  static #shape(shape: Shape): Kind {
    switch (shape.kind) {
      case "value":
        return { kind: "value" };
      case "text":
        return shape.marks === true ? { kind: "rich" } : { kind: "text" };
      case "count":
      case "set":
      case "cell":
        return { kind: shape.kind };
      case "map":
        return {
          kind: "map",
          fields: Object.keys(shape.keys)
            .sort()
            .flatMap((key): [string, Kind][] => {
              const nested = shape.keys[key];
              return nested === undefined || nested.kind === "value"
                ? []
                : [[key, Kinds.#shape(nested)]];
            }),
        };
      case "list":
        return { kind: "list", item: Kinds.#shape(shape.item) };
      case "tree":
        return { kind: "tree", item: Kinds.#shape(shape.item) };
    }
  }
}
