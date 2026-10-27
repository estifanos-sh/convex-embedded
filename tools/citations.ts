// Fails when the documentation cites what the tree does not hold: a link names a file or directory
// relative to its page, or a docs page by its site slug (`/features/guarantees`), and a code block
// after `<!-- sample: path -->` appears verbatim in that file. The agent harness (AGENTS.md and
// the skills this repository writes, not those `skills-lock.json` installs) is held to its
// backticked repository paths too, since an agent follows them.
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { posix } from "node:path";

const SITE = "docs/content/";
const LAWS = "docs/laws/";
const SPEC = "docs/spec/";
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
  ...markdown(LAWS),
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
if (found.length > 0) {
  process.stderr.write(`${found.join("\n")}\n`);
  process.exitCode = 1;
}
