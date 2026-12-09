// The types a set of source files declares, as `tools/citations.ts` binds them to the spec's
// machines (docs/spec/principles.yaml, Explicit): each with its lines and, for a sum type, its
// variants and the fields each holds. Rust, Swift and Kotlin are read through one ast-grep scan
// whose rules name each language's type declarations; TypeScript through oxc.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { extname } from "node:path";
import { parseSync } from "vite-plus";

export interface Variant {
  readonly name: string;
  /** The names of the fields it holds; a positional field has none. */
  readonly fields: readonly string[];
}

export interface Declared {
  readonly file: string;
  readonly name: string;
  readonly language: "rust" | "typescript" | "swift" | "kotlin";
  /** Its first and last lines, from 0. */
  readonly line: number;
  readonly end: number;
  /** A sum type's variants, or `undefined` for a product type. */
  readonly variants: readonly Variant[] | undefined;
}

const RULES = [
  ["rust", "enum_item"],
  ["rust", "struct_item"],
  ["swift", "class_declaration"],
  ["kotlin", "class_declaration"],
]
  .map(([language, kind]) => `id: ${language}\nlanguage: ${language}\nrule: { kind: ${kind} }`)
  .join("\n---\n");
const NATIVE = new Set([".rs", ".swift", ".kt"]);
const SCRIPT = new Set([".ts", ".tsx"]);

export class Declarations {
  readonly found: Declared[] = [];

  /** The types `files` declare, the native ones read by one ast-grep scan. */
  static open(files: readonly string[]): Declarations {
    const declarations = new Declarations();
    const native = files.filter((file) => NATIVE.has(extname(file)));
    if (native.length > 0) {
      const out = execFileSync(
        "node_modules/.bin/ast-grep",
        ["scan", "--inline-rules", RULES, "--json=compact", ...native],
        { encoding: "utf8", maxBuffer: 1 << 28 },
      );
      const matches: unknown = JSON.parse(out);
      for (const match of Array.isArray(matches) ? matches : []) {
        const found = Declarations.native(match);
        if (found !== undefined) declarations.found.push(found);
      }
    }
    for (const file of files.filter((path) => SCRIPT.has(extname(path)))) {
      declarations.script(file, readFileSync(file, "utf8"));
    }
    return declarations;
  }

  /** The innermost type of `file` whose lines hold `line`. */
  enclosing(file: string, line: number): Declared | undefined {
    let best: Declared | undefined;
    for (const declared of this.found) {
      if (declared.file !== file || declared.line > line || declared.end < line) continue;
      if (best === undefined || declared.end - declared.line < best.end - best.line)
        best = declared;
    }
    return best;
  }

  /** The type of `file` that starts on `line`. */
  at(file: string, line: number): Declared | undefined {
    return this.found.find((declared) => declared.file === file && declared.line === line);
  }

  private static native(match: unknown): Declared | undefined {
    if (typeof match !== "object" || match === null) return undefined;
    const file: unknown = Reflect.get(match, "file");
    const text: unknown = Reflect.get(match, "text");
    const language: unknown = Reflect.get(match, "ruleId");
    const range: unknown = Reflect.get(match, "range");
    if (typeof file !== "string" || typeof text !== "string" || typeof range !== "object") {
      return undefined;
    }
    const line: unknown = Reflect.get(Reflect.get(Object(range), "start") ?? {}, "line");
    const end: unknown = Reflect.get(Reflect.get(Object(range), "end") ?? {}, "line");
    if (typeof line !== "number" || typeof end !== "number") return undefined;
    const code = Declarations.uncommented(text);
    const body = Declarations.body(
      code.slice(Math.max(0, code.search(/\b(?:enum|struct|class|actor|extension|interface)\b/))),
    );
    if (language === "rust") {
      const head = /\b(enum|struct)\s+(\w+)/.exec(code);
      if (head === null) return undefined;
      const variants =
        head[1] === "enum"
          ? Declarations.split(body, ",").flatMap((part) => {
              const variant = /^(\w+)\s*([{(]?)/.exec(part.replace(/#\[[^\]]*\]/g, "").trim());
              if (variant === null) return [];
              const fields =
                variant[2] === "{"
                  ? Declarations.named(Declarations.body(part), /^(?:pub\S*\s+)?(\w+)\s*:(?!:)/)
                  : [];
              return [{ name: variant[1] ?? "", fields }];
            })
          : undefined;
      return { file, name: head[2] ?? "", language: "rust", line, end, variants };
    }
    if (language === "swift") {
      const head = /\b(enum|struct|class|actor|extension)\s+(\w+)/.exec(code);
      if (head === null) return undefined;
      const variants =
        head[1] === "enum"
          ? Declarations.split(body, "\n;").flatMap((part) => {
              const cases = /^(?:indirect\s+)?case\s+([^]*)$/.exec(part.trim());
              return cases === null
                ? []
                : Declarations.split(cases[1] ?? "", ",").flatMap((entry) => {
                    const variant = /^(\w+)\s*(\(?)/.exec(entry.trim());
                    if (variant === null) return [];
                    const inner =
                      variant[2] === "("
                        ? entry.slice(entry.indexOf("(") + 1, entry.lastIndexOf(")"))
                        : "";
                    return [
                      { name: variant[1] ?? "", fields: Declarations.named(inner, /^(\w+)\s*:/) },
                    ];
                  });
            })
          : undefined;
      return { file, name: head[2] ?? "", language: "swift", line, end, variants };
    }
    if (language === "kotlin") {
      const head = /\b(sealed\s+)?(?:class|interface)\s+(\w+)/.exec(code);
      if (head === null) return undefined;
      const variants =
        head[1] === undefined
          ? undefined
          : Declarations.split(body, "\n;").flatMap((part) => {
              const variant = /^(?:(?:data|value)\s+)?(?:class|object)\s+(\w+)\s*(\(?)/.exec(
                part.trim(),
              );
              if (variant === null) return [];
              const inner =
                variant[2] === "(" ? part.slice(part.indexOf("(") + 1, part.indexOf(")")) : "";
              return [
                {
                  name: variant[1] ?? "",
                  fields: Declarations.named(inner, /^(?:val|var)\s+(\w+)/),
                },
              ];
            });
      return { file, name: head[2] ?? "", language: "kotlin", line, end, variants };
    }
    return undefined;
  }

  private script(file: string, text: string): void {
    const starts = [0];
    for (let at = text.indexOf("\n"); at !== -1; at = text.indexOf("\n", at + 1))
      starts.push(at + 1);
    const line = (offset: number): number => {
      let low = 0;
      let high = starts.length;
      while (high - low > 1) {
        const middle = (low + high) >>> 1;
        if ((starts[middle] ?? 0) <= offset) low = middle;
        else high = middle;
      }
      return low;
    };
    const aliases = new Map<string, Variant[] | undefined>();
    const classes: Array<{ node: unknown; start: number; end: number }> = [];
    for (const statement of parseSync(file, text).program.body) {
      const exported =
        statement.type === "ExportNamedDeclaration" ? statement.declaration : statement;
      if (exported === null || exported === undefined) continue;
      if (exported.type === "TSTypeAliasDeclaration") {
        const variants = Declarations.union(exported.typeAnnotation);
        aliases.set(exported.id.name, variants);
        this.found.push({
          file,
          name: exported.id.name,
          language: "typescript",
          line: line(statement.start),
          end: line(statement.end),
          variants,
        });
      } else if (exported.type === "ClassDeclaration" && exported.id !== null) {
        classes.push({ node: exported, start: statement.start, end: statement.end });
      }
    }
    for (const { node, start, end } of classes) {
      if (typeof node !== "object" || node === null || !("id" in node) || !("body" in node))
        continue;
      const name: unknown = Reflect.get(Object(node.id), "name");
      if (typeof name !== "string") continue;
      this.found.push({
        file,
        name,
        language: "typescript",
        line: line(start),
        end: line(end),
        variants: undefined,
      });
      const members: unknown = Reflect.get(Object(node.body), "body");
      for (const member of Array.isArray(members) ? members : []) {
        if (member?.type !== "PropertyDefinition" || member.key?.name !== "state") continue;
        const type = member.typeAnnotation?.typeAnnotation;
        const variants =
          type?.type === "TSTypeReference"
            ? aliases.get(type.typeName?.name)
            : Declarations.union(type);
        this.found.push({
          file,
          name: `${name}.state`,
          language: "typescript",
          line: line(member.start),
          end: line(member.end),
          variants,
        });
      }
    }
  }

  /** A union of object types tagged by `kind`, each its variant; `undefined` for any other type. */
  private static union(type: unknown): Variant[] | undefined {
    const node = Object(type);
    const types: unknown = node.type === "TSUnionType" ? node.types : [node];
    const variants: Variant[] = [];
    for (const member of Array.isArray(types) ? types : []) {
      if (member?.type !== "TSTypeLiteral") return undefined;
      let name: string | undefined;
      const fields: string[] = [];
      for (const property of member.members ?? []) {
        const key: unknown = property?.key?.name;
        if (typeof key !== "string") continue;
        const literal: unknown = property.typeAnnotation?.typeAnnotation?.literal?.value;
        if (key === "kind" && typeof literal === "string") name = literal;
        else fields.push(key);
      }
      if (name === undefined) return undefined;
      variants.push({ name, fields });
    }
    return variants;
  }

  /** `text` without its comments and the contents of its strings. */
  private static uncommented(text: string): string {
    return text.replace(/\/\/[^\n]*|\/\*[^]*?\*\/|"(?:\\.|[^"\\\n])*"/g, (found) =>
      found.startsWith('"') ? '""' : "",
    );
  }

  /** What the first bracket of `text` encloses, its own brackets left in. */
  private static body(text: string): string {
    const open = text.search(/[{(]/);
    if (open < 0) return "";
    let depth = 0;
    for (let at = open; at < text.length; at++) {
      const char = text[at] ?? "";
      if ("{([".includes(char)) depth++;
      else if ("})]".includes(char) && --depth === 0) return text.slice(open + 1, at);
    }
    return text.slice(open + 1);
  }

  /** `text` split at each of `separators` outside brackets. */
  private static split(text: string, separators: string): string[] {
    const parts: string[] = [];
    let depth = 0;
    let from = 0;
    for (let at = 0; at < text.length; at++) {
      const char = text[at] ?? "";
      if ("{([".includes(char)) depth++;
      else if ("})]".includes(char)) depth--;
      else if (depth === 0 && separators.includes(char)) {
        parts.push(text.slice(from, at));
        from = at + 1;
      }
    }
    parts.push(text.slice(from));
    return parts.filter((part) => part.trim() !== "");
  }

  /** The names `shape` finds at the start of each comma-separated part of `text`. */
  private static named(text: string, shape: RegExp): string[] {
    return Declarations.split(text, ",").flatMap((part) => {
      const name = shape.exec(part.trim())?.[1];
      return name === undefined ? [] : [name];
    });
  }
}
