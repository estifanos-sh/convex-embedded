import { record } from "./record";
import type { Names } from "../../../../docs/spec/runtime/value.yaml";

/** {@link Names} */
const own = (value: unknown, part: string): unknown => {
  const fields = record(value);
  return fields !== undefined && Object.hasOwn(fields, part) ? fields[part] : undefined;
};

export class Pointer {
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
