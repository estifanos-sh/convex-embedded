// The THIRD_PARTY_NOTICES an artifact carries: what it statically links or bundles beyond our own
// code, each with the license text its authors ship. `tools/build.ts` writes one beside the LICENSE
// of every package and release it makes. The Rust crates are those `cargo tree` resolves for the
// crate, target and features the artifact is built with, so the file follows `Cargo.lock` and the
// build, not a list kept by hand; the JavaScript is what tsdown wrote into the package's `dist`. It
// imports nothing outside Node: an EAS builder runs it before install.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

import { SOURCES } from "./sources.ts";

/** A workspace crate an artifact is built from, for the targets it is built for and with these features. */
export interface Linked {
  readonly crate: string;
  readonly targets: readonly string[];
  readonly features?: string;
}

/**
 * What one artifact ships: the crates it is linked from, the `dist` directory whose bundles carry
 * the JavaScript tsdown inlined, and a file to write the license and every notice into together
 * (what CocoaPods names as a pod's license).
 */
export interface Shipment {
  readonly linked: readonly Linked[];
  readonly bundled?: string;
  readonly combined?: string;
}

/** A package of either ecosystem that an artifact carries code of. */
interface Carried {
  readonly name: string;
  readonly version: string;
  readonly license: string | undefined;
  readonly directory: string;
}

const LICENSE_FILE = /^(licen[cs]e|copying|unlicense|notice)([-_.].*)?$/i;
// The comment rolldown writes over each module it inlines, relative to the build's directory.
const INLINED = /^\/\/ (\S*node_modules\/(?:@[^/]+\/)?[^/]+)\//;
const TREE_LINE = /^(\S+) v(\S+)/;

const RULE = "=".repeat(78);

const record = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);

const text = (value: unknown): string | undefined =>
  typeof value === "string" ? value : undefined;

export class Notices {
  private readonly root: string;
  private known: ReadonlyMap<string, Carried & { readonly workspace: boolean }> | undefined;

  constructor(root: string) {
    this.root = root;
  }

  render(heading: string, shipment: Shipment): string {
    const crates = new Map<string, Carried>();
    const engine = new Set<string>();
    const targets = new Set<string>();
    for (const { crate, targets: built, features } of shipment.linked) {
      for (const target of built) {
        targets.add(target);
        for (const key of this.tree(crate, target, features)) {
          const found = this.packages.get(key);
          if (found === undefined)
            throw new Error(`cargo tree names ${key}, not in cargo metadata`);
          if (found.workspace) engine.add(found.name);
          else crates.set(key, found);
        }
      }
    }
    const apache = this.terms(this.read("LICENSE"));
    const sections = [
      `${RULE}\nTHIRD-PARTY NOTICES: ${heading}\n${RULE}\n\n` +
        "Convex Embedded is released under the Apache License 2.0 (LICENSE). It includes or links\n" +
        "the software below, each under the license named with it; the files it derives from the\n" +
        "Convex SDKs are in NOTICE.",
    ];
    if (engine.has("runtime")) sections.push(this.quickjs());
    if (engine.has("icu")) sections.push(this.icu());
    if ([...targets].some((target) => target.startsWith("wasm32-wasi")))
      sections.push(this.titled("wasi-libc", this.files("tools/notices/wasi-libc")));
    if ([...targets].some((target) => /^wasm32-|android/.test(target)))
      sections.push(
        this.titled(
          "LLVM libc++, libc++abi and compiler-rt (Apache-2.0 WITH LLVM-exception)",
          this.files("tools/notices/llvm"),
        ),
      );
    if (targets.size > 0)
      sections.push(
        this.titled(
          "The Rust standard library (core, alloc, std), statically linked",
          "Licensed under the Apache License 2.0 (LICENSE) or the MIT license, at your\n" +
            `option.\n\n${this.read("tools/notices/rust/LICENSE-MIT")}`,
        ),
        this.licensed("Rust crates, statically linked", crates, apache),
      );
    if (shipment.bundled !== undefined)
      sections.push(
        this.licensed(
          "JavaScript packages bundled into dist",
          this.inlined(shipment.bundled),
          apache,
        ),
      );
    if (sections.length === 1)
      sections.push("This artifact includes no third-party software beyond the files above.");
    return `${sections.join("\n\n")}\n`;
  }

  private read(path: string): string {
    return readFileSync(join(this.root, path), "utf8");
  }

  private normal(value: string): string {
    return value.replace(/\s+/g, " ").trim();
  }

  /** An Apache License 2.0 text's terms, which the appendix's copyright line does not change. */
  private terms(value: string): string {
    return this.normal(value.split("END OF TERMS AND CONDITIONS")[0] ?? "");
  }

  /** An Apache License 2.0 text shown by reference, with the copyright its appendix names. */
  private attributed(body: string): string {
    const appendix = body.split("END OF TERMS AND CONDITIONS")[1] ?? "";
    const owners = appendix
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => /^Copyright\b/i.test(line) && !/\[(?:yyyy|name)/i.test(line));
    return [...owners, "Licensed under the Apache License, Version 2.0 (LICENSE)."].join("\n");
  }

  private titled(title: string, body: string): string {
    return `${RULE}\n${title}\n${RULE}\n\n${body.trim()}`;
  }

  /** Every file of a directory under the repository, each under its name. */
  private files(directory: string): string {
    const base = join(this.root, directory);
    return readdirSync(base)
      .sort()
      .map((name) => `--- ${name} ---\n\n${readFileSync(join(base, name), "utf8").trim()}`)
      .join("\n\n");
  }

  /** QuickJS-ng's license, and the two others its amalgamation carries in its source. */
  private quickjs(): string {
    const version = SOURCES.find(({ name }) => name === "quickjs-ng")?.version;
    return this.titled(
      `QuickJS-ng ${version ?? ""} (MIT), statically linked`,
      [
        this.read("crates/runtime/quickjs/LICENSE"),
        `--- C atomics definitions (MIT) ---\n\n${this.read("tools/notices/quickjs/atomics-LICENSE").trim()}`,
        `--- compressed Unicode tables (Unicode License v3) ---\n\n${this.read("tools/notices/quickjs/unicode-tables-LICENSE").trim()}`,
      ].join("\n\n"),
    );
  }

  private icu(): string {
    const version = SOURCES.find(({ name }) => name === "icu4c")?.version;
    return this.titled(
      `ICU4C ${version ?? ""} and its data (Unicode License v3), statically linked`,
      this.read("crates/icu/icu4c/LICENSE"),
    );
  }

  /** The packages with the license files they ship, one entry for each distinct text. */
  private licensed(title: string, found: ReadonlyMap<string, Carried>, apache: string): string {
    const texts = new Map<string, { text: string; names: Set<string> }>();
    const bare: string[] = [];
    for (const [key, each] of [...found].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
      const label = `${key} (${each.license ?? "no license field"})`;
      const files = existsSync(each.directory)
        ? readdirSync(each.directory)
            .filter(
              (name) => LICENSE_FILE.test(name) && statSync(join(each.directory, name)).isFile(),
            )
            .sort()
        : [];
      if (files.length === 0) bare.push(label);
      for (const name of files) {
        const body = readFileSync(join(each.directory, name), "utf8").trim();
        const shown = this.terms(body) === apache ? this.attributed(body) : body;
        const digest = createHash("sha256").update(shown).digest("hex");
        const entry = texts.get(digest) ?? { text: shown, names: new Set<string>() };
        entry.names.add(label);
        texts.set(digest, entry);
      }
    }
    const groups = [...texts.values()]
      .sort((a, b) => (a.text < b.text ? -1 : a.text > b.text ? 1 : 0))
      .map(({ text: body, names }) => {
        return `${[...names].sort().join("\n")}\n\n${body}`;
      });
    return this.titled(
      title,
      [
        ...groups,
        ...(bare.length === 0
          ? []
          : [
              "Packages that ship no license file, under the license their manifest names:\n" +
                bare.join("\n"),
            ]),
      ].join(`\n\n${"-".repeat(78)}\n\n`),
    );
  }

  /** Every package of `dist` that a bundle inlines: the modules rolldown labels by their path. */
  private inlined(dist: string): ReadonlyMap<string, Carried> {
    const found = new Map<string, Carried>();
    const base = resolve(dist, "..");
    const stack = [dist];
    for (let at = stack.pop(); at !== undefined; at = stack.pop()) {
      for (const entry of readdirSync(at, { withFileTypes: true })) {
        const path = join(at, entry.name);
        if (entry.isDirectory()) stack.push(path);
        else if (/\.(?:m?js|cjs)$/.test(entry.name)) {
          for (const line of readFileSync(path, "utf8").split("\n")) {
            const directory = INLINED.exec(line)?.[1];
            if (directory === undefined) continue;
            const manifest = record(
              JSON.parse(readFileSync(join(base, directory, "package.json"), "utf8")),
            );
            const name = text(manifest?.name);
            const version = text(manifest?.version);
            if (name === undefined || version === undefined)
              throw new Error(`${directory} names no package`);
            found.set(`${name} ${version}`, {
              name,
              version,
              license: text(manifest?.license),
              directory: join(base, directory),
            });
          }
        }
      }
    }
    return found;
  }

  /** The crates `crate` links for `target` with `features`: `cargo tree` over normal edges only. */
  private tree(crate: string, target: string, features: string | undefined): string[] {
    const output = execFileSync(
      "cargo",
      [
        "tree",
        "--locked",
        "--package",
        crate,
        "--target",
        target,
        ...(features === undefined ? [] : ["--features", features]),
        "--edges",
        "normal,no-proc-macro",
        "--prefix",
        "none",
        "--format",
        "{p}",
      ],
      {
        cwd: this.root,
        encoding: "utf8",
        maxBuffer: 1 << 30,
        stdio: ["ignore", "pipe", "inherit"],
      },
    );
    const keys = new Set<string>();
    for (const line of output.split("\n")) {
      const found = TREE_LINE.exec(line);
      if (found !== null) keys.add(`${found[1]} ${found[2]}`);
    }
    return [...keys];
  }

  /** Every package the lockfile can reach, by name and version, from `cargo metadata`. */
  private get packages(): ReadonlyMap<string, Carried & { readonly workspace: boolean }> {
    if (this.known !== undefined) return this.known;
    const output = execFileSync(
      "cargo",
      ["metadata", "--format-version", "1", "--locked", "--all-features"],
      {
        cwd: this.root,
        encoding: "utf8",
        maxBuffer: 1 << 30,
        stdio: ["ignore", "pipe", "inherit"],
      },
    );
    const packages = new Map<string, Carried & { readonly workspace: boolean }>();
    for (const entry of list(record(JSON.parse(output))?.packages)) {
      const found = record(entry);
      const name = text(found?.name);
      const version = text(found?.version);
      const manifest = text(found?.manifest_path);
      if (name === undefined || version === undefined || manifest === undefined) continue;
      packages.set(`${name} ${version}`, {
        name,
        version,
        license: text(found?.license),
        directory: manifest.slice(0, manifest.lastIndexOf("/")),
        workspace: found?.source === null,
      });
    }
    this.known = packages;
    return packages;
  }
}
