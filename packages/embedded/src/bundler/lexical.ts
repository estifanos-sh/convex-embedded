const NAMED_EXPORT = /export\s+(?:async\s+)?(?:function\s*\*?|class)\s+([$A-Z_a-z][$\w]*)/g;
const VARIABLE_EXPORT = /export\s+(?:const|let|var)\s+/g;
const EXPORT_LIST = /export\s+(type\s+)?\{([^}]*)\}(\s*from\b)?/g;
const EXPORT_ALIAS = /^([$A-Z_a-z][$\w]*)\s+as\s+([$A-Z_a-z][$\w]*)$/;
const STAR_EXPORT = /\bexport\s*\*(?:\s+as\s+[$A-Z_a-z][$\w]*)?\s+from\b/;
const NAMED_REEXPORT = /export\s*\{([^}]*)\}\s*from\s*(["'])([^"']+)\2/g;
const STATIC_IMPORT =
  /(?:\b(?:import|export)\s+(?:[^"']*?\s+from\s+)?|\bimport\s*\()(["'])([^"']+)\1/g;
const AMBIENT_DECLARATION = /\bdeclare\b/g;
const IDENTIFIER = /^[$A-Z_a-z][$\w]*$/;
const RESERVED_BINDINGS = new Set([
  "await",
  "break",
  "case",
  "catch",
  "class",
  "const",
  "continue",
  "debugger",
  "default",
  "delete",
  "do",
  "else",
  "enum",
  "export",
  "extends",
  "false",
  "finally",
  "for",
  "function",
  "if",
  "import",
  "in",
  "instanceof",
  "new",
  "null",
  "return",
  "super",
  "switch",
  "this",
  "throw",
  "true",
  "try",
  "typeof",
  "var",
  "void",
  "while",
  "with",
  "yield",
]);

const REGEX_PRECEDING_OPERATORS = "(,=:[!&|?{;+-*%~^>";
const REGEX_PRECEDING_KEYWORDS = new Set([
  "await",
  "case",
  "delete",
  "do",
  "else",
  "in",
  "instanceof",
  "new",
  "of",
  "return",
  "throw",
  "typeof",
  "void",
  "yield",
]);

/** One named re-export statement: the names it re-exports and the specifier they come from. */
export interface Reexport {
  names: Array<[source: string, exported: string]>;
  specifier: string;
}

/**
 * What a module's text says about its shape, read without evaluating it: device-only modules
 * never run at build time, so their exports and setup registrations are read here.
 */
export class Lexical {
  /** Whether the module opens with a `"use node"` directive. */
  readonly node: boolean;
  /** Every static or dynamic import specifier, in source order. */
  readonly imports: ReadonlyArray<{ specifier: string; type: boolean }>;
  /** Every exported name with the local binding it exports, sorted by exported name. */
  readonly exports: ReadonlyArray<[name: string, binding: string]>;
  /** The exported names bound to a `local.internalAction(...)` registration. */
  readonly setups: ReadonlySet<string>;
  readonly reexports: readonly Reexport[];
  /** Whether the module re-exports another with `export *`. */
  readonly star: boolean;

  private constructor(
    readonly source: string,
    code: string,
  ) {
    this.node = useNodeDirective(source);
    this.imports = imports(source, code);
    const declared = maskAmbientDeclarations(code);
    this.exports = exportNames(declared);
    const bindings = setupBindings(declared);
    this.setups = new Set(
      this.exports.flatMap(([name, binding]) => (bindings.has(binding) ? [name] : [])),
    );
    this.reexports = reexports(source, code);
    this.star = STAR_EXPORT.test(code);
  }

  /** The module `source` describes, or `undefined` when a string or comment never closes. */
  static decode(source: string): Lexical | undefined {
    const code = mask(source);
    return code === undefined ? undefined : new Lexical(source, code);
  }
}

/** The source with every comment, string, and regex literal blanked to spaces, lines kept. */
function mask(source: string): string | undefined {
  let output = "";
  let state: "code" | "line" | "block" | "string" | "regex" = "code";
  let quote = "";
  let previous = "";
  let word = "";
  let characterClass = false;
  for (let index = 0; index < source.length; index += 1) {
    const character = source.charAt(index);
    const next = source[index + 1];
    if (state === "code") {
      if (character === "/" && next === "/") {
        output += "  ";
        index += 1;
        state = "line";
      } else if (character === "/" && next === "*") {
        output += "  ";
        index += 1;
        state = "block";
      } else if (character === "/" && startsRegexLiteral(previous, word)) {
        output += " ";
        characterClass = false;
        state = "regex";
      } else if (character === '"' || character === "'" || character === "`") {
        output += " ";
        quote = character;
        state = "string";
      } else {
        output += character;
        if (!/\s/.test(character)) {
          word = /[$\w]/.test(character) ? `${word}${character}` : "";
          previous = character;
        }
      }
      continue;
    }
    if (state === "line") {
      output += character === "\n" || character === "\r" ? character : " ";
      if (character === "\n" || character === "\r") state = "code";
      continue;
    }
    if (state === "block") {
      if (character === "*" && next === "/") {
        output += "  ";
        index += 1;
        state = "code";
      } else {
        output += character === "\n" || character === "\r" ? character : " ";
      }
      continue;
    }
    if (state === "regex") {
      output += character === "\n" || character === "\r" ? character : " ";
      if (character === "\\") {
        if (next !== undefined) {
          output += next === "\n" || next === "\r" ? next : " ";
          index += 1;
        }
      } else if (character === "[") {
        characterClass = true;
      } else if (character === "]") {
        characterClass = false;
      } else if (
        (character === "/" && !characterClass) ||
        character === "\n" ||
        character === "\r"
      ) {
        previous = "/";
        word = "";
        state = "code";
      }
      continue;
    }
    if (character === "\\") {
      output += " ";
      if (next !== undefined) {
        output += next === "\n" || next === "\r" ? next : " ";
        index += 1;
      }
    } else if (character === quote) {
      output += " ";
      previous = quote;
      word = "";
      state = "code";
    } else {
      output += character === "\n" || character === "\r" ? character : " ";
    }
  }
  return state === "block" || state === "string" ? undefined : output;
}

function startsRegexLiteral(previous: string, word: string): boolean {
  if (word !== "") return REGEX_PRECEDING_KEYWORDS.has(word);
  return previous === "" || REGEX_PRECEDING_OPERATORS.includes(previous);
}

function useNodeDirective(source: string): boolean {
  let offset = skipTrivia(source, 0);
  while (source[offset] === '"' || source[offset] === "'") {
    const quote = source[offset];
    let value = "";
    let index = offset + 1;
    while (index < source.length && source[index] !== quote) {
      if (source[index] === "\\") {
        index += 1;
        if (index >= source.length) return false;
      }
      value += source[index];
      index += 1;
    }
    if (source[index] !== quote) return false;
    index += 1;
    while (source[index] === " " || source[index] === "\t") index += 1;
    if (source[index] === ";") index += 1;
    else if (source[index] !== "\n" && source[index] !== "\r" && index < source.length) {
      return false;
    }
    if (value === "use node") return true;
    offset = skipTrivia(source, index);
  }
  return false;
}

function skipTrivia(source: string, start: number): number {
  let offset = start;
  if (offset === 0 && source.charCodeAt(0) === 0xfeff) offset += 1;
  if (offset === 0 && source.startsWith("#!")) {
    offset = source.indexOf("\n");
    if (offset === -1) return source.length;
  }
  while (offset < source.length) {
    if (/\s/.test(source[offset] ?? "")) {
      offset += 1;
      continue;
    }
    if (source.startsWith("//", offset)) {
      const next = source.indexOf("\n", offset + 2);
      return next === -1 ? source.length : skipTrivia(source, next + 1);
    }
    if (source.startsWith("/*", offset)) {
      const next = source.indexOf("*/", offset + 2);
      return next === -1 ? source.length : skipTrivia(source, next + 2);
    }
    break;
  }
  return offset;
}

/** Import specifiers whose keyword sits in code rather than in a comment or string. */
function imports(source: string, code: string): Array<{ specifier: string; type: boolean }> {
  const found = [];
  for (const match of source.matchAll(STATIC_IMPORT)) {
    const [statement, , specifier] = match;
    if (specifier === undefined) continue;
    const keyword = statement.startsWith("import") ? "import" : "export";
    if (!code.startsWith(keyword, match.index)) continue;
    found.push({ specifier, type: /^(?:import|export)\s+type\b/.test(statement) });
  }
  return found;
}

function boundNames(target: string): string[] {
  if (IDENTIFIER.test(target)) return RESERVED_BINDINGS.has(target) ? [] : [target];
  if (!target.startsWith("{") && !target.startsWith("[")) return [];
  const names: string[] = [];
  for (const element of splitTopLevel(target.slice(1, -1))) {
    let text = element.trim();
    if (text.startsWith("...")) text = text.slice(3).trim();
    const initializer = indexOfTopLevel(text, "=");
    if (initializer !== -1) text = text.slice(0, initializer).trim();
    const key = indexOfTopLevel(text, ":");
    if (key !== -1) text = text.slice(key + 1).trim();
    names.push(...boundNames(text));
  }
  return names;
}

function indexOfTopLevel(text: string, characters: string): number {
  let depth = 0;
  for (let index = 0; index < text.length; index += 1) {
    const character = text.charAt(index);
    if (depth === 0 && characters.includes(character)) return index;
    if (character === "(" || character === "[" || character === "{") depth += 1;
    else if (character === ")" || character === "]" || character === "}") depth -= 1;
  }
  return -1;
}

function splitTopLevel(text: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < text.length; index += 1) {
    const character = text.charAt(index);
    if (character === "(" || character === "[" || character === "{") depth += 1;
    else if (character === ")" || character === "]" || character === "}") depth -= 1;
    else if (character === "," && depth === 0) {
      parts.push(text.slice(start, index));
      start = index + 1;
    }
  }
  parts.push(text.slice(start));
  return parts;
}

function maskAmbientDeclarations(code: string): string {
  let output = code;
  for (const match of code.matchAll(AMBIENT_DECLARATION)) {
    let end = match.index;
    let depth = 0;
    while (end < code.length) {
      const character = code.charAt(end);
      end += 1;
      if (character === "{") depth += 1;
      else if (character === "}") {
        depth -= 1;
        if (depth <= 0) break;
      } else if (character === ";" && depth === 0) break;
    }
    output = `${output.slice(0, match.index)}${code
      .slice(match.index, end)
      .replaceAll(/[^\n\r]/g, " ")}${output.slice(end)}`;
  }
  return output;
}

function declarators(code: string, match: RegExpExecArray, end: string): string[] {
  const rest = code.slice(match.index + match[0].length);
  const stop = indexOfTopLevel(rest, end);
  return splitTopLevel(stop === -1 ? rest : rest.slice(0, stop));
}

function exportNames(code: string): Array<[string, string]> {
  const names = new Map<string, string>();
  for (const [, name] of code.matchAll(NAMED_EXPORT)) {
    if (name !== undefined && !RESERVED_BINDINGS.has(name)) names.set(name, name);
  }
  for (const match of code.matchAll(VARIABLE_EXPORT)) {
    for (const declarator of declarators(code, match, ";}")) {
      const boundary = indexOfTopLevel(declarator, "=:");
      const target = (boundary === -1 ? declarator : declarator.slice(0, boundary)).trim();
      for (const name of boundNames(target)) names.set(name, name);
    }
  }
  for (const [, typed, clauses, from] of code.matchAll(EXPORT_LIST)) {
    if (typed !== undefined || clauses === undefined) continue;
    for (const clause of clauses.split(",")) {
      const trimmed = clause.trim();
      if (trimmed === "" || /^type\s/.test(trimmed)) continue;
      const alias = EXPORT_ALIAS.exec(trimmed);
      const exported = alias?.[2] ?? trimmed;
      const binding = from === undefined ? (alias?.[1] ?? trimmed) : exported;
      if (exported === "default" || !IDENTIFIER.test(exported) || !IDENTIFIER.test(binding)) {
        continue;
      }
      if (RESERVED_BINDINGS.has(binding)) continue;
      names.set(exported, binding);
    }
  }
  return [...names].sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
}

/** The exported variable bindings initialized with `local.internalAction(...)`. */
function setupBindings(code: string): Set<string> {
  const bindings = new Set<string>();
  for (const match of code.matchAll(VARIABLE_EXPORT)) {
    for (const declarator of declarators(code, match, ";")) {
      const equals = indexOfTopLevel(declarator, "=");
      if (equals === -1) continue;
      const name = declarator.slice(0, equals).trim();
      if (!IDENTIFIER.test(name)) continue;
      const expression = declarator.slice(equals + 1);
      const marker = expression.indexOf(".internalAction");
      if (marker === -1 || !/\.\s*internalAction\s*\(/.test(expression)) continue;
      if (expression.slice(0, marker).replaceAll(/\s/g, "") === "local") bindings.add(name);
    }
  }
  return bindings;
}

function reexports(source: string, code: string): Reexport[] {
  const found: Reexport[] = [];
  for (const match of source.matchAll(NAMED_REEXPORT)) {
    const [, clauses, , specifier] = match;
    if (clauses === undefined || specifier === undefined) continue;
    if (!code.startsWith("export", match.index)) continue;
    const names: Array<[string, string]> = [];
    for (const clause of clauses.split(",")) {
      const trimmed = clause.trim();
      const alias = EXPORT_ALIAS.exec(trimmed);
      const sourceName = alias?.[1] ?? trimmed;
      const exportedName = alias?.[2] ?? trimmed;
      if (!IDENTIFIER.test(sourceName) || !IDENTIFIER.test(exportedName)) continue;
      names.push([sourceName, exportedName]);
    }
    found.push({ names, specifier });
  }
  return found;
}
