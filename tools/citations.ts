// Fails when the documentation cites what the tree does not hold: a link names a file or directory
// relative to its page, or a docs page by its site slug (`/features/guarantees`), and a code block
// after `<!-- sample: path -->` appears verbatim in that file. The agent harness (AGENTS.md and
// the skills this repository writes, not those `skills-lock.json` installs) is held to its
// backticked repository paths too, since an agent follows them. Every tracked text file is held
// to its citations of the spec and the engineering rules (`docs/spec/sync/pages.yaml, Held`), and a
// page of either to its own (`sync/pages.yaml, Held`): the file must exist and hold each rule named.
// A YAML spec rule's `from` must name rules that exist, and no rule may follow from itself through
// them. Every rule is live: code cites it, a product check exercises it (`checked`, each a check
// `packages/embedded/bench/run.ts` runs), a Lean declaration models it (`lean`, each one a file under
// `lean/` declares), or a live rule follows from it or cites it. The governed code's comments are
// citations or the other markers `tools/spec/comments.ts` decodes; prose is held per area, and the
// dead rules and unknown checks main held when the gate began, to `tools/spec/baseline.json`, which
// may only shrink. `--baseline` writes it from the tree; `--report` prints, without failing, the
// YAML rules that are axioms, that no code cites and that no product check exercises, and the counts.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { extname, posix } from "node:path";
import { Source } from "./spec/comments.ts";
import { Citations, Library, Sources } from "./spec/spec.ts";

const SITE = "docs/content/";
const SPEC = "docs/spec/";
const ENGINEERING = "docs/engineering/";
const BASELINE = "tools/spec/baseline.json";
const BENCH = "packages/embedded/bench/run.ts";
const TEXT = new Set([
  ".md",
  ".kts",
  ".ts",
  ".tsx",
  ".rs",
  ".toml",
  ".yml",
  ".yaml",
  ".swift",
  ".kt",
  ".cpp",
  ".hpp",
  ".h",
  ".mm",
]);
const SKILLS = ".agents/skills/";
const LINK = /\]\((?!https?:|mailto:|#)([^)#\s]+)(?:#[^)]*)?\)/g;
const SAMPLE = /<!-- sample: (\S+) -->\s*```[a-z]*\n(.*?)```/gs;
const ROOTED =
  /`((?:packages|crates|scripts|demos|docs|\.agents|\.claude|\.codex|\.ast-grep)\/[^`\s*<>{}|]*)`/g;

process.chdir(new URL("..", import.meta.url).pathname);
const markdown = (dir: string): string[] =>
  readdirSync(dir, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith(".md"))
    .map((path) => dir + path);
const lock: unknown = JSON.parse(readFileSync("skills-lock.json", "utf8"));
const installed =
  typeof lock === "object" && lock !== null && "skills" in lock && typeof lock.skills === "object"
    ? Object.keys(lock.skills ?? {})
    : [];
const harness = [
  "AGENTS.md",
  ...readdirSync(SKILLS)
    .filter((name) => !installed.includes(name))
    .map((name) => `${SKILLS}${name}/SKILL.md`),
];
const pages = [
  ...markdown(SITE),
  ...markdown(ENGINEERING),
  ...markdown(SPEC),
  ...harness,
  "docs/AGENTS.md",
  "README.md",
].sort();

const found: string[] = [];
for (const page of pages) {
  const text = readFileSync(page, "utf8");
  for (const [, target] of text.matchAll(LINK)) {
    const path = target.startsWith("/")
      ? `${SITE}${target.replace(/^\/+|\/+$/g, "")}.md`
      : posix.normalize(posix.join(posix.dirname(page), target));
    if (!existsSync(path)) found.push(`${page}: link \`${target}\` names no file or directory`);
  }
  for (const [, path, code] of text.matchAll(SAMPLE)) {
    if (!existsSync(path) || !readFileSync(path, "utf8").includes(code)) {
      found.push(`${page}: a sample is not verbatim in \`${path}\``);
    }
  }
  if (!harness.includes(page)) continue;
  for (const [, cited] of text.matchAll(ROOTED)) {
    if (!existsSync(cited.replace(/:\d+$/, ""))) {
      found.push(`${page}: \`${cited}\` names no file or directory`);
    }
  }
}
const library = new Library(".");
const all = execFileSync("jj", ["file", "list"], { encoding: "utf8" }).split("\n");
const tracked = all.filter((path) => TEXT.has(extname(path)) && existsSync(path));
const IMPORT = /import type \{([^}]*)\} from "([^"]*docs\/spec\/[^"]*\.(?:yaml|md))"/g;
// What code, pages, benches and Lean files cite, as `spec/sync/pages.yaml#Held`.
const cited = new Set<string>();
const prose = new Map<string, number>();
// Lean files are read for what they cite, which keeps a rule live, and not held to it: `lean/` is
// not this gate's to fix.
let modelled = 0;
const misread: string[] = [];
for (const file of tracked) {
  const text = readFileSync(file, "utf8");
  const relative = file.startsWith(SPEC) || file.startsWith(ENGINEERING);
  for (const citation of new Citations(text, relative).found) {
    const problem = library.check(citation);
    if (problem !== undefined) found.push(`${file}: ${problem}`);
    else if (!relative && citation.rule !== undefined) {
      cited.add(`${citation.file}#${citation.rule}`);
    }
  }
  if (relative) continue;
  for (const [, names = "", specifier = ""] of text.matchAll(IMPORT)) {
    const target = posix.relative(
      "docs",
      posix.normalize(posix.join(posix.dirname(file), specifier)),
    );
    for (const name of names.split(",")) cited.add(`${target}#${name.trim().split(/\s/)[0]}`);
  }
  const source = new Source(file, text);
  const area = source.area;
  if (area === undefined) continue;
  let lines = prose.get(area) ?? 0;
  for (const comment of source.comments) if (comment.marker === undefined) lines += comment.lines;
  prose.set(area, lines);
}
// A rule's key in the graph of `from`: its file under `docs/` and its id, `spec/sync/pages.yaml#Held`.
const graph = new Map<string, string[]>();
for (const file of tracked.filter(
  (path) => (path.startsWith(SPEC) || path.startsWith(ENGINEERING)) && path.endsWith(".yaml"),
)) {
  const spec = library.spec(file.slice("docs/".length));
  for (const rule of spec?.rules ?? []) {
    const edges: string[] = [];
    for (const source of rule.from ?? []) {
      const [path, id] = Sources.split(source.name);
      const target = path === undefined ? file : (Sources.file(".", path) ?? `${SPEC}${path}.yaml`);
      const cited = { file: target.slice("docs/".length), rule: id, start: 0, length: 0 };
      const problem = library.check(cited);
      if (problem === undefined) edges.push(`${cited.file}#${id}`);
      else found.push(`${file}: ${rule.id} follows from ${source.name}, which ${problem}`);
    }
    graph.set(`${file.slice("docs/".length)}#${rule.id}`, edges);
  }
}
const done = new Set<string>();
const walk = (key: string, path: string[]): void => {
  if (path.includes(key)) {
    found.push(
      `${SPEC}: a rule follows from itself: ${[...path.slice(path.indexOf(key)), key].join(" from ")}`,
    );
    return;
  }
  if (done.has(key)) return;
  for (const next of graph.get(key) ?? []) walk(next, [...path, key]);
  done.add(key);
};
for (const key of graph.keys()) walk(key, []);
// The checks the bench runs (`--workloads`), which a rule's `checked` names.
const checks = new Set(
  [...readFileSync(BENCH, "utf8").matchAll(/^const (?:CHECKS|BROWSER_CHECKS) = \[([^\]]*)\]/gm)]
    .flatMap(([, list = ""]) => [...list.matchAll(/"([^"]+)"/g)])
    .map(([, name = ""]) => name),
);
// Every declaration a Lean file under `lean/` makes, qualified by its namespaces, and each
// constructor of an inductive under it.
const declared = new Set<string>();
const DECLARATION =
  /^(?:@\[[^\]]*\]\s*)?(?:(?:private|protected|noncomputable|partial|unsafe|nonrec)\s+)*(theorem|lemma|def|abbrev|inductive|structure|class|instance|opaque|axiom)\s+([^\s:({[]+)/;
for (const file of all.filter((path) => path.startsWith("lean/") && path.endsWith(".lean"))) {
  const scopes: Array<string | undefined> = [];
  let inductive: string | undefined;
  let depth = 0;
  const text = readFileSync(file, "utf8");
  for (const citation of new Citations(text).found) {
    const problem = library.check(citation);
    if (problem !== undefined) misread.push(`${file}: ${problem}`);
    else if (citation.rule !== undefined) {
      cited.add(`${citation.file}#${citation.rule}`);
      modelled++;
    }
  }
  for (const line of text.split("\n")) {
    depth += (line.match(/\/-/g) ?? []).length - (line.match(/-\//g) ?? []).length;
    if (depth > 0 || line.trimStart().startsWith("-/")) continue;
    const prefix = scopes.filter((scope) => scope !== undefined).join(".");
    const qualify = (name: string): string =>
      name.startsWith("_root_.") ? name.slice(7) : prefix === "" ? name : `${prefix}.${name}`;
    const opened = /^namespace\s+(\S+)/.exec(line);
    const section = /^(?:section|noncomputable section)\b/.test(line);
    const declaration = DECLARATION.exec(line);
    const constructor = /^\s+\|\s*([A-Za-z_][A-Za-z0-9_']*)/.exec(line);
    if (opened !== null) scopes.push(opened[1]);
    else if (section) scopes.push(undefined);
    else if (/^end\b/.test(line)) scopes.pop();
    else if (declaration !== null) {
      const name = qualify(declaration[2] ?? "");
      declared.add(name);
      inductive =
        declaration[1] === "inductive" || declaration[1] === "structure" ? name : undefined;
    } else if (constructor !== null && inductive !== undefined) {
      declared.add(`${inductive}.${constructor[1]}`);
    } else if (/^\S/.test(line)) inductive = undefined;
  }
}
// Every rule of the spec and the engineering rules but the principles and a Markdown file's title,
// with the rules it follows from or cites.
const premises = new Map<string, string[]>();
const live = new Set<string>();
const unknown: string[] = [];
let linked = 0;
for (const file of tracked.filter(
  (path) =>
    (path.startsWith(SPEC) || path.startsWith(ENGINEERING)) &&
    /\.(?:yaml|md)$/.test(path) &&
    path !== `${SPEC}index.md` &&
    path !== `${SPEC}principles.yaml`,
)) {
  const key = file.slice("docs/".length);
  for (const rule of library.spec(key)?.rules ?? []) {
    if (file.endsWith(".md") && rule.id === Citations.title(file)) continue;
    const id = `${key}#${rule.id}`;
    const edges = [...(graph.get(id) ?? [])];
    for (const citation of new Citations(rule.doc, true).found) {
      if (citation.rule !== undefined) edges.push(`${citation.file}#${citation.rule}`);
    }
    premises.set(id, edges);
    for (const name of rule.checked) {
      if (!checks.has(name)) unknown.push(`${id}: ${name}`);
    }
    for (const name of rule.lean) {
      linked++;
      if (!declared.has(name)) {
        found.push(`${file}: ${rule.id} names \`${name}\`, which no file under lean/ declares`);
      }
    }
    if (cited.has(id) || rule.checked.length > 0 || rule.lean.length > 0) live.add(id);
  }
}
const reached = [...live];
for (let next = reached.pop(); next !== undefined; next = reached.pop()) {
  for (const premise of premises.get(next) ?? []) {
    if (!live.has(premise)) {
      live.add(premise);
      reached.push(premise);
    }
  }
}
const dead = [...premises.keys()].filter((key) => !live.has(key)).sort();
const counted = Object.fromEntries([...prose].sort(([a], [b]) => a.localeCompare(b)));
if (process.argv.includes("--baseline")) {
  writeFileSync(
    BASELINE,
    `${JSON.stringify({ prose: counted, dead, unknown: unknown.toSorted() }, null, 2)}\n`,
  );
}
const baseline: unknown = JSON.parse(readFileSync(BASELINE, "utf8"));
const held = (name: string): unknown =>
  typeof baseline === "object" && baseline !== null ? Reflect.get(baseline, name) : undefined;
const heldProse = held("prose");
const heldDead = held("dead");
const heldUnknown = held("unknown");
const limit = (area: string): number => {
  const value =
    typeof heldProse === "object" && heldProse !== null ? Reflect.get(heldProse, area) : 0;
  return typeof value === "number" ? value : 0;
};
const listed = (list: unknown): Set<string> =>
  new Set(Array.isArray(list) ? list.filter((item) => typeof item === "string") : []);
const deadBefore = listed(heldDead);
const unknownBefore = listed(heldUnknown);
const lowered: string[] = [];
for (const [area, lines] of prose) {
  if (lines > limit(area)) {
    found.push(
      `${area}: ${lines} lines of prose comments, ${BASELINE} holds ${limit(area)}; a comment there is a citation of the rule it states, or goes (\`node tools/spec/comments.ts --list ${area}\` lists them)`,
    );
  } else if (lines < limit(area)) lowered.push(`${area} ${limit(area)} → ${lines}`);
}
for (const key of dead) {
  if (!deadBefore.has(key)) {
    found.push(
      `docs/${key.replace("#", ": ")} is dead: no code cites it, no product check exercises it, no Lean declaration models it, and no live rule follows from it or cites it; cite it where the code keeps it, or delete it`,
    );
  }
}
for (const entry of unknown) {
  if (!unknownBefore.has(entry)) {
    const [rule = "", name = ""] = entry.split(": ");
    found.push(`docs/${rule.replace("#", ": ")} checks \`${name}\`, which ${BENCH} does not run`);
  }
}
const stale = [
  ...[...deadBefore].filter((key) => !dead.includes(key)),
  ...[...unknownBefore].filter((entry) => !unknown.includes(entry)),
];
if (lowered.length + stale.length > 0 && !process.argv.includes("--baseline")) {
  process.stdout.write(
    `${BASELINE} can shrink (\`node tools/citations.ts --baseline\`): ${[...lowered, ...stale].join("; ")}\n`,
  );
}
if (process.argv.includes("--report")) {
  const rules = [...graph.keys()].filter((key) => !key.startsWith("spec/principles.yaml#"));
  const axioms = rules.filter((key) => graph.get(key)?.length === 0);
  const uncited = rules.filter((key) => !cited.has(key));
  const unchecked = rules.filter((key) => {
    const [file = "", id] = key.split("#");
    return library.spec(file)?.rules.find((rule) => rule.id === id)?.checked.length === 0;
  });
  process.stdout.write(
    [
      `${rules.length} YAML rules, ${axioms.length} axioms: ${axioms.join(" ")}`,
      `${uncited.length} cited by no code: ${uncited.join(" ")}`,
      `${unchecked.length} exercised by no product check: ${unchecked.join(" ")}`,
      `${[...prose.values()].reduce((sum, lines) => sum + lines, 0)} lines of prose comments: ${Object.entries(
        counted,
      )
        .map(([area, lines]) => `${area} ${lines}`)
        .join(", ")}`,
      `${premises.size} rules, ${dead.length} dead: ${dead.join(" ")}`,
      `${unknown.length} checks named that the bench does not run: ${unknown.join(", ")}`,
      `${linked} Lean links in \`lean\` fields, ${modelled} citations in Lean files, ${declared.size} Lean declarations; ${misread.length} Lean citations name nothing: ${misread.join("; ")}`,
    ].join("\n\n") + "\n",
  );
}
if (found.length > 0) {
  process.stderr.write(`${found.join("\n")}\n`);
  process.exitCode = 1;
}
