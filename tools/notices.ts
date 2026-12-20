// The THIRD_PARTY_NOTICES an artifact carries: what it statically links beyond our own code, each
// with the license text its authors ship. `tools/build.ts` writes one beside the LICENSE of every
// package and release it makes. The Rust crates come from `cargo metadata` for the targets the
// artifact builds, so the file follows `Cargo.lock`, not a list kept by hand. It imports nothing
// outside Node: an EAS builder runs it before install.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { SOURCES } from "./sources.ts";

/** A workspace crate an artifact is built from, and the targets it is built for. */
export interface Linked {
  readonly crate: string;
  readonly targets: readonly string[];
}

/** What one artifact ships: the crates it is linked from. */
export interface Shipment {
  readonly linked: readonly Linked[];
}

interface Crate {
  readonly name: string;
  readonly version: string;
  readonly license: string | undefined;
  readonly directory: string;
}

/** The crates a target's build links, by id, and the ids of the workspace's own. */
interface Graph {
  readonly crates: ReadonlyMap<string, Crate>;
  readonly linked: ReadonlyMap<string, readonly string[]>;
  readonly workspace: ReadonlyMap<string, string>;
}

const LICENSE_FILE = /^(licen[cs]e|copying|unlicense|notice)([-_.].*)?$/i;

const RULE = "=".repeat(78);

const record = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.fromEntries(Object.entries(value))
    : undefined;

const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);

const text = (value: unknown): string | undefined =>
  typeof value === "string" ? value : undefined;

export class Notices {
  private readonly graphs = new Map<string, Graph>();
  private readonly root: string;

  constructor(root: string) {
    this.root = root;
  }

  render(heading: string, shipment: Shipment): string {
    const crates = new Map<string, Crate>();
    const engine = new Set<string>();
    const targets = new Set<string>();
    for (const { crate, targets: built } of shipment.linked) {
      for (const target of built) {
        targets.add(target);
        const graph = this.graph(target);
        const start = graph.workspace.get(crate);
        if (start === undefined)
          throw new Error(`cargo metadata names no workspace crate ${crate}`);
        const seen = new Set<string>();
        for (const stack = [start]; stack.length > 0;) {
          const id = stack.pop();
          if (id === undefined || seen.has(id)) continue;
          seen.add(id);
          stack.push(...(graph.linked.get(id) ?? []));
        }
        for (const id of seen) {
          const found = graph.crates.get(id);
          if (found === undefined) continue;
          if (graph.workspace.get(found.name) === id) engine.add(found.name);
          else crates.set(`${found.name} ${found.version}`, found);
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
      );
    if (targets.size > 0) sections.push(this.crates(crates, apache));
    else sections.push("This artifact includes no third-party software beyond the files above.");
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

  private quickjs(): string {
    const version = SOURCES.find(({ name }) => name === "quickjs-ng")?.version;
    return this.titled(
      `QuickJS-ng ${version ?? ""} (MIT), statically linked`,
      this.read("crates/runtime/quickjs/LICENSE"),
    );
  }

  private icu(): string {
    const version = SOURCES.find(({ name }) => name === "icu4c")?.version;
    return this.titled(
      `ICU4C ${version ?? ""} and its data (Unicode License v3), statically linked`,
      this.read("crates/icu/icu4c/LICENSE"),
    );
  }

  /** The crates with the license files they ship, one entry for each distinct text. */
  private crates(crates: ReadonlyMap<string, Crate>, apache: string): string {
    const texts = new Map<string, { text: string; names: Set<string> }>();
    const bare: string[] = [];
    for (const [key, crate] of [...crates].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
      const label = `${key} (${crate.license ?? "no license field"})`;
      const files = existsSync(crate.directory)
        ? readdirSync(crate.directory)
            .filter((name) => LICENSE_FILE.test(name))
            .sort()
        : [];
      if (files.length === 0) bare.push(label);
      for (const name of files) {
        const body = readFileSync(join(crate.directory, name), "utf8").trim();
        const shown = this.terms(body) === apache ? "" : body;
        const digest = createHash("sha256").update(shown).digest("hex");
        const entry = texts.get(digest) ?? { text: shown, names: new Set<string>() };
        entry.names.add(label);
        texts.set(digest, entry);
      }
    }
    const groups = [...texts.values()]
      .sort((a, b) => (a.text < b.text ? -1 : a.text > b.text ? 1 : 0))
      .map(({ text: body, names }) => {
        const crateList = [...names].sort().join("\n");
        return body === ""
          ? `${crateList}\n\nLicensed under the Apache License, Version 2.0 (LICENSE).`
          : `${crateList}\n\n${body}`;
      });
    return this.titled(
      "Rust crates, statically linked",
      [
        ...groups,
        ...(bare.length === 0
          ? []
          : [
              "Crates that ship no license file, under the license their manifest names:\n" +
                bare.join("\n"),
            ]),
      ].join(`\n\n${"-".repeat(78)}\n\n`),
    );
  }

  private graph(target: string): Graph {
    const cached = this.graphs.get(target);
    if (cached !== undefined) return cached;
    const output = execFileSync(
      "cargo",
      [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--all-features",
        "--filter-platform",
        target,
      ],
      {
        cwd: this.root,
        encoding: "utf8",
        maxBuffer: 1 << 30,
        stdio: ["ignore", "pipe", "inherit"],
      },
    );
    const metadata = record(JSON.parse(output));
    const crates = new Map<string, Crate>();
    const workspace = new Map<string, string>();
    const procedural = new Set<string>();
    for (const entry of list(metadata?.packages)) {
      const found = record(entry);
      const id = text(found?.id);
      const name = text(found?.name);
      const version = text(found?.version);
      const manifest = text(found?.manifest_path);
      if (id === undefined || name === undefined || version === undefined || manifest === undefined)
        continue;
      crates.set(id, {
        name,
        version,
        license: text(found?.license),
        directory: manifest.slice(0, manifest.lastIndexOf("/")),
      });
      if (found?.source === null) workspace.set(name, id);
      for (const each of list(found?.targets))
        if (list(record(each)?.kind).includes("proc-macro")) procedural.add(id);
    }
    const linked = new Map<string, string[]>();
    for (const entry of list(record(metadata?.resolve)?.nodes)) {
      const node = record(entry);
      const id = text(node?.id);
      if (id === undefined) continue;
      const deps: string[] = [];
      for (const each of list(node?.deps)) {
        const dep = record(each);
        const pkg = text(dep?.pkg);
        const normal = list(dep?.dep_kinds).some((kind) => record(kind)?.kind === null);
        if (pkg !== undefined && normal && !procedural.has(pkg)) deps.push(pkg);
      }
      linked.set(id, deps);
    }
    const graph = { crates, linked, workspace };
    this.graphs.set(target, graph);
    return graph;
  }
}
