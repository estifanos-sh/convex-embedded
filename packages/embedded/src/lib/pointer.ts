import { record } from "./record";

/** A property the tree itself holds: a pointer segment never reaches a prototype. */
const own = (value: unknown, part: string): unknown => {
  const fields = record(value);
  return fields !== undefined && Object.hasOwn(fields, part) ? fields[part] : undefined;
};

/** An RFC 6901 JSON pointer over a value tree. */
export class Pointer {
  /** The pointer's segments, unescaped. */
  readonly parts: readonly string[];

  constructor(pointer: string) {
    this.parts =
      pointer === ""
        ? []
        : pointer
            .slice(1)
            .split("/")
            .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
  }

  /** The tree with `value` at the pointer; the root pointer is the value itself. */
  write(root: unknown, value: unknown): unknown {
    const last = this.parts.at(-1);
    if (last === undefined) return value;
    let parent = root;
    for (let at = 0; at < this.parts.length - 1; at++) {
      const part = this.parts[at] ?? "";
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

  read(root: unknown): unknown {
    let held = root;
    for (const part of this.parts)
      held = Array.isArray(held) ? held[Number(part)] : own(held, part);
    return held;
  }
}
