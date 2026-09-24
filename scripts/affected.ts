import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

// The `change` task writes the working-copy change here; this task caches on its contents.
const changed = [
  ...readFileSync("target/change.diff", "utf8").matchAll(/^diff --git a\/\S+ b\/(\S+)$/gm),
].map((match) => match[1]);

const crates = new Set<string>();
for (const path of changed) {
  const crate = /^crates\/([^/]+)\//.exec(path)?.[1];
  const name =
    crate === undefined
      ? undefined
      : /^name\s*=\s*"([^"]+)"/m.exec(readFileSync(`crates/${crate}/Cargo.toml`, "utf8"))?.[1];
  if (name !== undefined) {
    crates.add(name);
  } else if (path.startsWith("vendor/turso-core/")) {
    crates.add("turso_core");
  } else if (path.startsWith("protocol/merge/")) {
    crates.add("merge").add("storage");
  } else if (path === "Cargo.toml" || path === "Cargo.lock" || path === "rust-toolchain.toml") {
    crates.add("*");
  }
}

if (crates.size === 0) {
  console.log("No Rust crate changed in the working-copy change.");
  process.exit(0);
}
const filter = crates.has("*")
  ? "all()"
  : [...crates].map((crate) => `rdeps(${crate})`).join(" | ");
console.log(`nextest filter: ${filter}`);
execFileSync(
  "cargo",
  [
    "nextest",
    "run",
    "--workspace",
    "--all-features",
    "--locked",
    "-E",
    filter,
    ...process.argv.slice(2),
  ],
  { stdio: "inherit" },
);
