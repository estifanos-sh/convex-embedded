// The listed reds, one row a file, `reds/<side>/<name>.json`, named for what identifies the row, so
// two lanes adding different rows never touch one file and one row is never listed twice. The Rust
// harnesses embed the same files (`bench/trace/build.rs`).
import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";

import { type Json, record, text } from "../runner/json.ts";

/** What says which red a row lists; every other field changes under the same name. */
const IDENTITY = [
  "side",
  "harness",
  "item",
  "gate",
  "check",
  "kind",
  "axis",
  "op",
  "counter",
  "class",
  "entropy",
  "steps",
];

const PACKAGE = "/packages/embedded/";

/** `bench/oracle/reds/`, from this module's source or its bundle under the package's
 * `node_modules/.cache` (`oracle.config.ts`). */
const DIRECTORY = new URL(
  "bench/oracle/reds/",
  import.meta.url.slice(0, import.meta.url.lastIndexOf(PACKAGE) + PACKAGE.length),
);

/** `value` spelled with every object's keys in order. */
const spelled = (value: unknown): string =>
  JSON.stringify(value, (_, held: unknown) =>
    record(held)
      ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : 1)))
      : held,
  );

export class Reds {
  /** Every listed row, by side then file name, in whatever order the file system lists them.
   * Throws on a file that holds no row, or one under another name than its row's. */
  static load(this: void): Json[] {
    return readdirSync(DIRECTORY, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map(({ name }) => name)
      .sort()
      .flatMap((side) =>
        readdirSync(new URL(`${side}/`, DIRECTORY))
          .filter((name) => name.endsWith(".json"))
          .sort()
          .map((name) => Reds.#read(`${side}/${name}`)),
      );
  }

  /** Where under `bench/oracle/reds/` `row` is listed. An entropy of 0 is none
   * (`bench-core scale oracle` reads both alike). */
  static path(this: void, row: Json): string {
    const identity = IDENTITY.flatMap((field) =>
      row[field] === undefined || (field === "entropy" && row[field] === 0)
        ? []
        : [[field, row[field]]],
    );
    const words = ["harness", "item", "gate", "check", "kind", "axis", "op", "counter", "class"]
      .flatMap((field) => (typeof row[field] === "string" ? [row[field]] : []))
      .join(" ");
    const slug = words
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .slice(0, 60)
      .replace(/^-|-$/g, "");
    const digest = createHash("sha256")
      .update(spelled(Object.fromEntries(identity)))
      .digest("hex");
    return `${text(row.side)}/${slug}-${digest.slice(0, 16)}.json`;
  }

  static #read(path: string): Json {
    const at = `bench/oracle/reds/${path}`;
    let row: unknown;
    try {
      row = JSON.parse(readFileSync(new URL(path, DIRECTORY), "utf8"));
    } catch (error) {
      throw new TypeError(`${at} holds no JSON`, { cause: error });
    }
    if (!record(row)) throw new TypeError(`${at} holds no row`);
    const named = Reds.path(row);
    if (named !== path) throw new TypeError(`${at} holds the row named bench/oracle/reds/${named}`);
    return row;
  }
}
