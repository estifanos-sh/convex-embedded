import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { availableParallelism } from "node:os";

// With `-f <file>` arguments this scores whole files; otherwise it scores the working-copy change
// the `change` task wrote. Either way the tests are assumed green (`vp run verify` runs them
// first), so the unmutated baseline is skipped and the timeout is fixed instead of measured.
const args = process.argv.slice(2);
const files = args.includes("-f") || args.includes("--file");
if (
  !files &&
  !/^diff --git a\/crates\/\S+\.rs /m.test(readFileSync("target/change.diff", "utf8"))
) {
  console.log("No Rust source changed in the working-copy change.");
  process.exit(0);
}
const scope = files ? args : ["--in-diff", "target/change.diff", ...args];
const env = {
  ...process.env,
  NEXTEST_PROFILE: "mutants",
  // sccache refuses CARGO_INCREMENTAL, but `build.incremental` reaches only workspace crates, so
  // dependencies still come from the cache and a mutant rebuilds merge and storage in seconds.
  CARGO_BUILD_INCREMENTAL: "true",
};
const count = JSON.parse(
  execFileSync("cargo", ["mutants", "--list", "--json", ...scope], { encoding: "utf8", env }),
).length;
if (count === 0) {
  console.log("No mutants in scope.");
  process.exit(0);
}
// A tree copy builds merge and storage cold, which costs about what six incremental mutant builds
// in the checkout's warm target do: a small change is scored in place, a larger one across copies
// of three cores each, so the test phase does not starve the builds.
const copies = Math.max(1, Math.floor(availableParallelism() / 3));
const placement = count <= copies ? ["--in-place"] : ["--jobs", `${copies}`];
console.log(`${count} mutants, ${count <= copies ? "in place" : `${copies} copies`}`);
// cargo-mutants exits 2 when a mutant survived and 3 when the only failures were timeouts.
const survived = 2;
const timedOut = 3;
const run = (...extra: string[]) =>
  spawnSync(
    "cargo",
    [
      "mutants",
      ...placement,
      "--baseline",
      "skip",
      "--timeout",
      "120",
      "--build-timeout",
      "600",
      "--output",
      "target",
      ...extra,
      ...scope,
    ],
    { env, stdio: "inherit" },
  ).status;
// A merge mutant under its own crate's tests rebuilds only merge; storage, which depends on it,
// rebuilds only for the few that survive, which are judged again with both crates' tests.
let status = run();
if (status === survived) {
  const missed = readFileSync("target/mutants.out/missed.txt", "utf8").split("\n").filter(Boolean);
  status = run(
    "--test-package",
    "merge",
    "--test-package",
    "storage",
    ...missed.flatMap((name) => ["--re", `^${RegExp.escape(name)}$`]),
  );
}
// A mutant that makes the suite run past the timeout (an unbounded loop) was detected, not missed.
if (status === timedOut) {
  console.log("Every surviving mutant timed out; see target/mutants.out/timeout.txt.");
  status = 0;
}
process.exitCode = status ?? 1;
