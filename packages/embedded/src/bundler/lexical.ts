/**
 * Lexical scanning of authored TypeScript sources for the bundler.
 *
 * @remarks
 * Every reader here works on text alone: it masks what is not code, then reads declarations,
 * export names, and directives out of what is left. Nothing in this module knows about Convex
 * modules, placements, or the project graph.
 *
 * @packageDocumentation
 */

const LOCAL_NAMED_EXPORT = /export\s+(?:async\s+)?(?:function\s*\*?|class)\s+([$A-Z_a-z][$\w]*)/g;
export const LOCAL_VARIABLE_EXPORT = /export\s+(?:const|let|var)\s+/g;
const LOCAL_EXPORT_LIST = /export\s+(type\s+)?\{([^}]*)\}(\s*from\b)?/g;

export const LOCAL_EXPORT_ALIAS = /^([$A-Z_a-z][$\w]*)\s+as\s+([$A-Z_a-z][$\w]*)$/;

const AMBIENT_DECLARATION = /\bdeclare\b/g;
export const IDENTIFIER = /^[$A-Z_a-z][$\w]*$/;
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

export function maskCommentsAndStrings(source: string): string {
  let output = "";
  let state: "code" | "line" | "block" | "string" | "regex" = "code";
  let quote = "";
  let previous = "";
  let word = "";
  let characterClass = false;
  for (let index = 0; index < source.length; index += 1) {
    const character = source[index]!;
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
  return output;
}

/**
 * Whether a `/` opens a regex literal rather than a division, from the last significant token.
 * JSX closes (`</`, `/>`) keep `<` and `}` out of the operand-position set.
 */
function startsRegexLiteral(previous: string, word: string): boolean {
  if (word !== "") return REGEX_PRECEDING_KEYWORDS.has(word);
  return previous === "" || REGEX_PRECEDING_OPERATORS.includes(previous);
}

export function hasUseNodeDirective(source: string): boolean {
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

/** Bindings introduced by one declarator target: an identifier or a destructuring pattern. */
function readBoundNames(target: string): string[] {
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
    names.push(...readBoundNames(text));
  }
  return names;
}

export function indexOfTopLevel(text: string, characters: string): number {
  let depth = 0;
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!;
    if (depth === 0 && characters.includes(character)) return index;
    if (character === "(" || character === "[" || character === "{") depth += 1;
    else if (character === ")" || character === "]" || character === "}") depth -= 1;
  }
  return -1;
}

export function splitTopLevel(text: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index]!;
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

/** Blanks `declare` blocks and statements, whose bindings never exist at runtime. */
export function maskAmbientDeclarations(code: string): string {
  let output = code;
  for (const match of code.matchAll(AMBIENT_DECLARATION)) {
    let end = match.index;
    let depth = 0;
    while (end < code.length) {
      const character = code[end]!;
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

/**
 * Named exports of a device module as `[exported, binding]` pairs, in the order the appended stamp
 * call lists them. Anything that is not an identifier-named local binding is skipped: the worker
 * registry stamps whatever it loads, so a missed name never becomes an error.
 *
 * @internal
 */
export function readLocalExportNames(source: string): Array<[string, string]> {
  const code = maskAmbientDeclarations(maskCommentsAndStrings(source));
  const names = new Map<string, string>();
  for (const match of code.matchAll(LOCAL_NAMED_EXPORT)) {
    const name = match[1]!;
    if (!RESERVED_BINDINGS.has(name)) names.set(name, name);
  }
  for (const match of code.matchAll(LOCAL_VARIABLE_EXPORT)) {
    const declarators = code.slice(match.index + match[0].length);
    const end = indexOfTopLevel(declarators, ";}");
    for (const declarator of splitTopLevel(end === -1 ? declarators : declarators.slice(0, end))) {
      const boundary = indexOfTopLevel(declarator, "=:");
      const target = (boundary === -1 ? declarator : declarator.slice(0, boundary)).trim();
      for (const name of readBoundNames(target)) names.set(name, name);
    }
  }
  for (const match of code.matchAll(LOCAL_EXPORT_LIST)) {
    if (match[1] !== undefined) continue;
    for (const clause of match[2]!.split(",")) {
      const trimmed = clause.trim();
      if (trimmed === "" || /^type\s/.test(trimmed)) continue;
      const alias = LOCAL_EXPORT_ALIAS.exec(trimmed);
      const exported = alias?.[2] ?? trimmed;
      // A named re-export is read from the source module namespace by the generated facade, so
      // its public name is the only stable binding available at this stage.
      const binding = match[3] === undefined ? (alias?.[1] ?? trimmed) : exported;
      if (exported === "default" || !IDENTIFIER.test(exported) || !IDENTIFIER.test(binding)) {
        continue;
      }
      if (RESERVED_BINDINGS.has(binding)) continue;
      names.set(exported, binding);
    }
  }
  return [...names].sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
}

export function stripJsonComments(source: string): string {
  let output = "";
  let quote: '"' | undefined;
  for (let index = 0; index < source.length; index += 1) {
    const character = source[index]!;
    const next = source[index + 1];
    if (quote !== undefined) {
      output += character;
      if (character === "\\") {
        index += 1;
        output += source[index] ?? "";
      } else if (character === quote) {
        quote = undefined;
      }
      continue;
    }
    if (character === '"') {
      quote = character;
      output += character;
      continue;
    }
    if (character === "/" && next === "/") {
      index = source.indexOf("\n", index + 2);
      if (index === -1) break;
      output += "\n";
      continue;
    }
    if (character === "/" && next === "*") {
      const end = source.indexOf("*/", index + 2);
      index = end === -1 ? source.length : end + 1;
      continue;
    }
    output += character;
  }
  return output.replace(/,\s*([}\]])/g, "$1");
}
