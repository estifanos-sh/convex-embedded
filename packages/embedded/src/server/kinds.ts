import type { MergeField } from "../schema/define";
import type { Shape } from "../schema/shape";
import type { Kind } from "../sequence/schema";

export class Kinds {
  static encode(this: void, definition: MergeField): Kind {
    switch (definition.kind) {
      case "text":
      case "rich":
        return { kind: definition.kind };
      case "count":
        return { kind: "count" };
      case "set":
        return { kind: "set" };
      case "object":
      case "list":
      case "tree":
        return Kinds.#shape(definition.shape);
    }
  }

  static #shape(shape: Shape): Kind {
    switch (shape.kind) {
      case "value":
        return { kind: "value" };
      case "text":
      case "rich":
      case "count":
      case "set":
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
