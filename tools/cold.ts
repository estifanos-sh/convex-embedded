// The browser module's cold functions (`docs/spec/runtime/code.yaml`, Cold), as `tools/cold.txt`
// holds them: those no trained session ran, which `build.ts wasm` moves into the cold module.
// `packages/embedded/bench/floor.ts train` writes the file from an instrumented build's sessions;
// a function it does not name, one added or renamed since, stays in the engine, so a stale list
// costs memory and never a cold call on a trained path. It imports nothing outside Node.
import { createHash } from "node:crypto";

const HEADER =
  "# The browser module's cold functions: node packages/embedded/bench/floor.ts train writes this.\n";

export class ColdList {
  /**
   * The paths an online session reaches past its socket, which no offline session runs and no
   * live run trains: the replication driver, the core's client, supervisor and the deployment's
   * own calls over it, and the JSON sync edge. A function whose Rust symbol names one of them,
   * defined there or instantiated over its types, stays in the engine whatever the list says, so
   * a first sync never loads the cold module.
   */
  private static readonly ONLINE = [
    ["remote"],
    ["serde_json"],
    ["kernel", "client"],
    ["kernel", "replication"],
    ["kernel", "hosted"],
    ["kernel", "watches", "hosted"],
    ["storage", "json"],
    ["storage", "store", "remote"],
    ["storage", "store", "result"],
  ];
  // A v0 symbol writes a crate root as `C`, its disambiguator `s<base62>_` if any, then each
  // identifier of the path below it as its length and its text.
  private static readonly online = new RegExp(
    ColdList.ONLINE.map(
      (path) => `C(?:s[0-9A-Za-z]*_)?${path.map((part) => `${part.length}${part}`).join("")}`,
    ).join("|"),
  );

  private readonly keys: ReadonlySet<string>;

  // A plain field, not a parameter property: Node runs this file with its type stripping.
  constructor(keys: ReadonlySet<string>) {
    this.keys = keys;
  }

  /** The list `text` holds, one key a line, `#` lines aside. */
  static decode(text: string): ColdList {
    return new ColdList(
      new Set(text.split("\n").filter((line) => line !== "" && !line.startsWith("#"))),
    );
  }

  /**
   * A function's key: its name's SHA-256, 48 bits of it, with the crate disambiguators of a Rust
   * symbol (`Cs<hash>_`) dropped, so a toolchain or dependency change that rehashes every crate
   * keeps the list; two names that differ only there share a key.
   */
  static key(name: string): string {
    return createHash("sha256")
      .update(name.replace(/Cs[0-9A-Za-z]*_/g, "C"))
      .digest("hex")
      .slice(0, 12);
  }

  has(name: string): boolean {
    return this.keys.has(ColdList.key(name)) && !ColdList.online.test(name);
  }

  get size(): number {
    return this.keys.size;
  }

  encode(): string {
    return `${HEADER}${[...this.keys].sort().join("\n")}\n`;
  }
}
