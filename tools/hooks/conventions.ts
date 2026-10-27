// The per-edit conventions check: Claude Code's PostToolUse hook (`.claude/settings.json`) and
// Codex's (`.codex/hooks.json`) hand it the edit on stdin, and it checks only the files that edit
// touched, against what the gates fail on and what the conventions ask. It exits 2 with the
// findings on stderr, which both agents read back; it never edits a file.
//
// It runs on every save, so it stays well under a second: node builtins and Oxc's parser in
// process, every check of every file at once, and nothing that reads the whole workspace but
// `tools/citations.ts` for a Markdown edit. A comment or a cast is judged against the file at the lane's base, the newest
// commit of `main` under the working copy, so it reports what the lane added, not older debt.
import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { extname, isAbsolute, join, relative, resolve } from "node:path";
import { parseSync, Visitor } from "vite-plus";
import { Citations, Spec } from "../spec/spec.ts";

const ROOT = resolve(import.meta.dirname, "../..");
const SOURCES = new Set([".ts", ".mts", ".cts", ".tsx", ".rs"]);
const BASE = "heads(::@ & ::main)";
const PATCHED = /^\*\*\* (?:Add File|Update File|Move to): (.+)$/gm;
const GENERATED =
  /(^|\/)_generated\/|(^|\/)embedded\.generated\.ts$|(^|\/)(embeddedTransport|_embedded)\/|^packages\/embedded\/src\/(contract\/generated|lib\/limits|lib\/domain|storage\/call)\.ts$|^crates\/(value\/src\/(limits|domain)\.rs|binding\/src\/call\.rs|storage\/src\/keyspace\/records\.txt)$/;
const HARNESS =
  /^(AGENTS\.md|docs\/.+\.md|\.agents\/skills\/[^/]+\/SKILL\.md|packages\/embedded\/README\.md)$/;
const SKILL: Record<string, string> = {
  ".rs": ".agents/skills/rust-patterns/SKILL.md",
  ".tsx": ".agents/skills/web-frontend/SKILL.md",
};

// A `//` comment that opens a run of them and narrates: a short imperative a reader can see in
// the next line ("Get the user"), or change-log words a diff reader wants and the code does not.
// Measured against the tree it was written for: no comment there opens this way.
const IMPERATIVE =
  /^(Get|Set|Create|Call|Loop|Iterate|Increment|Decrement|Initiali[sz]e|Assign|Declare|Import|Define|Update|Append|Add|Remove|Delete|Store|Save|Convert|Parse|Build|Handle|Check (?:if|whether)|Return)\b/;
const CHANGE =
  /^(Now|Changed|Added|Removed|Moved|Renamed|Refactored|Fixed|Previously|No longer|We now|This (?:change|fix|commit))\b|^(New|Old):/;
const REASON =
  /\b(because|since|so|never|only|must|unless|otherwise|until|before|after|keeps?|avoids?)\b|[:;—(]/;

const COMMENT = "rule: { any: [{ kind: line_comment }, { kind: block_comment }] }";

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

// A double cast (`x as unknown as T`) counts once, and `as const` is not a cast.
const parsed = (file: string, source: string): Match[] => {
  const { program, comments } = parseSync(file, source);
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
  const nodes = comments.map((comment) => found("comment", comment.start, comment.end));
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

const scan = async (file: string, source?: string): Promise<Match[]> => {
  if (!file.endsWith(".rs")) {
    return parsed(file, source ?? readFileSync(join(ROOT, file), "utf8"));
  }
  const args = [
    "scan",
    "--inline-rules",
    `id: comment\nlanguage: rust\n${COMMENT}`,
    "--json=compact",
  ];
  const { out } = await output(
    bin("ast-grep"),
    source === undefined ? [...args, file] : [...args, "--stdin"],
    source,
  );
  return matches(out);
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

const judged = async (file: string): Promise<string[]> => {
  const [current, before] = await Promise.all([scan(file), base(file)]);
  const prior = before === undefined ? [] : await scan(file, before);
  const comments = current.filter((match) => match.rule === "comment");
  const earlier = prior.filter((match) => match.rule === "comment");
  const kept = new Map<string, number>();
  for (const match of earlier) kept.set(match.text, (kept.get(match.text) ?? 0) + 1);
  const ends = new Set(comments.map((match) => match.end));
  const findings: string[] = [];
  for (const match of comments) {
    const count = kept.get(match.text) ?? 0;
    if (count > 0) {
      kept.set(match.text, count - 1);
      continue;
    }
    if (match.text.startsWith("//") && !ends.has(match.line - 1) && narrates(match.text)) {
      findings.push(
        `${file}:${match.line} comment: narrates the code or the change; delete it, or say what the code cannot (a constraint, an invariant, a reason).`,
      );
    }
  }
  if (before !== undefined && earlier.length === 0 && comments.length > 0) {
    findings.push(
      `${file} comment: the file had no comments at the lane's base and has ${comments.length} now; match the file's density, keeping only what the code cannot say.`,
    );
  }
  const casts = current.filter((match) => match.rule === "cast");
  const castsBefore = prior.filter((match) => match.rule === "cast").length;
  if (casts.length > castsBefore) {
    findings.push(
      `${file} cast: ${castsBefore} → ${casts.length} \`as\` or \`!\` casts (lines ${casts.map((cast) => cast.line).join(", ")}); a cast papers over a type mismatch: change the types, decode at the boundary, or narrow with a check.`,
    );
  }
  return findings;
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
      code: (await output("rustfmt", ["--check", "--edition", "2021", file])).code,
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

const CITED = /import type \{([^}]*)\} from "[^"]*docs\/spec\/([a-z/]+)\.md"/g;

// What `vp run spec` fails on, for the files just edited: a rule cited that its spec file does not
// hold, and a spec file whose headings are not rules.
const specified = (files: string[]): string[] => {
  const read = new Map<string, Spec | undefined>();
  const spec = (file: string): Spec | undefined => {
    if (!read.has(file)) {
      const path = join(ROOT, `docs/spec/${file}.md`);
      read.set(file, existsSync(path) ? new Spec(readFileSync(path, "utf8")) : undefined);
    }
    return read.get(file);
  };
  const findings: string[] = [];
  for (const file of files) {
    const source = readFileSync(join(ROOT, file), "utf8");
    if (file.startsWith("docs/spec/")) {
      for (const problem of new Spec(source).problems) {
        findings.push(`${file} spec: ${problem.messageText}`);
      }
      continue;
    }
    const cited = file.endsWith(".rs")
      ? new Citations(source).found.map(({ file, rule }) => ({ file, rule }))
      : [...source.matchAll(CITED)].flatMap(([, names = "", file = ""]) =>
          names
            .split(",")
            .map((name) => name.trim().split(/\s+/)[0] ?? "")
            .filter((rule) => rule !== "")
            .map((rule) => ({ file, rule })),
        );
    for (const { file: cites, rule } of cited) {
      const held = spec(cites);
      if (held === undefined) {
        findings.push(`${file} spec: cites docs/spec/${cites}.md, which does not exist.`);
      } else if (
        rule !== undefined &&
        rule !== Citations.title(cites) &&
        !held.rules.some(({ id }) => id === rule)
      ) {
        findings.push(
          `${file} spec: cites \`${rule}\`, which docs/spec/${cites}.md does not hold.`,
        );
      }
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
  const groups = await Promise.all([
    shaped(sources.filter((file) => file.endsWith(".rs"))),
    linted(sources.filter((file) => !file.endsWith(".rs"))),
    formatted(sources.filter((file) => file.endsWith(".rs"))),
    cited(files.filter((file) => HARNESS.test(file))),
    ...sources.map((file) => judged(file)),
  ]);
  const findings = [
    ...generated.map(
      (file) =>
        `${file} generated: \`node tools/generate.ts\` writes this file; change its source and regenerate.`,
    ),
    ...groups.flat(),
    ...specified(
      files.filter((file) => sources.includes(file) || /^docs\/spec\/.+\.md$/.test(file)),
    ),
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
