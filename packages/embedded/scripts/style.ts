import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { basename, dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laws } from "../tests/testkit/laws.ts";

type Violation = {
  file?: string;
  message: string;
};

type BannedName = {
  pattern: RegExp;
  replacement: string;
};

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = resolve(packageDir, "../..");
const authoredRoots = ["src", "tests", "scripts"];
const generatedDirs = new Set([
  "_generated",
  "__screenshots__",
  "__snapshots__",
  "dist",
  "node_modules",
]);
const generatedFiles = new Set(["package.json", "Cargo.toml", "tsconfig.json", "vite.config.ts"]);
const toolRequiredFiles = new Set([
  "src/component/convex.config.ts",
  "src/kernel/convex.config.ts",
  "tests/browser/vite-env.d.ts",
  "tests/fixture/convex/convex.config.ts",
]);
const generatedPaths = new Set([
  "src/browser/coordinator/contract.ts",
  "src/contract",
  "src/expo/contract.ts",
  "src/storage/contract.ts",
  "tests/bench/results/artifacts",
  "tests/browser/convex/embedded.generated.ts",
  "tests/metal/convex/embedded.generated.ts",
]);
const rawTimeAllowedFiles = new Set([
  "crates/storage/src/clock.rs",
  "convex/time.ts",
  "packages/embedded/src/component/time.ts",
  "packages/embedded/tests/fixture/convex/time.ts",
  "packages/embedded/tests/testkit/time.ts",
]);
/**
 * Modules that already exceed the size a single module should reach, and the length each is held
 * to.
 *
 * @remarks
 * A line count is a proxy and an honest one only as a ratchet. The real trigger for splitting a
 * module is two behaviours pinned by different test files living in one file — which is judgement,
 * and judgement does not gate. So the number cannot bless what is here: an entry may only shrink,
 * a file that grows past its recorded length fails, and a file absent from the list may not cross
 * the threshold at all.
 */
const oversizeAllowance = new Map([
  ["packages/embedded/src/runtime/runner.ts", 3209],
  ["packages/embedded/src/server/define.ts", 3049],
  ["packages/embedded/src/runtime/client.ts", 1792],
  ["packages/embedded/src/storage/binding.ts", 1723],
  ["packages/embedded/src/component/protocol.ts", 2116],
]);

/** Above this, a module owes an entry in {@link oversizeAllowance}. */
const oversizeThreshold = 1500;

/**
 * Export keys owned by the mounted Convex component rather than by the package's own source tree.
 *
 * Convex consumes these at fixed paths, so they are deliberately not root modules.
 */
const componentOwnedExports = new Set([
  "./convex.config",
  "./convex.config.js",
  "./_generated/component.js",
  "./package.json",
]);

const nativePlatformSymbols = new Set(["sync_url"]);
const lawDocument = resolve(repoDir, "AGENTS.md");
const lawRegistry = "packages/embedded/tests/testkit/laws.ts";
const lawStyle = "packages/embedded/scripts/style.ts";
/**
 * Laws whose slice still holds passages closing with no anchor of their own, and how many.
 *
 * @remarks
 * A ratchet, not a blessing: an entry must equal the count exactly, so a passage fixed forces the
 * number down and a passage added fails. `metal-quarantine` is here because its whole body is a
 * recorded observation that belongs under `## Findings` rather than under an anchor, and moving it
 * changes what `lawText` returns to `tests/unit/gate.ts` — a separate change from anchoring the
 * document.
 */
const unanchoredAllowance = new Map([["metal-quarantine", 2]]);
/**
 * A residue longer than this is prose restating what the covering checkers already say, or a law
 * whose uncovered part is a second law that wants its own anchor.
 */
const residueLimit = 360;
const testFiles = new Set([
  "tests/runtime/client.ts",
  "tests/runtime/runtime.ts",
  "tests/runtime/schema.ts",
  "tests/storage/storage.ts",
  "tests/surface/browser.ts",
  "tests/surface/bundler.ts",
]);
const bannedTsNames: BannedName[] = [
  { pattern: /^collect[A-Z]/, replacement: "reserve collect for Convex query terminals" },
  { pattern: /^find[A-Z]/, replacement: "use read" },
  { pattern: /^lookup[A-Z]/, replacement: "use read" },
  { pattern: /^put[A-Z]/, replacement: "use write" },
  { pattern: /^upsert[A-Z]/, replacement: "use write" },
  { pattern: /^update[A-Z]/, replacement: "use write" },
  { pattern: /^modify[A-Z]/, replacement: "use write" },
  { pattern: /^persist[A-Z]/, replacement: "use write" },
  { pattern: /^make[A-Z]/, replacement: "use the domain noun and an approved verb" },
  { pattern: /^fmt[A-Z]/, replacement: "use encode for a codec" },
  { pattern: /^unsub[A-Z]/, replacement: "use the owning noun and write or delete" },
  { pattern: /^sync[A-Z]/, replacement: "use push or pull for replication" },
  { pattern: /^resolve[A-Z]/, replacement: "use read or decode" },
];
const bannedRustNames: BannedName[] = [
  { pattern: /^collect_/, replacement: "reserve collect for Convex query terminals" },
  { pattern: /^find_/, replacement: "use read" },
  { pattern: /^lookup_/, replacement: "use read" },
  { pattern: /^put_/, replacement: "use write" },
  { pattern: /^upsert_/, replacement: "use write" },
  { pattern: /^update_/, replacement: "use write" },
  { pattern: /^modify_/, replacement: "use write" },
  { pattern: /^persist_/, replacement: "use write" },
  { pattern: /^make_/, replacement: "use the domain noun and an approved verb" },
  { pattern: /^fmt_/, replacement: "use encode for a codec" },
  { pattern: /^unsub_/, replacement: "use the owning noun and write or delete" },
  { pattern: /^sync_/, replacement: "use push or pull for replication" },
  { pattern: /^resolve_/, replacement: "use read or decode" },
];

const violations: Violation[] = [];

for (const root of authoredRoots) {
  auditPathNames(resolve(packageDir, root));
}
for (const file of walk(resolve(packageDir, "src"), (path) => path.endsWith(".ts"))) {
  if (statSync(file).isDirectory()) continue;
  auditTsExports(file);
}
for (const crateRoot of ["crates/storage/src", "crates/remote/src", "crates/node/src"]) {
  for (const file of walk(resolve(repoDir, crateRoot), (path) => path.endsWith(".rs"))) {
    if (statSync(file).isDirectory()) continue;
    auditRustPublicSymbols(file);
  }
}
auditRawTimeCalls();
auditOversize();
auditEntrypointBijection();
auditNoIndex();
auditFacePair();
auditVersionedNames();
auditDeprecatedTerms();
auditLaws();
auditLawProse();

if (violations.length > 0) {
  console.error("Style audit failed:");
  for (const violation of violations) {
    const location = violation.file ? `${violation.file}: ` : "";
    console.error(`- ${location}${violation.message}`);
  }
  process.exit(1);
}

console.log("Style audit passed.");

function auditPathNames(root: string): void {
  for (const path of walk(root, () => true)) {
    const rel = relative(packageDir, path);
    const name = basename(path);
    if (isGeneratedPath(rel) || generatedFiles.has(name) || toolRequiredFiles.has(rel)) continue;
    const stats = statSync(path);
    const stem = stats.isDirectory() ? name : fileStem(name);
    if (rel.startsWith("tests/bench/") && name.endsWith(".bench.ts")) continue;
    if (!/^[a-z][a-z0-9]*$/.test(stem)) {
      violations.push({
        file: rel,
        message: "authored file and folder names must be one lowercase word",
      });
    }
  }
}

function auditTsExports(file: string): void {
  const rel = relative(packageDir, file);
  if (testFiles.has(rel)) return;
  const source = readFileSync(file, "utf8");
  const matcher =
    /\bexport\s+(?:declare\s+)?(?:async\s+)?(?:abstract\s+)?(?:function|class|const|let|var|interface|type|enum)\s+([A-Za-z_$][\w$]*)/g;
  for (const match of source.matchAll(matcher)) {
    auditSymbol(rel, match[1], bannedTsNames);
  }
}

function auditRustPublicSymbols(file: string): void {
  const rel = relative(repoDir, file);
  const source = readFileSync(file, "utf8");
  const matcher =
    /\bpub\s+(?:\([^)]*\)\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+"[^"]+"\s+)?(?:fn|struct|enum|trait|type)\s+([A-Za-z_][A-Za-z0-9_]*)/g;
  for (const match of source.matchAll(matcher)) {
    auditSymbol(rel, match[1], bannedRustNames);
  }
}

function auditRawTimeCalls(): void {
  // TypeScript is covered by the `embedded/no-raw-time` oxlint rule, which sees member expressions
  // instead of guessing at text. Rust has no such linter here, so its one banned form stays.
  const banned = [
    { name: `${"SystemTime"}::now`, pattern: new RegExp(`\\b${"SystemTime"}::now\\s*\\(`) },
  ];
  const roots = [
    resolve(repoDir, "crates/storage/src"),
    resolve(repoDir, "crates/remote/src"),
    resolve(repoDir, "crates/node/src"),
  ];
  for (const root of roots) {
    for (const file of walk(root, isAuditedSource)) {
      if (statSync(file).isDirectory()) continue;
      const rel = relative(repoDir, file);
      if (isGeneratedPath(rel) || rawTimeAllowedFiles.has(rel)) continue;
      const source = readFileSync(file, "utf8");
      for (const rule of banned) {
        if (!rule.pattern.test(source)) continue;
        violations.push({
          file: rel,
          message: `direct ${rule.name} reads are banned; absolute time is the storage HLC`,
        });
      }
    }
  }
}

function auditOversize(): void {
  const seen = new Set<string>();
  for (const file of walk(resolve(packageDir, "src"), isAuditedSource)) {
    if (statSync(file).isDirectory()) continue;
    const rel = relative(repoDir, file);
    if (isGeneratedPath(rel)) continue;
    const source = readFileSync(file, "utf8");
    // Count newlines, not split parts: a trailing newline would otherwise read as an extra line.
    const lines = source.split("\n").length - (source.endsWith("\n") ? 1 : 0);
    const allowance = oversizeAllowance.get(rel);
    if (allowance === undefined) {
      if (lines > oversizeThreshold) {
        violations.push({
          file: rel,
          message: `${lines} lines exceeds ${oversizeThreshold}; split it, or record it in oversizeAllowance and say why`,
        });
      }
      continue;
    }
    seen.add(rel);
    if (lines > allowance) {
      violations.push({
        file: rel,
        message: `grew to ${lines} lines against an allowance of ${allowance}; the ratchet only shrinks`,
      });
    } else if (lines < allowance) {
      violations.push({
        file: rel,
        message: `is down to ${lines} lines; lower its oversizeAllowance from ${allowance} so the ratchet holds`,
      });
    }
  }
  for (const rel of oversizeAllowance.keys()) {
    if (seen.has(rel)) continue;
    violations.push({ file: rel, message: "no longer exists; drop it from oversizeAllowance" });
  }
}

/**
 * A `.ts` file at the root of `src/` is a published entrypoint and nothing else, and every
 * published entrypoint has one.
 *
 * @remarks
 * Without the bijection, `ls src/*.ts` stops being a complete listing of the package's public API,
 * and a file can sit at the root looking like a face while being implementation — which is how
 * `src/schema.ts` came to be 1,176 lines of internals while `src/tables.ts` was the real
 * `./schema` entrypoint, a trap nothing in the tree revealed.
 */
function auditEntrypointBijection(): void {
  const manifest = JSON.parse(readFileSync(resolve(packageDir, "package.json"), "utf8")) as {
    exports: Record<string, unknown>;
  };
  const declared = new Set<string>();
  for (const key of Object.keys(manifest.exports)) {
    if (componentOwnedExports.has(key)) continue;
    const stem = key.replace(/^\.\//, "");
    declared.add(stem);
    if (!existsSync(resolve(packageDir, "src", `${stem}.ts`))) {
      violations.push({
        file: `packages/embedded/src/${stem}.ts`,
        message: `is missing, but package.json exports "${key}"`,
      });
    }
  }
  for (const entry of readdirSync(resolve(packageDir, "src"))) {
    if (!entry.endsWith(".ts") || entry.endsWith(".d.ts")) continue;
    const stem = entry.slice(0, -3);
    if (declared.has(stem)) continue;
    violations.push({
      file: `packages/embedded/src/${entry}`,
      message:
        "sits at the src root but is not a package entrypoint; move it into the zone it belongs to",
    });
  }
}

/**
 * `index.ts` is the `x.ts`-versus-`x/` ambiguity in another spelling, and with the bijection above
 * it has no remaining role: a directory's public face is the root module named for it.
 */
function auditNoIndex(): void {
  for (const file of walk(resolve(packageDir, "src"), isAuditedSource)) {
    if (statSync(file).isDirectory()) continue;
    const rel = relative(repoDir, file);
    if (isGeneratedPath(rel)) continue;
    if (/(?:^|\/)index\.[^/]+$/.test(rel)) {
      violations.push({
        file: rel,
        message: "is an index file; name the module for what it holds",
      });
    }
  }
}

/**
 * A directory beside a same-named module means one thing — the file is the visible face, the
 * directory its private implementation — and only in two places: the src root, where the face is a
 * published entrypoint, and `component/`, whose layout mirrors dist paths Convex consumes.
 * Anywhere else the pair is ambiguous rather than meaningful.
 */
function auditFacePair(): void {
  const srcRoot = resolve(packageDir, "src");
  const walkDirectories = (dir: string): void => {
    const entries = readdirSync(dir, { withFileTypes: true });
    const files = new Set(
      entries
        .filter((entry) => entry.isFile() && entry.name.endsWith(".ts"))
        .map((entry) => entry.name.slice(0, -3)),
    );
    for (const entry of entries) {
      if (!entry.isDirectory()) continue;
      const child = resolve(dir, entry.name);
      const rel = relative(repoDir, child);
      const atRoot = dir === srcRoot;
      const inComponent = rel.startsWith("packages/embedded/src/component/");
      if (files.has(entry.name) && !atRoot && !inComponent) {
        violations.push({
          file: rel,
          message: `sits beside ${entry.name}.ts outside the root and component/, where the pairing has no agreed meaning`,
        });
      }
      if (!isGeneratedPath(rel)) walkDirectories(child);
    }
  };
  walkDirectories(srcRoot);
  walkDirectories(resolve(packageDir, "tests"));
}

function auditVersionedNames(): void {
  const roots = [
    resolve(packageDir, "src"),
    resolve(packageDir, "tests"),
    resolve(packageDir, "scripts"),
    resolve(repoDir, "convex"),
    resolve(repoDir, "demos/browser/vite/src"),
    resolve(repoDir, "crates/storage/src"),
    resolve(repoDir, "crates/remote/src"),
    resolve(repoDir, "crates/node/src"),
    resolve(repoDir, "packages/convex-crdt/src"),
    resolve(repoDir, "packages/convex-crdt/tests"),
    resolve(repoDir, "crates/convex-crdt/src"),
    resolve(repoDir, "crates/convex-crdt/tests"),
    resolve(repoDir, "protocol"),
  ];
  // Two shapes, because only the leading form was caught and the trailing form reappeared: a
  // version before a name, and a version after one. A SCREAMING_CASE constant naming a wire format
  // keeps its version, which is data rather than a design name.
  const pattern = /\b(?:embedded)?[vV]\d+[A-Z_][A-Za-z0-9_]*\b|\b[A-Z][A-Za-z0-9]+V\d+\b/g;
  for (const root of roots) {
    for (const file of walk(root, isAuditedName)) {
      if (statSync(file).isDirectory()) continue;
      const rel = relative(repoDir, file);
      if (isGeneratedPath(rel)) continue;
      const source = readFileSync(file, "utf8");
      for (const match of source.matchAll(pattern)) {
        violations.push({
          file: rel,
          message: `implementation name "${match[0]}" contains a design version; use the stable domain name`,
        });
      }
    }
  }
}

function auditDeprecatedTerms(): void {
  const roots = [
    resolve(packageDir, "src"),
    resolve(packageDir, "tests"),
    resolve(packageDir, "scripts"),
    resolve(repoDir, "convex"),
    resolve(repoDir, "demos/browser/vite/src"),
    resolve(repoDir, "crates/storage/src"),
    resolve(repoDir, "crates/remote/src"),
    resolve(repoDir, "crates/node/src"),
  ];
  const terms = [
    // The physical `__embedded_bootstrap` table and its v1 record names are a frozen on-disk ABI.
    // Keep that compatibility vocabulary out of this source-symbol deprecation list.
    deprecated("remote_" + "push_settle", "use remote_settlement_write"),
    deprecated("remote_" + "pull_page", "use remote_page_write"),
    deprecated("remote_" + "settlement_ack", "use remote_receipt"),
    deprecated("remote_" + "read_cursor", "use remote_cursor_read"),
    deprecated("remote_" + "write_cursor", "use remote_cursor_write"),
    deprecated("commitOne" + "Upsert", "use commitOneDocWrite"),
    deprecated("exact" + "ScanBounds", "use hasExactBounds"),
    deprecated("schedule_" + "due_read", "use schedule_lease_read"),
    deprecated("cleanup" + "Follower", "use followerDelete"),
    deprecated("pruneArtifact" + "Copies", "use artifactCopyDelete"),
    deprecated("replay" + "Sweep", "use replayDelete"),
    deprecated("EmbeddedData" + "Upsert", "use EmbeddedDataWrite"),
  ];
  for (const root of roots) {
    for (const file of walk(root, isAuditedSource)) {
      if (statSync(file).isDirectory()) continue;
      const rel = relative(repoDir, file);
      if (isGeneratedPath(rel)) continue;
      const source = readFileSync(file, "utf8");
      for (const term of terms) {
        for (const match of source.matchAll(term.pattern)) {
          violations.push({
            file: rel,
            message: `deprecated term "${match[0]}"; ${term.replacement}`,
          });
        }
      }
    }
  }
}

/**
 * Binds `AGENTS.md` to the checkers that refuse a violation of it, in all four directions: an
 * anchor with no registry entry, a registry tag that resolves to nothing, a `law:` tag in the tree
 * naming an unregistered law, and a registry entry with no anchor.
 *
 * This asserts linkage and existence only. It must never run a check or judge behaviour — a linkage
 * audit that graded behaviour could certify a bug, which is the failure mode the registry exists to
 * close. Only anchors are read from `AGENTS.md`; the gaps *between* them are {@link auditLawProse}'s
 * concern, and nothing here reads the document's headings or its prose.
 */
function auditLaws(): void {
  // The tag spelling is assembled rather than written, so this file does not read as a tag site to
  // the stray-tag direction below, which scans `scripts` along with `src`, `tests`, and `crates`.
  const tag = `${"law"}:`;
  const anchorPattern = new RegExp(`<!--\\s*${tag}([a-z0-9][a-z0-9-]*)\\s*-->`, "g");
  const tagPattern = new RegExp(`\\b${tag}([a-z0-9][a-z0-9-]*)`, "g");
  const agents = relative(repoDir, lawDocument);

  const anchors = new Map<string, number>();
  for (const match of readFileSync(lawDocument, "utf8").matchAll(anchorPattern)) {
    anchors.set(match[1], (anchors.get(match[1]) ?? 0) + 1);
  }
  for (const [id, count] of anchors) {
    if (count > 1) {
      violations.push({ file: agents, message: `law "${id}" is anchored ${count} times` });
    }
  }

  const registered = new Set<string>();
  for (const law of laws) {
    if (registered.has(law.id)) {
      violations.push({ file: lawRegistry, message: `law "${law.id}" is registered twice` });
    }
    registered.add(law.id);
    const unbound = law.class === "unchecked" || law.class === "prose";
    if (unbound && law.checks.length > 0) {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" is ${law.class} but lists checks; drop them or classify it by the checker`,
      });
    }
    if (!unbound && law.checks.length === 0) {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" is ${law.class} but names no check; name the tag that binds it, or mark it unchecked with a reason`,
      });
    }
    const covers = law.covers ?? [];
    const uncovered = law.uncovered ?? "";
    if (covers.length > 0 && law.class !== "unchecked") {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" is ${law.class} and lists covers; partial coverage is a shape only an unchecked law takes`,
      });
    }
    if (covers.length > 0 && uncovered === "") {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" lists covers but names no uncovered residue; say what those checkers leave unrefused`,
      });
    }
    if (uncovered !== "" && covers.length === 0) {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" names an uncovered residue but no cover; a law nothing refuses carries a reason instead`,
      });
    }
    if (uncovered.length > residueLimit) {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" states its residue in ${uncovered.length} characters, past ${residueLimit}; shorten it, or split the law whose residue will not fit`,
      });
    }
    if (covers.length > 0 && (law.reason ?? "") !== "") {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" carries a reason beside its covers; a partially covered law says what is covered in covers and what is not in uncovered`,
      });
    }
    if (law.class === "unchecked" && covers.length === 0 && (law.reason ?? "") === "") {
      violations.push({
        file: lawRegistry,
        message: `law "${law.id}" is unchecked without a reason; an unchecked law is a reviewed confession, never a silence`,
      });
    }
  }

  for (const id of anchors.keys()) {
    if (registered.has(id)) continue;
    violations.push({
      file: agents,
      message: `law "${id}" is anchored but not registered in ${lawRegistry}`,
    });
  }
  for (const law of laws) {
    if (anchors.has(law.id)) continue;
    violations.push({
      file: lawRegistry,
      message: `law "${law.id}" is registered but anchored nowhere in ${agents}`,
    });
  }

  const corpus = [...lawCorpus()];
  for (const law of laws) {
    for (const [field, tags] of [
      ["check", law.checks],
      ["cover", law.covers ?? []],
    ] as const) {
      for (const tag of tags) {
        if (corpus.some((entry) => entry.source.includes(tag))) continue;
        violations.push({
          file: lawRegistry,
          message: `law "${law.id}" names ${field} "${tag}", which occurs nowhere under src, tests, scripts, or crates`,
        });
      }
    }
  }
  for (const entry of corpus) {
    for (const match of entry.source.matchAll(tagPattern)) {
      if (registered.has(match[1])) continue;
      violations.push({
        file: entry.file,
        message: `${tag}${match[1]} names no law registered in ${lawRegistry}`,
      });
    }
  }
}

/**
 * Refuses a normative passage in `AGENTS.md` that closes with no `law:` anchor.
 *
 * @remarks
 * {@link auditLaws} enumerates anchors, so it is total over the laws that exist and blind to the
 * one that does not. A passage carrying no anchor is worse than unregistered: a law's prose runs
 * from the previous HTML comment to its own anchor, so the passage is swallowed by the law below it
 * and the registry reports it as covered. That is how the `EMBEDDED_ERROR_CODES` rule sat unlisted
 * while every count said the index was complete.
 *
 * Seeing a gap means reading the region between anchors, which {@link auditLaws} deliberately does
 * not do, and the reason it does not is sound: an audit keyed to headings, to section order, or to
 * what a sentence says breaks on every ordinary edit, and a document that is expensive to edit stops
 * being improved. The line this draws is that it reads block *boundaries* and never block
 * *content*. A boundary here is what a Markdown renderer already treats as one — a blank line, a
 * list marker, a fence delimiter, a leading `|`, a leading `#`. Rewording a law, reflowing it,
 * lengthening it, moving it between sections, renaming a heading: none of those move a boundary, so
 * none of them fail. Adding a paragraph or a bullet does, and that is exactly the edit that owes an
 * anchor. The price of a new normative passage is one anchor and one registry entry; the price of
 * every other edit is nothing.
 *
 * The region it reads is derived from the anchors themselves rather than from the document's shape:
 * it starts where the first anchor's own prose starts and ends at the last anchor, by the same slice
 * `lawText` takes in `tests/unit/gate.ts` and `tests/unit/layout.ts`. So the `## Findings` section
 * placed after the final anchor stays outside by construction, which is what that placement is for.
 *
 * What it cannot see is recorded on `law:anchor-coverage`: two directives inside one paragraph read
 * as one unit, and a rule stated in a heading, a table cell, or a code block is invisible. A table
 * or fenced block is checked only for standing after an anchored passage, since it is that
 * passage's exhibit — note that this makes it the exhibit of the anchor *before* it, while
 * `lawText` slices it into the law *after* it.
 */
function auditLawProse(): void {
  const tag = `${"law"}:`;
  const anchorPattern = new RegExp(`<!--\\s*${tag}([a-z0-9][a-z0-9-]*)\\s*-->`, "g");
  const anchorInLine = new RegExp(`<!--\\s*${tag}[a-z0-9][a-z0-9-]*\\s*-->`);
  const agents = relative(repoDir, lawDocument);
  const source = readFileSync(lawDocument, "utf8");
  const matches = [...source.matchAll(anchorPattern)];
  if (matches.length === 0) return;

  const opening = source.lastIndexOf("-->", matches[0].index - 1);
  const regionStart = opening < 0 ? 0 : opening + 3;
  const final = matches[matches.length - 1];
  const region = source.slice(regionStart, final.index + final[0].length);
  const offset = source.slice(0, regionStart).split("\n").length;

  type Unit = { line: number; lines: string[] };
  const units: Unit[] = [];
  const lines = region.split("\n");
  const listItem = /^\s{0,3}(?:[-*+]|\d+[.)])\s/;
  const delimiter = /^\s*(?:```|~~~)/;
  let current: Unit | undefined;
  let fenced = false;
  const open = (index: number): Unit => {
    const unit = { line: offset + index, lines: [] as string[] };
    units.push(unit);
    return unit;
  };
  for (const [index, line] of lines.entries()) {
    if (fenced) {
      current?.lines.push(line);
      if (delimiter.test(line)) {
        fenced = false;
        current = undefined;
      }
      continue;
    }
    if (delimiter.test(line)) {
      current = open(index);
      current.lines.push(line);
      fenced = true;
      continue;
    }
    if (line.trim() === "") {
      current = undefined;
      continue;
    }
    if (current && listItem.test(line)) current = undefined;
    current ??= open(index);
    current.lines.push(line);
    if (anchorInLine.test(line)) current = undefined;
  }

  let counted = 0;
  let cursor = 0;
  const anchored = matches.map((match) => {
    for (; cursor < match.index; cursor += 1) {
      if (source[cursor] === "\n") counted += 1;
    }
    return { line: counted + 1, id: match[1] };
  });

  const closes = (unit: Unit): boolean =>
    anchorInLine.test(unit.lines[unit.lines.length - 1] ?? "");
  const owner = (unit: Unit): string => {
    const last = unit.line + unit.lines.length - 1;
    return anchored.find(({ line }) => line >= last)?.id ?? final[1];
  };

  const holes = new Map<string, Unit[]>();
  for (const [index, unit] of units.entries()) {
    const first = unit.lines[0] ?? "";
    if (/^\s{0,3}#{1,6}\s/.test(first)) continue;
    if (delimiter.test(first) || unit.lines.every((line) => /^\s*\|/.test(line))) {
      const before = units[index - 1];
      if (before && closes(before)) continue;
      violations.push({
        file: agents,
        message: `${agents}:${unit.line} stands after no anchored passage; a table or fenced block is the exhibit of the passage above it`,
      });
      continue;
    }
    if (closes(unit)) continue;
    const id = owner(unit);
    holes.set(id, [...(holes.get(id) ?? []), unit]);
  }

  for (const [id, unanchored] of holes) {
    const allowed = unanchoredAllowance.get(id) ?? 0;
    if (unanchored.length <= allowed) continue;
    for (const unit of unanchored) {
      violations.push({
        file: agents,
        message: `${agents}:${unit.line} is not closed by a law anchor; a passage with none is read as part of the next law down, so it reads as covered — anchor it and register it`,
      });
    }
  }
  for (const [id, allowed] of unanchoredAllowance) {
    const found = holes.get(id)?.length ?? 0;
    if (found >= allowed) continue;
    violations.push({
      file: lawStyle,
      message: `unanchoredAllowance grants law "${id}" ${allowed} unanchored passages but it now holds ${found}; lower the entry to ${found}, or drop it`,
    });
  }
}

function* lawCorpus(): Generator<{ file: string; source: string }> {
  const roots = [
    resolve(packageDir, "src"),
    resolve(packageDir, "tests"),
    resolve(packageDir, "scripts"),
    resolve(repoDir, "crates/compactor/src"),
    resolve(repoDir, "crates/mobile/src"),
    resolve(repoDir, "crates/node/src"),
    resolve(repoDir, "crates/remote/src"),
    resolve(repoDir, "crates/storage/src"),
    resolve(repoDir, "crates/storage/tests"),
    // The CRDT reference corpus is law evidence, and a registry blind to the package that executes
    // those laws reports every one of them as unchecked. The `reference` class is what keeps that
    // visibility from becoming a claim of gate-lane coverage.
    resolve(repoDir, "packages/convex-crdt/src"),
    resolve(repoDir, "packages/convex-crdt/tests"),
    resolve(repoDir, "crates/convex-crdt/src"),
    resolve(repoDir, "crates/convex-crdt/tests"),
  ];
  for (const root of roots) {
    for (const file of walk(root, isAuditedSource)) {
      if (statSync(file).isDirectory()) continue;
      const rel = relative(repoDir, file);
      const packageRel = relative(packageDir, file);
      if (rel === lawRegistry) continue;
      if (!packageRel.startsWith("..") && isGeneratedPath(packageRel)) continue;
      yield { file: rel, source: readFileSync(file, "utf8") };
    }
  }
}

function deprecated(name: string, replacement: string): { pattern: RegExp; replacement: string } {
  return { pattern: new RegExp(`\\b${name}\\b`, "g"), replacement };
}

function auditSymbol(file: string, name: string, banned: BannedName[]): void {
  if (nativePlatformSymbols.has(name)) return;
  for (const rule of banned) {
    if (rule.pattern.test(name)) {
      violations.push({
        file,
        message: `exported/public symbol "${name}" violates the verb lexicon; ${rule.replacement}`,
      });
    }
  }
}

function* walk(root: string, include: (path: string) => boolean): Generator<string> {
  const name = basename(root);
  if (name.startsWith(".") || generatedDirs.has(name)) return;
  const stats = statSync(root);
  if (stats.isDirectory()) {
    yield root;
    for (const child of readdirSync(root)) {
      yield* walk(join(root, child), include);
    }
    return;
  }
  if (include(root)) yield root;
}

function fileStem(name: string): string {
  if (name.endsWith(".d.ts")) return name.slice(0, -".d.ts".length);
  const ext = extname(name);
  return ext ? name.slice(0, -ext.length) : name;
}

function isAuditedSource(path: string): boolean {
  return /\.(?:[cm]?[jt]sx?|rs)$/.test(path);
}

/** Adds the documents that declare names to the source that implements them. */
function isAuditedName(path: string): boolean {
  return isAuditedSource(path) || path.endsWith(".md");
}

function isGeneratedPath(path: string): boolean {
  return (
    [...generatedPaths].some(
      (generated) => path === generated || path.startsWith(`${generated}/`),
    ) || path.split("/").some((segment) => segment.startsWith(".") || generatedDirs.has(segment))
  );
}
