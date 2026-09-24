import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const diff = join(tmpdir(), `embedded-mutants-${process.pid}.diff`);
writeFileSync(diff, execFileSync("git", ["diff", "HEAD"], { encoding: "utf8" }));
execFileSync(
  "cargo",
  ["mutants", "--in-diff", diff, "--test-tool", "nextest", "--workspace", ...process.argv.slice(2)],
  { stdio: "inherit" },
);
