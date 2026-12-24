// Fails when the documentation cites what the tree does not hold: a link names a file or directory
// relative to its page (`../features/guarantees.md`), never a site path (`/features/guarantees`),
// which GitHub resolves from the repository root, and a code block
// after `<!-- sample: path -->` appears verbatim in that file. The agent harness (AGENTS.md and
// the skills this repository writes, not those `skills-lock.json` installs) is held to its
// backticked repository paths too, and its file names to a tracked file that ends so, since an
// agent follows them. Every skill, installed or not, has
// front matter that parses and names it, or no agent loads it. Every tracked text file is held
// to its citations of the spec and the engineering rules (`docs/spec/sync/pages.yaml, Held`), and a
// page of either to its own (`sync/pages.yaml, Held`): the file must exist and hold each rule named.
// A YAML spec rule's `from` must name rules that exist, and no rule may follow from itself through
// them. Every rule is live: code cites it, a gate row exercises it (`checked`, each a row
// `packages/embedded/bench/run.ts` runs), a Lean declaration models it (`lean`, each one a file under
// `lean/` declares), or a live rule follows from it or cites it. The governed code's comments are
// citations or the other markers `tools/spec/comments.ts` decodes; prose is held per area, and the
// dead rules and unknown checks main held when the gate began, to `tools/spec/baseline.json`, which
// may only shrink. `--baseline` writes it from the tree; `--report` prints, without failing, the
// YAML rules that are axioms, that no code cites and that no gate row exercises, and the counts.
// Every table the component's schema declares is written and read by its code.
import { execFile, execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { extname, posix } from "node:path";
import { type Declared, Declarations } from "./spec/bound.ts";
import { Machine } from "./spec/machine.ts";
import { Source } from "./spec/comments.ts";
import { Citations, Front, Library, Sources } from "./spec/spec.ts";

const SITE = "docs/content/";
const SPEC = "docs/spec/";
const ENGINEERING = "docs/engineering/";
const BASELINE = "tools/spec/baseline.json";
const BENCH = "packages/embedded/bench/run.ts";
const COMPONENT = "packages/embedded/src/component/";
const SCHEMA = `${COMPONENT}schema.ts`;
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
const LINK = /\]\((?!https?:|mailto:|#)([^)#\s]+)(?:#([^)\s]*))?\)/g;
const SAMPLE = /<!-- sample: (\S+) -->\s*```[a-z]*\n(.*?)```/gs;
const NAMED =
  /`((?:[\w.@-]+\/)*[\w.-]+\.(?:rs|ts|tsx|swift|kt|cpp|hpp|mm|lean|yaml|md|toml|json))`/g;
const ROOTED =
  /`((?:packages|crates|scripts|demos|docs|\.agents|\.claude|\.codex|\.ast-grep)\/[^`\s*<>{}|]*)`/g;

process.chdir(new URL("..", import.meta.url).pathname);
// docs/spec/principles.yaml, Explicit: the shapes the `explicit-state*` rules report, read while the
// rest of the gate runs.
const explicit = new Promise<string>((done, failed) => {
  execFile(
    "node_modules/.bin/ast-grep",
    ["scan", "--filter", "^explicit-state", "--json=compact", "crates", "packages", "demos"],
    { encoding: "utf8", maxBuffer: 1 << 28 },
    (error, out) => (error === null ? done(out) : failed(error)),
  );
});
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

// The anchors a Markdown page's headings get, as the docs engine and GitHub slug them: the heading's
// text lowercased, apostrophes dropped, every other run of non-alphanumerics one `-`, a repeat
// suffixed `-1`, `-2`.
const anchors = (page: string): Set<string> => {
  const seen = new Set<string>();
  let fenced = false;
  for (const line of readFileSync(page, "utf8").split("\n")) {
    if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
    const heading = fenced ? null : /^#{1,6}\s+(.*?)\s*#*\s*$/.exec(line);
    if (heading === null) continue;
    const base =
      (heading[1] ?? "")
        .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
        .replace(/[`*]/g, "")
        .toLowerCase()
        .replace(/['’]/gu, "")
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-|-$/g, "") || "section";
    let id = base;
    for (let n = 1; seen.has(id); n++) id = `${base}-${n}`;
    seen.add(id);
  }
  return seen;
};

const found: string[] = [];
const all = execFileSync("jj", ["file", "list"], { encoding: "utf8" }).split("\n");
for (const name of readdirSync(SKILLS)) {
  const file = `${SKILLS}${name}/SKILL.md`;
  for (const problem of Front.decode(readFileSync(file, "utf8"))) {
    found.push(`${file}: front matter: ${problem}`);
  }
}
for (const page of pages) {
  const text = readFileSync(page, "utf8");
  for (const [, target, fragment] of text.matchAll(LINK)) {
    if (target.startsWith("/")) {
      found.push(
        `${page}: link \`${target}\` is rooted, which GitHub resolves from the repository root: name the file relative to this page`,
      );
      continue;
    }
    const path = posix.normalize(posix.join(posix.dirname(page), target));
    if (!existsSync(path)) found.push(`${page}: link \`${target}\` names no file or directory`);
    else if (fragment && path.endsWith(".md") && !anchors(path).has(fragment)) {
      found.push(`${page}: link \`${target}#${fragment}\` names no heading of \`${path}\``);
    }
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
  for (const [, named = ""] of text.matchAll(NAMED)) {
    if (!existsSync(named) && !all.some((path) => path === named || path.endsWith(`/${named}`))) {
      found.push(`${page}: \`${named}\` names no tracked file`);
    }
  }
}
const library = new Library(".");
const tracked = all.filter((path) => TEXT.has(extname(path)) && existsSync(path));
const IMPORT = /import type \{([^}]*)\} from "([^"]*docs\/spec\/[^"]*\.(?:yaml|md))"/g;
const CODE = /\.(?:rs|ts|tsx|swift|kt)$/;
// Every rule that declares a machine, as `spec/storage/lifecycle.yaml#Lifecycle`.
const machines = new Set<string>();
for (const file of tracked.filter((path) => path.startsWith(SPEC) && path.endsWith(".yaml"))) {
  const key = file.slice("docs/".length);
  const spec = library.spec(key);
  for (const rule of spec?.rules ?? [])
    if (rule.machine !== undefined) machines.add(`${key}#${rule.id}`);
  const text = readFileSync(file, "utf8");
  for (const problem of spec?.problems ?? []) {
    if (problem.code === 14) {
      found.push(
        `${file}:${text.slice(0, problem.start).split("\n").length}: ${problem.messageText}`,
      );
    }
  }
}
// Each citation of a machine in code: its file, the line it is on, and the machine.
const binds: Array<{ file: string; line: number; key: string }> = [];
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
      const key = `${citation.file}#${citation.rule}`;
      cited.add(key);
      if (CODE.test(file) && machines.has(key)) {
        binds.push({ file, line: text.slice(0, citation.start).split("\n").length - 1, key });
      }
    }
  }
  if (relative) continue;
  const imported = new Map<string, string>();
  for (const [, names = "", specifier = ""] of text.matchAll(IMPORT)) {
    const target = posix.relative(
      "docs",
      posix.normalize(posix.join(posix.dirname(file), specifier)),
    );
    for (const name of names.split(",")) {
      const [id = "", ...rest] = name.trim().split(/\s+/);
      cited.add(`${target}#${id}`);
      imported.set(rest.at(-1) ?? id, `${target}#${id}`);
    }
  }
  for (const link of text.matchAll(/\{@link ([A-Z][A-Za-z0-9]*)\}/g)) {
    const key = imported.get(link[1] ?? "");
    if (key !== undefined && machines.has(key)) {
      binds.push({ file, line: text.slice(0, link.index).split("\n").length - 1, key });
    }
  }
  const source = new Source(file, text);
  const area = source.area;
  if (area === undefined) continue;
  let lines = prose.get(area) ?? 0;
  for (const comment of source.comments) if (comment.marker === undefined) lines += comment.lines;
  prose.set(area, lines);
}
// The one version of Convex Auth the workspace installs. A rule that credits Convex Auth states
// what that version's source does, so an upgrade fails here until the rule is read against it.
const AUTH = /^ {2}"@convex-dev\/auth": (\S+)$/m.exec(
  readFileSync("pnpm-workspace.yaml", "utf8"),
)?.[1];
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
    for (const { name } of rule.source) {
      const version = /^Convex Auth (\S+)$/.exec(name)?.[1];
      if (version !== undefined && version !== AUTH)
        found.push(
          `${file}: ${rule.id} credits Convex Auth ${version}, and the workspace installs ${AUTH ?? "none"}`,
        );
    }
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
// The gate rows the bench runs (`--race gates`), which a rule's `checked` names.
const checks = new Set(
  [
    ...readFileSync(BENCH, "utf8").matchAll(
      /^\s+\["([^"]+)", (?:store|driver|merge|core|"node"),/gm,
    ),
  ].map(([, name = ""]) => name),
);
// docs/engineering/lexicon.yaml, Nouns: a spec file, a rule, and a Lean type, constructor or
// definition are named for what holds, never by an "-ing" word.
const gerund = (file: string, name: string, what: string): void => {
  if (Machine.GERUND.test(name.charAt(0).toUpperCase() + name.slice(1))) {
    found.push(
      `${file}: the ${what} \`${name}\` is an "-ing" word (docs/engineering/lexicon.yaml, Nouns)`,
    );
  }
};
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
      if (/^(?:inductive|structure|class)$/.test(declaration[1] ?? "")) {
        gerund(file, name.split(".").at(-1) ?? "", "type");
      } else if (/^(?:def|abbrev)$/.test(declaration[1] ?? "")) {
        gerund(file, name.split(".").at(-1) ?? "", "definition");
      }
    } else if (constructor !== null && inductive !== undefined) {
      declared.add(`${inductive}.${constructor[1]}`);
      for (const [, name = ""] of line.matchAll(/\|\s*([A-Za-z_][A-Za-z0-9_']*)/g)) {
        gerund(file, name, "constructor");
      }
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
  gerund(file, Citations.title(file), "spec file");
  for (const rule of library.spec(key)?.rules ?? []) {
    if (file.endsWith(".md") && rule.id === Citations.title(file)) continue;
    gerund(file, rule.id, "rule");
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
// docs/spec/principles.yaml, Explicit: a machine citation directly above a type binds it (a Rust
// enum, a TypeScript union alias or class `state` union, a Swift enum, a Kotlin sealed type): its
// variants are the machine's states, PascalCase in Rust and Kotlin and lowerCamel in TypeScript
// `kind` tags and Swift cases, and each wait's variant holds the id that ends it. Every machine is
// bound, or included by one that is; every type an `explicit-state*` rule reports carries a machine
// and holds no stage beside its state, the types main held when the link began kept in the baseline.
const lines = new Map<string, string[]>();
const text = (file: string): string[] => {
  let read = lines.get(file);
  if (read === undefined) lines.set(file, (read = readFileSync(file, "utf8").split("\n")));
  return read;
};
const hits: Array<{ file: string; line: number; rule: string }> = [];
const scanned: unknown = JSON.parse(await explicit);
for (const hit of Array.isArray(scanned) ? scanned : []) {
  const line: unknown = hit?.range?.start?.line;
  if (typeof hit?.file === "string" && typeof line === "number") {
    hits.push({ file: hit.file, line, rule: String(hit.ruleId) });
  }
}
const declarations = Declarations.open([
  ...new Set([...binds.map(({ file }) => file), ...hits.map(({ file }) => file)]),
]);
const variant = (name: string, declared: Declared): string =>
  declared.language === "typescript" || declared.language === "swift"
    ? name.charAt(0).toLowerCase() + name.slice(1)
    : name;
const field = (name: string, declared: Declared): string =>
  declared.language === "rust"
    ? name.replaceAll(/[A-Z]/g, (upper) => `_${upper.toLowerCase()}`)
    : name;
// Each type a machine citation stands over, as `<file>#<type>`, and the machine it names.
const carried = new Map<string, string>();
const bound = new Set<string>();
for (const bind of binds) {
  const source = text(bind.file);
  let at = bind.line + 1;
  while (at < source.length && /^\s*(?:\/\/|\/\*|\*|#\[|@[A-Za-z])/.test(source[at] ?? "")) at++;
  let declared = declarations.at(bind.file, at);
  if (declared === undefined) continue;
  carried.set(`${bind.file}#${declared.name}`, bind.key);
  if (declared.language === "typescript" && declared.variants === undefined) {
    declared = declarations.found.find(
      ({ file, name }) => file === bind.file && name === `${declared?.name}.state`,
    );
  }
  if (declared?.variants === undefined) continue;
  const [spec = "", id = ""] = bind.key.split("#");
  const machine = library.machine(spec, id);
  if (machine === undefined) continue;
  bound.add(bind.key);
  const where = `${bind.file}:${declared.line + 1}: ${declared.name} binds docs/${bind.key.replace("#", ", ")}`;
  const states = machine.states.map(({ name }) => variant(name, declared));
  const variants = declared.variants.map(({ name }) => name);
  const missing = states.filter((name) => !variants.includes(name));
  const extra = variants.filter((name) => !states.includes(name));
  if (missing.length + extra.length > 0) {
    found.push(
      `${where}, whose states are ${states.join(", ")}: ${[
        missing.length > 0 ? `no variant ${missing.join(", ")}` : "",
        extra.length > 0 ? `the variant ${extra.join(", ")} is no state` : "",
      ]
        .filter((part) => part !== "")
        .join("; ")}`,
    );
  }
  for (const wait of machine.waits) {
    const held = declared.variants.find(({ name }) => name === variant(wait.state.name, declared));
    const id = field(wait.id.name, declared);
    if (held !== undefined && !held.fields.includes(id)) {
      found.push(
        `${where}: the wait ${held.name} holds no \`${id}\`, the id ${wait.input.name} ends it by`,
      );
    }
  }
}
const covered = new Set<string>();
const cover = (key: string): void => {
  if (covered.has(key)) return;
  covered.add(key);
  const [spec = "", id = ""] = key.split("#");
  const rule = library.spec(spec)?.rules.find((each) => each.id === id);
  for (const name of rule?.machine?.include ?? []) {
    const at = library.locate(spec, name.name);
    cover(`${at.file}#${at.rule}`);
  }
};
for (const key of bound) cover(key);
for (const key of machines) {
  const [spec = "", id = ""] = key.split("#");
  const machine = library.machine(spec, id);
  if (machine === undefined) {
    found.push(`docs/${spec}: ${id} includes a machine no rule declares, or itself`);
    continue;
  }
  const own = library.spec(spec)?.rules.find((rule) => rule.id === id)?.machine;
  const foreign = [
    ...(own?.include ?? []).map(({ name }) => name),
    ...[...(own?.states ?? []), ...(own?.inputs ?? [])].flatMap(({ holds }) =>
      holds.map(({ type }) => type),
    ),
  ].some((name) => name.includes("."));
  if (foreign) {
    machine.check(
      (message) => found.push(`docs/${spec}: ${id}: ${message}`),
      (name) => {
        const at = library.locate(spec, name);
        return library.machine(at.file, at.rule) !== undefined;
      },
    );
  }
  if (!covered.has(key)) {
    found.push(
      `docs/${spec}: ${id} declares a machine no type binds: cite it directly above the enum or union that holds it`,
    );
  }
}
// docs/engineering/shape.yaml, Tables: a read or a write names its table literally, so a table no
// call names is one no path reaches.
const component = tracked
  .filter((path) => path.startsWith(COMPONENT) && !path.includes("/_generated/"))
  .map((path) => readFileSync(path, "utf8"));
for (const [, table = ""] of readFileSync(SCHEMA, "utf8").matchAll(/^ {2}(\w+): defineTable\(/gm)) {
  for (const [act, calls] of [
    ["writes", "insert"],
    ["reads", "query|get"],
  ]) {
    const call = new RegExp(`\\b(?:${calls})\\(\\s*"${table}"`);
    if (!component.some((source) => call.test(source))) {
      found.push(
        `${SCHEMA}: nothing in the component ${act} the table \`${table}\`; delete it (docs/engineering/shape.yaml, Tables)`,
      );
    }
  }
}
const unstated = new Map<string, string>();
for (const hit of hits) {
  const declared = declarations.enclosing(hit.file, hit.line);
  const key = `${hit.file}#${declared?.name ?? hit.line + 1}`;
  const machine = carried.get(key);
  const stage = (text(hit.file)[hit.line] ?? "").trim();
  unstated.set(
    key,
    `${hit.file}:${hit.line + 1}: ${declared?.name ?? "this type"} ${
      machine === undefined
        ? "carries no machine citation"
        : `carries docs/${machine.replace("#", ", ")}`
    } and holds a stage beside its state (${hit.rule}: \`${stage}\`); make it a state of the machine the spec declares, cited directly above the type`,
  );
}
const stated = [...unstated.keys()].sort();
if (process.argv.includes("--baseline")) {
  writeFileSync(
    BASELINE,
    `${JSON.stringify({ prose: counted, dead, unknown: unknown.toSorted(), explicit: stated }, null, 2)}\n`,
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
const explicitBefore = listed(held("explicit"));
for (const [key, message] of unstated) if (!explicitBefore.has(key)) found.push(message);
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
      `docs/${key.replace("#", ": ")} is dead: no code cites it, no gate row exercises it, no Lean declaration models it, and no live rule follows from it or cites it; cite it where the code keeps it, or delete it`,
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
  ...[...explicitBefore].filter((key) => !unstated.has(key)),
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
      `${unchecked.length} exercised by no gate row: ${unchecked.join(" ")}`,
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
