import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import ts from "typescript";

const distRoot = resolve(import.meta.dirname, "../../dist");

export function declarationClosure(entry: string, root = distRoot): ts.SourceFile[] {
  const pending = [join(root, entry)];
  const visited = new Set<string>();
  const parsed: ts.SourceFile[] = [];

  while (pending.length > 0) {
    const file = pending.pop()!;
    if (visited.has(file)) continue;
    visited.add(file);
    const source = readFileSync(file, "utf8");
    parsed.push(ts.createSourceFile(file, source, ts.ScriptTarget.ESNext, true));
    for (const match of source.matchAll(/from\s+["']([^"']+)["']/g)) {
      const specifier = match[1]!;
      if (!specifier.startsWith(".")) continue;
      const declaration = resolve(dirname(file), specifier)
        .replace(/\.mjs$/, ".d.mts")
        .replace(/\.cjs$/, ".d.cts")
        .replace(/\.js$/, ".d.mts");
      if (!existsSync(declaration)) {
        throw new Error(`Missing relative declaration ${specifier} imported by ${file}`);
      }
      pending.push(declaration);
    }
  }
  return parsed;
}
