import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { runnerImport } from "vite-plus";

import type { Kind } from "../src/sequence/schema";
import type { MergeField } from "../src/schema/define";
import type { Row } from "../../../docs/spec/fields/lineage.yaml";

interface Compiled {
  references(value: unknown): readonly { path: string }[];
}

interface Case {
  name: string;
  validator: unknown;
  mergeFields: MergeField[];
  value: unknown;
  pointers: string[];
}

/** The deployment's id walk ({@link Row}) over `idwalk.json`; `bench scale idwalk` the device's. */
const root = fileURLToPath(new URL("../", import.meta.url));
const load = async <T>(path: string): Promise<T> =>
  (await runnerImport<T>(`${root}${path}`, { configFile: false, logLevel: "silent", root })).module;

const { Walk } = await load<{
  Walk: { compile(validator: unknown, declared?: Kind): Compiled };
}>("src/schema/id.ts");
const { Kinds } = await load<{ Kinds: { of(definition: MergeField): Kind } }>(
  "src/server/kinds.ts",
);
const { cases }: { cases: Case[] } = JSON.parse(
  readFileSync(new URL("./idwalk.json", import.meta.url), "utf8"),
);

let held = true;
for (const { name, validator, mergeFields, value, pointers } of cases) {
  const fields = mergeFields.map((field): [string, Kind] => [field.field, Kinds.of(field)]);
  const walk = Walk.compile(validator, { kind: "map", fields });
  const order = (left: string, right: string) => (left < right ? -1 : left > right ? 1 : 0);
  const found = walk
    .references(value)
    .map(({ path }) => path)
    .sort(order);
  const same = JSON.stringify(found) === JSON.stringify([...pointers].sort(order));
  console.log(`idwalk ${same ? "held" : "broken"} ${name}: ${found.join(" ")}`);
  held &&= same;
}
process.exit(held ? 0 : 1);
