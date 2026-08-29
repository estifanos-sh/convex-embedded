/**
 * Moves source files and rewrites every import specifier that pointed at them.
 *
 * @remarks
 * A rename is not a text substitution. The same specifier text means different files from
 * different directories — this repository has four `time.ts` — and an importer that moves changes
 * what its own relative specifiers mean even when its text does not. Both mistakes are easy to
 * make by hand and were made by hand here before this existed.
 *
 * So every specifier is resolved against the layout *before* the move to learn which file it
 * actually named, and rewritten only when that file is one being moved. Afterwards `oxc-resolver`
 * — the resolver Rolldown itself uses, so the tool and the bundler cannot disagree — re-resolves
 * every relative specifier in the repository and the run fails if any of them dangles.
 *
 * Usage: `node scripts/move.ts <from> <to> [<from> <to> …]` with repo-relative paths.
 */
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, normalize, relative, resolve } from "node:path";

import { ResolverFactory } from "oxc-resolver";

const repoDir = resolve(import.meta.dirname, "../../..");
const SOURCE_ROOTS = ["packages/embedded", "convex", "demos", "config"];
const SKIP = new Set(["node_modules", "dist", "target", ".claude", ".git", ".jj"]);
const EXTENSIONS = [".ts", ".tsx", ".d.ts", ".js", ".jsx", ".json"];

function walk(dir: string, out: string[] = []): string[] {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const entry of entries) {
    if (SKIP.has(entry.name)) continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) walk(path, out);
    // JSON participates as a resolution target: a specifier naming one must still be rewritten
    // when the importer moves, even though the file itself is never edited.
    else if (/\.(?:ts|tsx|json)$/.test(entry.name)) out.push(path);
  }
  return out;
}

/** The file a stem named before the move, if any. */
function fileForStem(stem: string, known: Set<string>): string | undefined {
  for (const extension of EXTENSIONS) {
    if (known.has(stem + extension)) return stem + extension;
  }
  // A specifier naming a directory resolves through its index, so moving that index is a move of
  // the thing the specifier names even though the two spellings share no path.
  for (const extension of EXTENSIONS) {
    if (known.has(`${stem}/index${extension}`)) return `${stem}/index${extension}`;
  }
  return known.has(stem) ? stem : undefined;
}

function relativeSpecifier(fromDir: string, target: string, suffix: string): string {
  const stem = target.replace(/\.(?:tsx?|jsx?|json)$/, "");
  let out = relative(fromDir, stem).replaceAll("\\", "/");
  // `src/local.ts` and `src/local/` share a stem, so a file inside the directory importing the
  // module beside it relativises to the empty string. Name the parent explicitly instead of
  // emitting "./", which resolves to the directory and not to the module.
  if (out === "") out = `../${stem.split("/").pop() ?? ""}`;
  if (!out.startsWith(".")) out = `./${out}`;
  return out + suffix;
}

const pairs = process.argv.slice(2);
if (pairs.length === 0 || pairs.length % 2 !== 0) {
  throw new Error("move.ts needs an even number of <from> <to> arguments");
}

// Absolute old path -> absolute new path, for every file being moved.
const moves = new Map<string, string>();
for (let index = 0; index < pairs.length; index += 2) {
  const from = resolve(repoDir, pairs[index]!);
  const to = resolve(repoDir, pairs[index + 1]!);
  if (!existsSync(from)) throw new Error(`move source is missing: ${pairs[index]}`);
  moves.set(from, to);
}

const before = new Set<string>();
for (const root of SOURCE_ROOTS) {
  for (const file of walk(resolve(repoDir, root))) before.add(file);
}
for (const from of moves.keys()) before.add(from);

for (const [from, to] of moves) {
  mkdirSync(dirname(to), { recursive: true });
  renameSync(from, to);
}

// Three forms carry a specifier: `from "x"`, `import("x")`, and a bare side-effect `import "x"`.
// Missing the third leaves a moved module importing a sibling that is no longer beside it.
const specifierPattern =
  /(?<=\bfrom\s*["'])(\.[^"']*)(?=["'])|(?<=\bimport\s*\(\s*["'])(\.[^"']*)(?=["'])|(?<=\bimport\s+["'])(\.[^"']*)(?=["'])/g;
let rewritten = 0;
const touched: string[] = [];

for (const root of SOURCE_ROOTS) {
  for (const file of walk(resolve(repoDir, root))) {
    if (!/\.(?:ts|tsx)$/.test(file)) continue;
    // Where this file lived when its specifiers were written.
    let origin = file;
    for (const [from, to] of moves) if (to === file) origin = from;

    const source = readFileSync(file, "utf8");
    let changed = false;
    const out = source.replace(specifierPattern, (specifier) => {
      // `.json` must survive: unlike a module specifier, it is not resolvable without its extension.
      const suffix = /\.(?:js|ts|json)$/.exec(specifier)?.[0] ?? "";
      const stem = suffix ? specifier.slice(0, -suffix.length) : specifier;
      const oldTarget = fileForStem(normalize(join(dirname(origin), stem)), before);
      if (oldTarget === undefined) return specifier;
      const newTarget = moves.get(oldTarget) ?? oldTarget;
      const next = relativeSpecifier(dirname(file), newTarget, suffix);
      if (next === specifier) return specifier;
      changed = true;
      rewritten += 1;
      return next;
    });
    if (changed) {
      writeFileSync(file, out);
      touched.push(relative(repoDir, file));
    }
  }
}

// fallow names entry points by path. A stale one silently stops being an entry, and everything it
// reaches reads as dead code — which is a confusing way to learn that a file moved.
const fallowPath = resolve(repoDir, ".fallowrc.json");
const fallowBefore = readFileSync(fallowPath, "utf8");
let fallowAfter = fallowBefore;
for (const [from, to] of moves) {
  fallowAfter = fallowAfter.replaceAll(relative(repoDir, from), relative(repoDir, to));
}
if (fallowAfter !== fallowBefore) {
  writeFileSync(fallowPath, fallowAfter);
  console.info("updated .fallowrc.json entry paths");
}

console.info(
  `moved ${moves.size} files, rewrote ${rewritten} specifiers in ${touched.length} files`,
);

// Rolldown's own resolver, so this check and the bundler cannot disagree.
const resolver = new ResolverFactory({ extensions: [".ts", ".tsx", ".js", ".jsx", ".json"] });
const dangling: string[] = [];
for (const root of SOURCE_ROOTS) {
  for (const file of walk(resolve(repoDir, root))) {
    if (!/\.(?:ts|tsx)$/.test(file)) continue;
    const source = readFileSync(file, "utf8");
    for (const [specifier] of source.matchAll(specifierPattern)) {
      const probe = specifier.replace(/\.js$/, "");
      if (resolver.sync(dirname(file), probe).path) continue;
      if (resolver.sync(dirname(file), specifier).path) continue;
      dangling.push(`${relative(repoDir, file)} -> ${specifier}`);
    }
  }
}
if (dangling.length > 0) {
  console.error(`\n${dangling.length} specifiers do not resolve:`);
  for (const entry of dangling.slice(0, 40)) console.error(`  ${entry}`);
  process.exitCode = 1;
} else {
  console.info("every relative specifier resolves");
}
