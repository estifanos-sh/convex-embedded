import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Runs the Rust tests with a private TMPDIR and fails if they leave anything in it: every test
// store lives in a `storage::testkit::Scratch`, which removes its directory when the test ends.
// Arguments are nextest's; the default is the storage crate.
const args = process.argv.slice(2);
const selection = args.length > 0 ? args : ["-p", "storage", "--all-features"];
// The build runs under the usual TMPDIR first: the compiler's own temporaries are not the tests'.
execFileSync("cargo", ["nextest", "run", "--no-run", ...selection], { stdio: "inherit" });
const root = mkdtempSync(join(tmpdir(), "convex-embedded-hygiene-"));
let failed = false;
try {
  execFileSync("cargo", ["nextest", "run", "--no-fail-fast", ...selection], {
    stdio: "inherit",
    env: { ...process.env, TMPDIR: root },
  });
} catch {
  failed = true;
}
const left = readdirSync(root);
rmSync(root, { recursive: true, force: true });
if (left.length > 0) {
  console.error(`tests left ${left.length} entries in TMPDIR:\n${left.slice(0, 20).join("\n")}`);
  process.exitCode = 1;
} else {
  console.log("tests left no entries in TMPDIR");
  if (failed) process.exitCode = 1;
}
