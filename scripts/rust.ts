import { globSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

/**
 * Rust debt: every `.clone()`, lint waiver, `too_many_lines` waiver, numeric `as` cast, and
 * non-test `unwrap`/`expect` in the crates' production source is counted per file against
 * `config/rust-debt.json`. A count may only fall; a new file starts at zero. `--update` records
 * the current counts when they are lower.
 */
const root = resolve(import.meta.dirname, "..");
const debtFile = resolve(root, "config/rust-debt.json");
const update = process.argv.includes("--update");

// Modules that never ship: `#[cfg(test)]` files and the storage crate's testkit and oracle.
const TEST_ONLY = /\/(?:tests|parity|testkit|invariant)\.rs$/;
const files = globSync("crates/*/src/**/*.rs", { cwd: root })
  .filter((file) => !TEST_ONLY.test(file) && statSync(resolve(root, file)).isFile())
  .sort();

const ESCAPES: Array<[name: string, pattern: RegExp]> = [
  ["clone", /\.clone\(\)/g],
  ["waiver", /#\[(?:allow|expect)\(/g],
  ["longFn", /too_many_lines/g],
  ["cast", / as (?:[uif](?:8|16|32|64|128)|usize|isize)\b/g],
  ["unwrap", /\.(?:unwrap|expect)\(/g],
];

// Production source only: an inline test module and its fixtures are not debt.
const TEST_MODULE = /#\[cfg\(test\)\]\s*(?:pub(?:\(crate\))?\s+)?mod\s+\w+\s*\{/;
function production(source: string): string {
  const tests = source.search(TEST_MODULE);
  const body = tests < 0 ? source : source.slice(0, tests);
  return body
    .replace(/\/\*[\s\S]*?\*\//g, (match) => match.replace(/[^\n]/g, " "))
    .replace(/\/\/[^\n]*/g, (match) => " ".repeat(match.length))
    .replace(/"(?:\\.|[^"\\\n])*"/g, (match) => `"${" ".repeat(match.length - 2)}"`);
}

type Counts = Record<string, number>;

const current: Record<string, Counts> = {};
for (const file of files) {
  const source = production(readFileSync(resolve(root, file), "utf8"));
  const counts: Counts = {};
  for (const [name, pattern] of ESCAPES) {
    const found = source.match(pattern)?.length ?? 0;
    if (found > 0) counts[name] = found;
  }
  if (Object.keys(counts).length > 0) current[file] = counts;
}

const recorded: Record<string, Counts> = JSON.parse(readFileSync(debtFile, "utf8"));
const problems: string[] = [];
for (const [file, counts] of Object.entries(current)) {
  for (const [name, found] of Object.entries(counts)) {
    const allowed = recorded[file]?.[name] ?? 0;
    if (found > allowed) problems.push(`${file}: ${name} ${found} > ${allowed}`);
  }
}

const total = (debt: Record<string, Counts>): number =>
  Object.values(debt).reduce(
    (sum, counts) => sum + Object.values(counts).reduce((inner, n) => inner + n, 0),
    0,
  );

if (problems.length > 0 && !update) {
  throw new Error(
    `Rust debt grew; borrow, split, or return the error instead:\n${problems.join("\n")}`,
  );
}
if (update) {
  writeFileSync(debtFile, `${JSON.stringify(current, null, 2)}\n`);
  console.log(`rust: ${total(recorded)} -> ${total(current)} escapes recorded`);
} else {
  const now = total(current);
  const was = total(recorded);
  console.log(
    now < was
      ? `rust: ${now} escapes (${was} recorded; run scripts/rust.ts --update)`
      : `rust: ${now} escapes`,
  );
}
