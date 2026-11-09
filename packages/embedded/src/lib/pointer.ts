import { record } from "./record";

/** A property the tree itself holds: a pointer segment never reaches a prototype. */
const own = (value: unknown, part: string): unknown => {
  const fields = record(value);
  return fields !== undefined && Object.hasOwn(fields, part) ? fields[part] : undefined;
};

/** RFC 6901 JSON pointers over a value tree. */
export class Pointer {
  /** The tree with `value` at `pointer`; the root pointer is the value itself. */
  static write(root: unknown, pointer: string, value: unknown): unknown {
    if (pointer === "") return value;
    const parts = Pointer.parts(pointer);
    const last = parts.pop();
    if (last === undefined) return root;
    let parent = root;
    for (const part of parts) {
      parent = Array.isArray(parent) ? parent[Number(part)] : own(parent, part);
    }
    if (Array.isArray(parent)) parent[Number(last)] = value;
    else {
      const target = record(parent);
      if (target !== undefined) {
        Object.defineProperty(target, last, {
          value,
          writable: true,
          enumerable: true,
          configurable: true,
        });
      }
    }
    return root;
  }

  static read(root: unknown, pointer: string): unknown {
    let held = root;
    for (const part of Pointer.parts(pointer))
      held = Array.isArray(held) ? held[Number(part)] : own(held, part);
    return held;
  }

  /** The pointer's segments, unescaped. */
  static parts(pointer: string): string[] {
    if (pointer === "") return [];
    return pointer
      .slice(1)
      .split("/")
      .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
  }
}
