import { globSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

/**
 * Type-escape debt: every `any`, non-null `!`, `as never`, `as unknown as`, and value-level `as`
 * assertion in the package source is counted per file against `config/types-debt.json`. A count
 * may only fall; a new file starts at zero. `--update` records the current counts when they are
 * lower.
 */
const root = resolve(import.meta.dirname, "..");
const debtFile = resolve(root, "config/types-debt.json");
const update = process.argv.includes("--update");

const files = globSync(["packages/embedded/src/**/*.ts", "packages/embedded/tests/**/*.ts"], {
  cwd: root,
})
  .filter(
    (file) =>
      !file.endsWith(".d.ts") &&
      !file.includes("/_generated/") &&
      statSync(resolve(root, file)).isFile(),
  )
  .sort();

const ESCAPES: Array<[name: string, pattern: RegExp]> = [
  ["any", /(?<![\w$.])any(?![\w$])/g],
  ["nonNull", /[\w$)\]]!(?=[.[(;,)\s])/g],
  ["asNever", /\bas never\b/g],
  ["asUnknown", /\bas unknown as\b/g],
  ["as", /[\w$)\]>]\s+as\s+(?!const\b)[A-Za-z_$({[<"']/g],
];

function stripped(source: string): string {
  return (
    source
      .replace(/\/\*[\s\S]*?\*\//g, (match) => match.replace(/[^\n]/g, " "))
      .replace(/\/\/[^\n]*/g, (match) => " ".repeat(match.length))
      .replace(/(["'`])(?:\\.|(?!\1)[^\\\n])*\1/g, (match) => `"${" ".repeat(match.length - 2)}"`)
      .replace(/^\s*(import|export)\b[^\n]*$/gm, (match) => " ".repeat(match.length))
      .replace(/^\s*\}\s+from\s+["'][^\n]*$/gm, (match) => " ".repeat(match.length))
      .replace(/^\s*(?:type\s+)?[\w$]+(?:\s+as\s+[\w$]+)?,?\s*$/gm, (match) =>
        /\bas\b/.test(match) ? " ".repeat(match.length) : match,
      )
      // A mapped type's key remap (`[K in keyof T as …]`) is not a value-level assertion.
      .replace(/\bin\s+keyof\s+[^\n]*?\s+as\s+/g, (match) => match.replace(/\bas\b/, "  "))
  );
}

type Counts = Record<string, number>;

const current: Record<string, Counts> = {};
for (const file of files) {
  const source = stripped(readFileSync(resolve(root, file), "utf8"));
  const counts: Counts = {};
  for (const [name, pattern] of ESCAPES) {
    const found = source.match(pattern)?.length ?? 0;
    if (found > 0) counts[name] = found;
  }
  if (Object.keys(counts).length > 0) current[file] = counts;
}

const recorded: Record<string, Counts> = JSON.parse(readFileSync(debtFile, "utf8"));
const problems: string[] = [];
let regressed = false;
for (const [file, counts] of Object.entries(current)) {
  for (const [name, found] of Object.entries(counts)) {
    const allowed = recorded[file]?.[name] ?? 0;
    if (found > allowed) {
      regressed = true;
      problems.push(`${file}: ${name} ${found} > ${allowed}`);
    }
  }
}

const total = (debt: Record<string, Counts>): number =>
  Object.values(debt).reduce(
    (sum, counts) => sum + Object.values(counts).reduce((inner, n) => inner + n, 0),
    0,
  );

if (regressed && !update) {
  throw new Error(`Type escapes grew; make the boundary typed instead:\n${problems.join("\n")}`);
}
if (update) {
  writeFileSync(debtFile, `${JSON.stringify(current, null, 2)}\n`);
  console.log(`types: ${total(recorded)} -> ${total(current)} escapes recorded`);
} else {
  const now = total(current);
  const was = total(recorded);
  if (now < was) {
    console.log(`types: ${now} escapes (${was} recorded; run scripts/types.ts --update)`);
  } else {
    console.log(`types: ${now} escapes`);
  }
}
