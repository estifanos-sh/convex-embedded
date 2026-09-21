import { record } from "./record";

/** RFC 6901 JSON pointers over a value tree. */
export class Pointer {
  static read(value: unknown, pointer: string): unknown {
    let current = value;
    for (const part of Pointer.parts(pointer)) {
      current = Array.isArray(current) ? current[Number(part)] : record(current)?.[part];
    }
    return current;
  }

  /** The tree with `value` at `pointer`; the root pointer is the value itself. */
  static write(root: unknown, pointer: string, value: unknown): unknown {
    if (pointer === "") return value;
    const parts = Pointer.parts(pointer);
    const last = parts.pop();
    if (last === undefined) return root;
    let parent = root;
    for (const part of parts) {
      parent = Array.isArray(parent) ? parent[Number(part)] : record(parent)?.[part];
    }
    if (Array.isArray(parent)) parent[Number(last)] = value;
    else {
      const target = record(parent);
      if (target !== undefined) target[last] = value;
    }
    return root;
  }

  private static parts(pointer: string): string[] {
    if (pointer === "") return [];
    return pointer
      .slice(1)
      .split("/")
      .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
  }
}
