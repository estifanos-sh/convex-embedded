import { globSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const violations = globSync("crates/{storage,remote,node}/src/**/*.rs", {
  cwd: root,
}).filter(
  (file) =>
    file !== "crates/storage/src/clock.rs" &&
    /\bSystemTime::now\s*\(/.test(readFileSync(resolve(root, file), "utf8")),
);

if (violations.length > 0) {
  throw new Error(
    `Read absolute time through the storage clock instead:\n${violations.join("\n")}`,
  );
}
