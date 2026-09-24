import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const TARGETS = ["decode_group", "update_decode", "admission"];
const [only, seconds = "60"] = process.argv.slice(2);
const targets = only === undefined || only === "all" ? TARGETS : [only];

// Seeds are every frame the protocol fixtures spell in hex, so a run starts from real traffic.
const seeds: Buffer[] = [];
const collect = (value: unknown, key = ""): void => {
  if (typeof value === "string") {
    if (/hex|frame|bytes/i.test(key) && value.length % 2 === 0 && /^[0-9a-f]*$/i.test(value)) {
      seeds.push(Buffer.from(value, "hex"));
    }
  } else if (Array.isArray(value)) {
    for (const item of value) collect(item, key);
  } else if (value !== null && typeof value === "object") {
    for (const [name, item] of Object.entries(value)) collect(item, name);
  }
};
const fixtures = [
  ...readdirSync("protocol/merge/production-codec").map(
    (name) => `protocol/merge/production-codec/${name}`,
  ),
  "protocol/merge/invalid/semantic/production.json",
  "protocol/merge/inert-frames.json",
];
for (const path of fixtures) collect(JSON.parse(readFileSync(path, "utf8")));

for (const target of targets) {
  const corpus = join("fuzz/corpus", target);
  mkdirSync(corpus, { recursive: true });
  for (const seed of seeds) {
    writeFileSync(join(corpus, createHash("sha1").update(seed).digest("hex")), seed);
  }
  execFileSync(
    "cargo",
    ["fuzz", "run", target, "--", `-max_total_time=${seconds}`, "-rss_limit_mb=4096"],
    {
      cwd: "fuzz",
      stdio: "inherit",
    },
  );
}
