// The hash domains `DIGEST_DECLARATION` registers, and the fixture each one must reproduce. Each
// fixture is its domain's digest over fixed parts, derived here from the declaration alone with
// `node:crypto`, so Rust's `Hasher` and TypeScript's are each held to a third implementation
// rather than to one another.
import { createHash, createHmac } from "node:crypto";

interface Entry {
  path: string;
  hash: "sha256" | "content" | "hmac";
  about: string;
}

const HASHES = new Set(["sha256", "content", "hmac"]);
const TEXT = Buffer.from("convex-embedded");
const FIXED = Buffer.from(Array.from({ length: 32 }, (_, at) => at));
const SECRET = Buffer.from(Array.from({ length: 32 }, (_, at) => 32 + at));
const KINDS: Array<[string, string[]]> = [
  ["Domain", ["sha256", "content"]],
  ["Keyed", ["hmac"]],
];

const length = (bytes: Buffer): Buffer => {
  const framed = Buffer.alloc(4);
  framed.writeUInt32BE(bytes.length);
  return framed;
};

export const constant = (name: string): string => name.replace(/([A-Z])/g, "_$1").toUpperCase();

export class Digests {
  readonly domains: Record<string, Entry>;

  constructor(domains: Record<string, Entry>) {
    this.domains = domains;
  }

  static decode(declared: unknown): Digests | undefined {
    if (typeof declared !== "object" || declared === null) return undefined;
    const entries = Object.entries(declared);
    if (entries.length === 0) return undefined;
    const paths = new Set<string>();
    for (const [name, entry] of entries) {
      if (
        !/^[a-z][A-Za-z0-9]*$/.test(name) ||
        typeof entry !== "object" ||
        entry === null ||
        Object.keys(entry).toSorted().join() !== "about,hash,path" ||
        typeof entry.path !== "string" ||
        !/^[a-z][a-z0-9-]*(\/[a-z][a-z0-9-]*)*$/.test(entry.path) ||
        paths.has(entry.path) ||
        !HASHES.has(entry.hash) ||
        typeof entry.about !== "string"
      ) {
        return undefined;
      }
      paths.add(entry.path);
    }
    return new Digests(declared as Record<string, Entry>);
  }

  spelling(name: string): string {
    const entry = this.domains[name];
    return entry.hash === "content" ? "" : `convex-embedded/${entry.path}\0`;
  }

  /** The digest of `name` over the fixed parts, as lowercase hex. */
  fixture(name: string): string {
    const empty = Buffer.alloc(0);
    const message = Buffer.concat([
      Buffer.from(this.spelling(name)),
      length(empty),
      length(TEXT),
      TEXT,
      FIXED,
    ]);
    const hash =
      this.domains[name].hash === "hmac" ? createHmac("sha256", SECRET) : createHash("sha256");
    return hash.update(message).digest("hex");
  }

  /** Every domain's fixture, a line each: its constant name and its hex digest. */
  get fixtures(): string {
    return Object.keys(this.domains)
      .map((name) => `${constant(name)} ${this.fixture(name)}\n`)
      .join("");
  }

  named(hashes: string[]): string[] {
    return Object.keys(this.domains).filter((name) => hashes.includes(this.domains[name].hash));
  }

  rust(header: string): string {
    const blocks = KINDS.map(([kind, hashes]) => {
      const names = this.named(hashes);
      const constants = names
        .map(
          (name) =>
            `    /// ${this.domains[name].about}\n    pub const ${constant(name)}: Self = ` +
            `Self::new(b"${this.spelling(name).replace("\0", "\\0")}");\n`,
        )
        .join("");
      const listed = names.map(
        (name) => `        ("${constant(name)}", Self::${constant(name)}),\n`,
      );
      return (
        `impl ${kind} {\n${constants}` +
        "\n    /// Every registered domain of this kind, by name: what the fixtures\n" +
        "    /// enumerate.\n" +
        `    pub const ALL: &[(&str, Self)] = &[\n${listed.join("")}    ];\n}\n`
      );
    });
    return (
      `${header}//! Every registered hash domain, declared once` +
      " (`packages/embedded/src/contract/digest.ts`).\n\n" +
      "use crate::digest::{Domain, Keyed};\n\n" +
      blocks.join("\n")
    );
  }

  typescript(header: string): string {
    const blocks = KINDS.map(([kind, hashes]) => {
      const names = this.named(hashes);
      const constants = names
        .map(
          (name) =>
            `  /** ${this.domains[name].about} */\n  static readonly ${constant(name)} = ` +
            `new ${kind}(${JSON.stringify(this.spelling(name).replace(/\0+$/, ""))});\n`,
        )
        .join("");
      const listed = names.map((name) => `    ["${constant(name)}", ${kind}.${constant(name)}],\n`);
      return (
        `export class ${kind} {\n` +
        "  readonly #bytes: Uint8Array;\n\n" +
        "  private constructor(spelling: string) {\n" +
        "    this.#bytes = new TextEncoder().encode(\n" +
        '      spelling === "" ? "" : `${spelling}\\0`,\n' +
        "    );\n" +
        "  }\n\n" +
        "  /** What a hash under this domain writes first. */\n" +
        "  get bytes(): Uint8Array {\n" +
        "    return this.#bytes;\n" +
        "  }\n\n" +
        constants +
        "\n  /** Every registered domain of this kind, by name: what the fixtures enumerate.\n" +
        "   */\n" +
        `  static readonly ALL: readonly (readonly [string, ${kind}])[] = [\n${listed.join("")}  ];\n}\n`
      );
    });
    return (
      `${header}/** Every registered hash domain, declared once` +
      " (`src/contract/digest.ts`). */\n" +
      blocks.join("\n")
    );
  }
}
