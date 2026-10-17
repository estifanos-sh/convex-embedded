// Fails when the documentation cites what the tree does not hold: a link names a file or directory
// relative to its page, or a docs page by its site slug (`/features/guarantees`), and a code block
// after `<!-- sample: path -->` appears verbatim in that file.
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { posix } from "node:path";

const SITE = "docs/content/";
const LINK = /\]\((?!https?:|mailto:|#)([^)#\s]+)(?:#[^)]*)?\)/g;
const SAMPLE = /<!-- sample: (\S+) -->\s*```[a-z]*\n(.*?)```/gs;

process.chdir(new URL("..", import.meta.url).pathname);
const pages = [
  ...readdirSync(SITE, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith(".md"))
    .map((path) => SITE + path),
  "packages/embedded/README.md",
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
}
if (found.length > 0) {
  process.stderr.write(`${found.join("\n")}\n`);
  process.exitCode = 1;
}
