import { record } from "../lib/record";

type Segment = { kind: "array" } | { kind: "field"; name: string } | { kind: "record" };

/** The storage ids one table's documents reference, at the paths its schema declares. */
export class StorageIds {
  private constructor(private readonly paths: readonly (readonly Segment[])[]) {}

  static decode(paths: readonly string[]): StorageIds {
    return new StorageIds(paths.map(segments));
  }

  /** Every id `before` references that `after` no longer does, and the reverse, as multisets. */
  static diff(
    before: readonly string[],
    after: readonly string[],
  ): { dereferenced: string[]; newlyReferenced: string[] } {
    return { dereferenced: subtract(before, after), newlyReferenced: subtract(after, before) };
  }

  read(row: Record<string, unknown> | null): string[] {
    const ids: string[] = [];
    if (row !== null) for (const path of this.paths) walk(row, path, 0, ids);
    return ids;
  }
}

function segments(path: string): Segment[] {
  const out: Segment[] = [];
  let field = "";
  const pushField = () => {
    if (field.length === 0) return;
    out.push({ kind: "field", name: field });
    field = "";
  };
  for (let index = 0; index < path.length; index += 1) {
    const char = path[index];
    if (char === "\\") {
      index += 1;
      if (index < path.length) field += path[index];
      continue;
    }
    if (char === ".") {
      pushField();
      continue;
    }
    if (char === "[" && path[index + 1] === "]") {
      pushField();
      out.push({ kind: "array" });
      index += 1;
      continue;
    }
    if (char === "{" && path[index + 1] === "}") {
      pushField();
      out.push({ kind: "record" });
      index += 1;
      continue;
    }
    field += char;
  }
  pushField();
  return out;
}

function walk(value: unknown, path: readonly Segment[], index: number, out: string[]): void {
  if (index === path.length) {
    if (typeof value === "string") out.push(value);
    return;
  }
  const segment = path[index];
  if (segment.kind === "array") {
    if (!Array.isArray(value)) return;
    for (const element of value) walk(element, path, index + 1, out);
    return;
  }
  const fields = record(value);
  if (fields === undefined) return;
  if (segment.kind === "record") {
    for (const element of Object.values(fields)) walk(element, path, index + 1, out);
    return;
  }
  walk(fields[segment.name], path, index + 1, out);
}

function subtract(left: readonly string[], right: readonly string[]): string[] {
  const counts = new Map<string, number>();
  for (const id of right) counts.set(id, (counts.get(id) ?? 0) + 1);
  const remainder: string[] = [];
  for (const id of left) {
    const available = counts.get(id) ?? 0;
    if (available > 0) counts.set(id, available - 1);
    else remainder.push(id);
  }
  return remainder;
}
