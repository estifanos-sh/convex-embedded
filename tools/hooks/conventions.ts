// The per-edit conventions check: Claude Code's PostToolUse hook (`.claude/settings.json`) and
// Codex's (`.codex/hooks.json`) hand it the edit on stdin, and it checks only the files that edit
// touched, against what the gates fail on and what the conventions ask. It exits 2 with the
// findings on stderr, which both agents read back; it never edits a file.
//
// It runs on every save, so it stays well under a second: node builtins and Oxc's parser in
// process, every check of every file at once, and nothing that reads the whole workspace but
// `tools/citations.ts` for a Markdown edit and the clone scans (fallow and jscpd, under a second
// each). A comment, a cast or a clone is judged against the file at the lane's base, the newest
// commit of `main` under the working copy, so it reports what the lane added, not older debt; in
// an area of the governed code whose prose `tools/spec/baseline.json` holds at 0, every prose
// comment of the file is reported.
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, isAbsolute, join, relative, resolve } from "node:path";
import { parseSync, Visitor } from "vite-plus";
import { Source } from "../spec/comments.ts";
import { type Citation, Citations, Library, Spec } from "../spec/spec.ts";

const ROOT = resolve(import.meta.dirname, "../..");
const SOURCES = new Set([".ts", ".mts", ".cts", ".tsx", ".rs"]);
// Clones: fallow reads the TypeScript and jscpd these, each scoped by its config and judged
// against its baseline in `tools/dupes`, as `tools/dupes.ts` gates them.
const NATIVE = new Set([".rs", ".swift", ".kt"]);
const HUNK = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/gm;
const BASE = "heads(::@ & ::main)";
const PATCHED = /^\*\*\* (?:Add File|Update File|Move to): (.+)$/gm;
const GENERATED =
  /(^|\/)_generated\/|(^|\/)_embedded\/|^packages\/embedded\/src\/(contract\/generated|lib\/limits|lib\/domain|storage\/call)\.ts$|^crates\/(value\/src\/(limits|domain)\.rs|binding\/src\/call\.rs|storage\/src\/keyspace\/records\.txt)$/;
const HARNESS =
  /^(AGENTS\.md|docs\/.+\.md|\.agents\/skills\/[^/]+\/SKILL\.md|packages\/embedded\/README\.md)$/;
const SKILL: Record<string, string> = {
  ".rs": ".agents/skills/rust-patterns/SKILL.md",
  ".tsx": ".agents/skills/web-frontend/SKILL.md",
};

const BASELINE = "tools/spec/baseline.json";

// Outside the governed code (`tools/spec/comments.ts`, `Source.area`): a `//` comment that opens a
// run of them and narrates: a short imperative a reader can see in the next line ("Get the user"),
// or change-log words a diff reader wants and the code does not. Measured against the tree it was
// written for: no comment there opens this way.
const IMPERATIVE =
  /^(Get|Set|Create|Call|Loop|Iterate|Increment|Decrement|Initiali[sz]e|Assign|Declare|Import|Define|Update|Append|Add|Remove|Delete|Store|Save|Convert|Parse|Build|Handle|Check (?:if|whether)|Return)\b/;
const CHANGE =
  /^(Now|Changed|Added|Removed|Moved|Renamed|Refactored|Fixed|Previously|No longer|We now|This (?:change|fix|commit))\b|^(New|Old):/;
const REASON =
  /\b(because|since|so|never|only|must|unless|otherwise|until|before|after|keeps?|avoids?)\b|[:;—(]/;

interface Match {
  rule: string;
  file: string;
  text: string;
  message: string;
  note: string;
  line: number;
  column: number;
  end: number;
}

const field = (value: unknown, key: string): unknown =>
  typeof value === "object" && value !== null && key in value ? Reflect.get(value, key) : undefined;

const text = (value: unknown): string => (typeof value === "string" ? value : "");

const number = (value: unknown): number => (typeof value === "number" ? value : 0);

const json = (source: string): unknown => {
  try {
    return JSON.parse(source);
  } catch {
    return undefined;
  }
};

const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);

const matches = (source: string): Match[] =>
  list(json(source)).map((found) => {
    const range = field(found, "range");
    return {
      rule: text(field(found, "ruleId")),
      file: text(field(found, "file")),
      text: text(field(found, "text")),
      message: text(field(found, "message")),
      note: text(field(found, "note")).replace(/\s+/g, " ").trim(),
      line: number(field(field(range, "start"), "line")) + 1,
      column: number(field(field(range, "start"), "column")) + 1,
      end: number(field(field(range, "end"), "line")) + 1,
    };
  });

const touched = (payload: unknown): string[] => {
  const input = field(payload, "tool_input");
  const named = field(input, "file_path");
  const command = field(input, "command");
  const patch = Array.isArray(command) ? command.map(text).join("\n") : text(command);
  const paths =
    typeof named === "string"
      ? [named]
      : [...patch.matchAll(PATCHED)].map(([, path = ""]) => path.trim());
  const cwd = field(payload, "cwd");
  const from = typeof cwd === "string" ? cwd : ROOT;
  return [...new Set(paths.map((path) => relative(ROOT, resolve(from, path))))].filter(
    (path) =>
      path !== "" && !path.startsWith("..") && !isAbsolute(path) && existsSync(join(ROOT, path)),
  );
};

const output = (
  command: string,
  args: string[],
  input?: string,
): Promise<{ code: number | null; out: string }> =>
  new Promise((done) => {
    const child = spawn(command, args, { cwd: ROOT, stdio: ["pipe", "pipe", "ignore"] });
    let out = "";
    child.stdout.setEncoding("utf8").on("data", (chunk: string) => (out += chunk));
    child.on("error", () => done({ code: null, out: "" }));
    child.on("close", (code) => done({ code, out }));
    child.stdin.on("error", () => {});
    child.stdin.end(input);
  });

const bin = (name: string): string => join(ROOT, "node_modules/.bin", name);

const parsed = (file: string, source: string): Match[] => {
  const { program } = parseSync(file, source);
  const starts = [0];
  for (let at = source.indexOf("\n"); at !== -1; at = source.indexOf("\n", at + 1)) {
    starts.push(at + 1);
  }
  const line = (offset: number): number => {
    let low = 0;
    let high = starts.length;
    while (high - low > 1) {
      const middle = (low + high) >>> 1;
      if ((starts[middle] ?? 0) <= offset) low = middle;
      else high = middle;
    }
    return low + 1;
  };
  const found = (rule: string, start: number, end: number): Match => ({
    rule,
    file,
    text: source.slice(start, end),
    message: "",
    note: "",
    line: line(start),
    column: start - (starts[line(start) - 1] ?? 0) + 1,
    end: line(end),
  });
  const nodes: Match[] = [];
  const inner = new Set<unknown>();
  new Visitor({
    TSNonNullExpression(node) {
      nodes.push(found("cast", node.start, node.end));
    },
    TSAsExpression(node) {
      if (node.expression.type === "TSAsExpression") inner.add(node.expression);
      const type = node.typeAnnotation;
      const constant =
        type.type === "TSTypeReference" &&
        type.typeName.type === "Identifier" &&
        type.typeName.name === "const";
      if (!constant && !inner.has(node)) nodes.push(found("cast", node.start, node.end));
    },
  }).visit(program);
  return nodes;
};

const base = async (file: string): Promise<string | undefined> => {
  const fileset = `root-file:${JSON.stringify(file)}`;
  const shown = await output("jj", ["file", "show", "--ignore-working-copy", "-r", BASE, fileset]);
  return shown.code === 0 ? shown.out : undefined;
};

const narrates = (comment: string): boolean => {
  const words = comment.replace(/^\/\/\s*/, "");
  if (CHANGE.test(words)) return true;
  return IMPERATIVE.test(words) && words.split(/\s+/).length <= 10 && !REASON.test(words);
};

// The lines of prose `tools/spec/baseline.json` holds for an area; 0 for one it does not name.
const allowed = (area: string): number => {
  const path = join(ROOT, BASELINE);
  const prose = field(json(existsSync(path) ? readFileSync(path, "utf8") : ""), "prose");
  return number(field(prose, area));
};

const judged = (file: string, before: string | undefined): string[] => {
  const text = readFileSync(join(ROOT, file), "utf8");
  const source = new Source(file, text);
  const comments = source.comments;
  const earlier = before === undefined ? [] : new Source(file, before).comments;
  const kept = new Map<string, number>();
  for (const comment of earlier) kept.set(comment.text, (kept.get(comment.text) ?? 0) + 1);
  const added = comments.filter((comment) => {
    const count = kept.get(comment.text) ?? 0;
    if (count > 0) kept.set(comment.text, count - 1);
    return count === 0;
  });
  const findings: string[] = [];
  const area = source.area;
  if (area !== undefined) {
    const strict = allowed(area) === 0;
    for (const comment of strict ? comments : added) {
      if (comment.marker !== undefined) continue;
      findings.push(
        `${file}:${comment.line} comment: prose in ${area}; a comment here is only a bare citation of the rule it states (\`docs/spec/<path>.yaml, Rule\`, or \`{@link Rule}\`), \`SAFETY: <citation>\`, or a waiver ending \`-- <citation>\` (tools/spec/comments.ts). Put what it says in the rule, tightening it, and cite the rule, or delete it.`,
      );
    }
  } else {
    for (const comment of added) {
      if (comment.text.startsWith("//") && narrates(comment.text.split("\n")[0] ?? "")) {
        findings.push(
          `${file}:${comment.line} comment: narrates the code or the change; delete it, or say what the code cannot (a constraint, an invariant, a reason).`,
        );
      }
    }
    if (before !== undefined && earlier.length === 0 && comments.length > 0) {
      findings.push(
        `${file} comment: the file had no comments at the lane's base and has ${comments.length} now; match the file's density, keeping only what the code cannot say.`,
      );
    }
  }
  if (!file.endsWith(".rs")) findings.push(...casted(file, text, before));
  return findings;
};

// A double cast (`x as unknown as T`) counts once, and `as const` is not a cast.
const casted = (file: string, text: string, before: string | undefined): string[] => {
  const current = parsed(file, text);
  const prior = before === undefined ? [] : parsed(file, before);
  const casts = current.filter((match) => match.rule === "cast");
  const castsBefore = prior.filter((match) => match.rule === "cast").length;
  if (casts.length <= castsBefore) return [];
  return [
    `${file} cast: ${castsBefore} → ${casts.length} \`as\` or \`!\` casts (lines ${casts.map((match) => match.line).join(", ")}); a cast papers over a type mismatch: change the types, decode at the boundary, or narrow with a check.`,
  ];
};

interface Span {
  file: string;
  start: number;
  end: number;
}

// The line ranges of a file the lane added: the whole file when the base does not hold it.
const added = async (file: string, before: string | undefined): Promise<[number, number][]> => {
  if (before === undefined) return [[1, Number.MAX_SAFE_INTEGER]];
  const dir = mkdtempSync(join(tmpdir(), "conventions-"));
  try {
    writeFileSync(join(dir, "base"), before);
    const { out } = await output("git", [
      "diff",
      "--no-index",
      "--no-color",
      "-U0",
      "--",
      join(dir, "base"),
      file,
    ]);
    return [...out.matchAll(HUNK)]
      .map(([, start = "0", count = "1"]): [number, number] => [+start, +start + +count - 1])
      .filter(([start, end]) => end >= start);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
};

// Every clone group the file is part of that its baseline does not hold, as its copies' spans.
const groups = async (file: string): Promise<Span[][]> => {
  if (!NATIVE.has(extname(file))) {
    const { out } = await output(bin("fallow"), [
      "dupes",
      file,
      "-q",
      "--format",
      "json",
      "--no-fragments",
      "--baseline",
      "tools/dupes/fallow.json",
    ]);
    return list(field(json(out), "clone_groups")).map((group) =>
      list(field(group, "instances")).map((copy) => ({
        file: text(field(copy, "file")),
        start: number(field(copy, "start_line")),
        end: number(field(copy, "end_line")),
      })),
    );
  }
  const dir = mkdtempSync(join(tmpdir(), "conventions-"));
  try {
    await output(bin("jscpd"), [
      "-s",
      "-r",
      "json",
      "-o",
      dir,
      "--baseline",
      "tools/dupes/jscpd.json",
    ]);
    const report = join(dir, "jscpd-report.json");
    const found = existsSync(report) ? json(readFileSync(report, "utf8")) : undefined;
    return list(field(found, "duplicates"))
      .filter((pair) => field(pair, "isNew") === true)
      .map((pair) =>
        ["firstFile", "secondFile"].map((side) => ({
          file: text(field(field(pair, side), "name")),
          start: number(field(field(pair, side), "start")),
          end: number(field(field(pair, side), "end")),
        })),
      );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
};

// A clone whose copy in this file overlaps lines the lane added: the agent sees the code that
// already does the job while it writes the copy, not when the landing gate refuses it.
const cloned = async (file: string, before: string | undefined): Promise<string[]> => {
  const [ranges, found] = await Promise.all([added(file, before), groups(file)]);
  return found.flatMap((spans) => {
    const copy = spans.find(
      (span) =>
        span.file === file && ranges.some(([start, end]) => span.start <= end && start <= span.end),
    );
    if (copy === undefined) return [];
    const others = spans
      .filter((span) => span !== copy)
      .map((span) => `${span.file}:${span.start}-${span.end}`);
    return [
      `${file}:${copy.start}-${copy.end} clone: repeats ${others.join(", ")}; reuse or extend that code, moving it into the module that owns the behaviour, instead of copying it. Write new code only when nothing fits, and say in the report why.`,
    ];
  });
};

const shaped = async (files: string[]): Promise<string[]> => {
  if (files.length === 0) return [];
  const { out } = await output(bin("ast-grep"), ["scan", "--json=compact", ...files]);
  const found = matches(out);
  const notes = new Map(found.map((match) => [match.rule, match.note]));
  return [
    ...found.map(
      (match) => `${match.file}:${match.line}:${match.column} ${match.rule}: ${match.message}`,
    ),
    ...[...notes].filter(([, note]) => note !== "").map(([rule, note]) => `  ${rule}: ${note}`),
  ];
};

const linted = async (files: string[]): Promise<string[]> => {
  if (files.length === 0) return [];
  const { out } = await output(bin("vp"), ["lint", "-f", "json", ...files]);
  return list(field(json(out), "diagnostics"))
    .filter((diagnostic) => field(diagnostic, "severity") === "error")
    .map((diagnostic) => {
      const span = field(list(field(diagnostic, "labels"))[0], "span");
      const help = text(field(diagnostic, "help"));
      return `${text(field(diagnostic, "filename"))}:${number(field(span, "line"))}:${number(field(span, "column"))} ${text(field(diagnostic, "code"))}: ${text(field(diagnostic, "message"))}${help === "" ? "" : ` (${help})`}`;
    });
};

const formatted = async (files: string[]): Promise<string[]> => {
  const checked = await Promise.all(
    files.map(async (file) => ({
      file,
      code: (await output("rustfmt", ["--check", "--edition", "2024", file])).code,
    })),
  );
  return checked
    .filter(({ code }) => code === 1)
    .map(
      ({ file }) => `${file} rustfmt: not formatted as \`cargo fmt\` writes it; run \`cargo fmt\`.`,
    );
};

const cited = async (files: string[]): Promise<string[]> => {
  if (files.length === 0) return [];
  const { code } = await output("node", [join(ROOT, "tools/citations.ts")]);
  return code === 0
    ? []
    : [
        `citations: a link or path in ${files.join(", ")} or another page names nothing; \`node tools/citations.ts\` lists them.`,
      ];
};

const CITED = /import type \{([^}]*)\} from "[^"]*docs\/(spec\/[a-z/]+\.(?:md|yaml))"/g;
const RULED = /^docs\/(spec|engineering)\/.+\.(?:md|yaml)$/;

// What `vp run spec` and `tools/citations.ts` fail on, for the files just edited: a rule cited that
// its file does not hold, and a spec or engineering file whose headings are not rules.
const specified = (files: string[]): string[] => {
  const library = new Library(ROOT);
  const findings: string[] = [];
  for (const file of files) {
    const source = readFileSync(join(ROOT, file), "utf8");
    const ruled = RULED.test(file);
    if (ruled) {
      for (const problem of Spec.decode(file, source).problems) {
        findings.push(`${file} spec: ${problem.messageText}`);
      }
    }
    const imported: Citation[] = [...source.matchAll(CITED)].flatMap(([, names = "", cites = ""]) =>
      names
        .split(",")
        .map((name) => name.trim().split(/\s+/)[0] ?? "")
        .filter((rule) => rule !== "")
        .map((rule) => ({ file: cites, rule, start: 0, length: 0 })),
    );
    const cited = [...imported, ...new Citations(source, ruled).found];
    for (const citation of cited) {
      const problem = library.check(citation);
      if (problem !== undefined) findings.push(`${file} spec: ${problem}.`);
    }
  }
  return findings;
};

const main = async (): Promise<number> => {
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) chunks.push(Buffer.from(chunk));
  const files = touched(json(Buffer.concat(chunks).toString("utf8")));
  const generated = files.filter((file) => GENERATED.test(file));
  const sources = files.filter((file) => SOURCES.has(extname(file)) && !generated.includes(file));
  const copied = files.filter(
    (file) =>
      (SOURCES.has(extname(file)) || NATIVE.has(extname(file))) && !generated.includes(file),
  );
  const bases = new Map(
    await Promise.all(copied.map(async (file) => [file, await base(file)] as const)),
  );
  const groups = await Promise.all([
    shaped(sources.filter((file) => file.endsWith(".rs"))),
    linted(sources.filter((file) => !file.endsWith(".rs"))),
    formatted(sources.filter((file) => file.endsWith(".rs"))),
    cited(files.filter((file) => HARNESS.test(file))),
    ...copied.map((file) => cloned(file, bases.get(file))),
  ]);
  const findings = [
    ...generated.map(
      (file) =>
        `${file} generated: \`node tools/generate.ts\` writes this file; change its source and regenerate.`,
    ),
    ...groups.flat(),
    ...sources.flatMap((file) => judged(file, bases.get(file))),
    ...specified(files.filter((file) => sources.includes(file) || RULED.test(file))),
  ];
  if (findings.length === 0) return 0;
  const skills = new Set(
    sources.map((file) => SKILL[extname(file)] ?? ".agents/skills/code-patterns/SKILL.md"),
  );
  process.stderr.write(
    `Conventions check: ${findings.filter((line) => !line.startsWith(" ")).length} finding(s) in the file(s) just edited; the checks in AGENTS.md fail on the shape, lint and format ones. Fix them now (patterns and reasons: ${[...skills].join(", ") || "AGENTS.md"}).\n${findings.join("\n")}\n`,
  );
  return 2;
};

main().then(
  (code) => process.exit(code),
  (error: unknown) => {
    process.stderr.write(`conventions hook could not run: ${String(error)}\n`);
    process.exit(1);
  },
);
