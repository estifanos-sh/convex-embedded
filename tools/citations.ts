// Fails when the documentation cites what the tree does not hold: a link names a file or directory
// relative to its page, or a docs page by its site slug (`/features/guarantees`), and a code block
// after `<!-- sample: path -->` appears verbatim in that file. The agent harness (AGENTS.md and
// the skills this repository writes, not those `skills-lock.json` installs) is held to its
// backticked repository paths too, since an agent follows them. Every tracked text file is held
// to its citations of the spec and the engineering rules (`docs/spec/sync/pages.md, Held`), and a
// page of either to its own (`sync/pages.md, Held`): the file must exist and hold each rule named.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { extname, posix } from "node:path";
import { Citations, Library } from "./spec/spec.ts";

const SITE = "docs/content/";
const SPEC = "docs/spec/";
const ENGINEERING = "docs/engineering/";
const TEXT = new Set([
  ".md",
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
      ? `${SITE}${target.replace(/^\/+|\/+$/g, "")}/+page.md`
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
const tracked = execFileSync("jj", ["file", "list"], { encoding: "utf8" })
  .split("\n")
  .filter((path) => TEXT.has(extname(path)) && existsSync(path));
for (const file of tracked) {
  const relative = file.startsWith(SPEC) || file.startsWith(ENGINEERING);
  for (const cited of new Citations(readFileSync(file, "utf8"), relative).found) {
    const problem = library.check(cited);
    if (problem !== undefined) found.push(`${file}: ${problem}`);
  }
}
if (found.length > 0) {
  process.stderr.write(`${found.join("\n")}\n`);
  process.exitCode = 1;
}
