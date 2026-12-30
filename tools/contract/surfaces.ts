// The compilers' view of every boundary: rustdoc JSON for its crates, the declarations tsrs emits
// (comments removed) that each TypeScript side's roots export or name transitively, the bytes the
// store's record codecs write for its samples, and the digest of the frames the sequence codec
// writes for its fixed histories. A byte-format change made alike in both engines keeps every
// signature and still breaks older deployed peers, so the encoder's output is digested in too. For
// the same reason the bytes the deployment's own writers store are digested into `wire`
// (`stored.ts`), and the bytecode the vendored QuickJS-ng writes for a fixed program, and a fixed
// signed pack manifest's bytes, into the `runtime` identity, since QuickJS reads
// bytecode unchecked and the manifest is how a device trusts it. The QuickJS-ng patches, each
// path with its bytes' digest in applied order, are digested in as well, since a patch can change
// the interpreter's behaviour without changing the fixed program's bytecode. A peer link's bytes
// are written by QUIC and TLS releases of others, so the `link` identity digests their locked
// releases and the key exchange groups the endpoint offers, as `derive groups` prints them, beside
// the link machine's messages, apart from `wire`: an iroh upgrade holds no device from its
// deployment (docs/spec/sync/upgrade.yaml, Dependency).
import {
  execFileSync,
  spawn,
  type ExecFileSyncOptions,
  type SpawnOptions,
} from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { pathToFileURL } from "node:url";

import { runnerImport } from "vite-plus";

import { engine } from "../../packages/embedded/engine.ts";

import { SOURCES } from "../sources.ts";
import { compare, sortByOrder } from "./digests.ts";

type Crate = [name: string, documentPrivate: boolean, select: Set<string> | undefined];

// The sequence crate's wire vocabulary: the records a device pushes and the entries and answers a
// deployment sends back.
const SEQUENCE_WIRE = new Set([
  "Record",
  "Write",
  "Edit",
  "Change",
  "Entry",
  "Canon",
  "Op",
  "Answer",
  "Step",
  "Id",
  "Writer",
]);
// The remote crate's request and answer shapes, and the bounds it enforces on them.
const REMOTE_WIRE = new Set(["push", "pull", "upload"]);
// The link machine's messages, every byte after `hello` (docs/spec/sync/peers.yaml, Frozen).
const REMOTE_LINK = new Set(["link"]);
// The releases that write a link's packets and handshake under the endpoint, QUIC, TLS and the
// hybrid key share, each digested by its locked version and checksum: a bump of one changes bytes
// on the wire no signature of ours shows (docs/spec/sync/contracts.yaml, Linked).
const LINKED = ["ml-kem", "noq-proto", "rustls"];
/**
 * The crates whose API is each boundary; whether private items count (the host crate, its ABIs
 * included, is the bridge itself); and, for a crate only part of whose API crosses, the root items that do.
 */
export const CRATES: Record<string, Crate[]> = {
  wire: [
    ["sequence", false, SEQUENCE_WIRE],
    ["remote", false, REMOTE_WIRE],
  ],
  link: [
    ["sequence", false, SEQUENCE_WIRE],
    ["remote", false, REMOTE_LINK],
  ],
  storage: [
    ["binding", false, undefined],
    ["kernel", false, undefined],
    ["node", false, undefined],
    ["storage", false, undefined],
    ["value", false, undefined],
  ],
  host: [["host", true, undefined]],
  browser: [],
  runtime: [
    ["runtime", false, undefined],
    ["pack", false, undefined],
  ],
};
// The wire's roots hold the component's schema: its tables' layout is the contract's
// (docs/spec/storage/component/tables.md, Contract).
const DECLARATIONS: Record<string, string[]> = {
  wire: ["src/component/schema.ts"],
  link: [],
  storage: [
    "src/storage/call.ts",
    "src/storage/native.ts",
    "src/storage/loop.ts",
    "src/storage/artifact.ts",
  ],
  host: [
    "../platforms/react-native/specs/NativeConvexEmbedded.ts",
    "src/native/runtime.ts",
    "src/native/handle.ts",
  ],
  browser: [
    "src/browser/coordinator/protocol.ts",
    "src/worker/protocol.ts",
    "src/worker/identity.ts",
  ],
  runtime: ["src/runtime/engine.ts", "src/runtime/context/port.ts"],
};
// This script's own outputs; a surface that read them would derive an identity from itself.
const GENERATED = /(^|\/)(_generated\/|contract\/generated\.d\.ts$|contract\.d\.ts$)/;
// Dependencies are capped; the workspace's own crates build warning-free or the contract fails.
const RUSTDOC = [
  "-Z",
  "unstable-options",
  "--output-format",
  "json",
  "--cap-lints",
  "allow",
  "-D",
  "warnings",
];
const TSC = [
  "--ignoreConfig",
  "--declaration",
  "--emitDeclarationOnly",
  "--removeComments",
  "--noCheck",
  "--skipLibCheck",
  "--target",
  "esnext",
  "--module",
  "preserve",
  "--moduleResolution",
  "bundler",
  "--allowImportingTsExtensions",
  "--resolveJsonModule",
  "--types",
  "node",
  "--lib",
  "es2024,esnext.disposable",
];

export interface Surfaces {
  rust: Record<string, unknown>;
  typescript: Record<string, Record<string, string>>;
  records: string;
  frames: string;
  /** The digest of the bytes the deployment's stored layouts are written as (`stored.ts`). */
  stored: string;
  bytecode: string;
  patches: [path: string, sha256: string][];
  linked: { groups: string; crates: [name: string, version: string, checksum: string][] };
  /** Each function of the deployment the device calls by a name of its own, `derive called`. */
  called: string[];
  /** The C header the host crate's build script wrote while the host was documented. */
  header: string;
  /** The built derivations binary (`tools/derive`). */
  derive: string;
}

export const bin = (root: string, name: string): string =>
  [
    join(root, "packages/embedded/node_modules/.bin", name),
    join(root, "node_modules/.bin", name),
  ].find(existsSync) ?? name;

const read = (command: string, args: string[], options: ExecFileSyncOptions): string =>
  execFileSync(command, args, {
    ...options,
    encoding: "utf8",
    maxBuffer: 1 << 30,
    stdio: ["ignore", "pipe", "inherit"],
  }).toString();

/** Run `command` beside its siblings, its diagnostics passed on; answer what it printed. */
const running = (command: string, args: string[], options: SpawnOptions): Promise<string> =>
  new Promise((resolve, reject) => {
    const child = spawn(command, args, { ...options, stdio: ["ignore", "pipe", "inherit"] });
    const chunks: Buffer[] = [];
    child.stdout?.on("data", (chunk: Buffer) => chunks.push(chunk));
    child.once("error", reject);
    child.once("close", (code) => {
      if (code === 0) resolve(Buffer.concat(chunks).toString());
      else reject(new Error(`${command} ${args.join(" ")} failed`));
    });
  });

/** Run a cargo build into `target`; answer the messages it reports, one JSON object each. */
const cargo = async (
  root: string,
  target: string,
  [command, ...args]: string[],
  env: Record<string, string> = {},
): Promise<Json[]> => {
  const printed = await running(
    "cargo",
    [command, "--locked", "--quiet", "--message-format=json-render-diagnostics", ...args],
    { cwd: root, env: { ...process.env, ...env, CARGO_TARGET_DIR: target } },
  );
  return printed
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line));
};

/**
 * The compilers' view of every boundary. The derivations build into `target` and the crates are
 * documented into a directory of their own, so the two run at once.
 */
export const surfaces = async (root: string, target: string): Promise<Surfaces> => {
  const [built, documented] = await Promise.all([
    // The derivations run for milliseconds, so they are built for the compiler's time.
    cargo(root, target, ["build", "-p", "derive"], { CARGO_PROFILE_DEV_OPT_LEVEL: "0" }),
    crates(root, join(target, "contract")),
  ]);
  const derive: string | undefined = built.find(
    (message) => message.target?.name === "derive" && typeof message.executable === "string",
  )?.executable;
  if (derive === undefined) throw new Error("Cargo reported no derive binary");
  const run = (what: string): string => read(derive, [what], { cwd: root });
  // `engine` builds each of the component's modules as it loads, and Vite gives a load 60 seconds:
  // built here, that build finds nothing to compile.
  for (const module of ["sequence", "seal"])
    execFileSync(process.execPath, [join(root, "tools/build.ts"), module], { stdio: "inherit" });
  const { Stored } = (
    await runnerImport<typeof import("./stored.ts")>(join(import.meta.dirname, "stored.ts"), {
      plugins: [engine],
      configFile: false,
      logLevel: "silent",
      root: join(root, "packages/embedded"),
    })
  ).module;
  const patches = (SOURCES.find((each) => each.name === "quickjs-ng")?.patches ?? []).map(
    (path): [string, string] => [
      path,
      createHash("sha256")
        .update(readFileSync(join(root, path)))
        .digest("hex"),
    ],
  );
  return {
    ...documented,
    typescript: declarations(root),
    records: run("records"),
    frames: createHash("sha256").update(run("frames")).digest("hex"),
    stored: createHash("sha256")
      .update(Stored.lines(run("rows")))
      .digest("hex"),
    bytecode: createHash("sha256").update(run("bytecode")).digest("hex"),
    patches,
    linked: { groups: run("groups"), crates: linked(root) },
    called: run("called").trim().split("\n"),
    derive,
  };
};

/** The key a crate's surface is held under for one identity's selection of its root items. */
export const surfaceKey = ([name, , select]: Crate): string =>
  select === undefined ? name : `${name}:${[...select].toSorted(compare).join(",")}`;

/** Each of {@link LINKED} as `Cargo.lock` resolves it; generation fails unless it resolves once. */
const linked = (root: string): [string, string, string][] => {
  const packages = readFileSync(join(root, "Cargo.lock"), "utf8")
    .split("[[package]]")
    .map((block) => {
      const field = (key: string): string | undefined =>
        new RegExp(`^${key} = "([^"]*)"$`, "m").exec(block)?.[1];
      return [field("name"), field("version"), field("checksum")];
    });
  return LINKED.map((name) => {
    const found = packages.filter(([each]) => each === name);
    const [only] = found;
    const [, version, checksum] = only ?? [];
    if (found.length !== 1 || version === undefined || checksum === undefined) {
      throw new Error(
        `Cargo.lock resolves ${name} ${found.length} times, not once from a registry`,
      );
    }
    return [name, version, checksum];
  });
};

/**
 * Every boundary crate's API, and the host's generated C header. Both passes name the same crates
 * and features, so Cargo checks each dependency once and the second only documents: the crates
 * read for their private items first, then the rest.
 */
const crates = async (root: string, target: string): Promise<Pick<Surfaces, "rust" | "header">> => {
  // A crate several identities read part of is documented once; each reads its own root items.
  const wanted = new Map<string, Crate[]>();
  for (const crate of Object.values(CRATES).flat()) {
    wanted.set(crate[0], [...(wanted.get(crate[0]) ?? []), crate]);
  }
  const names = [...wanted.keys()].toSorted(compare);
  const rust: Record<string, unknown> = {};
  const document = async (documentPrivate: boolean): Promise<Json[]> => {
    // A document Cargo did not write again is then missing, never an earlier pass's.
    rmSync(join(target, "doc"), { recursive: true, force: true });
    const flags = documentPrivate ? [...RUSTDOC, "--document-private-items"] : RUSTDOC;
    const messages = await cargo(
      root,
      target,
      [
        "doc",
        "--no-deps",
        "--lib",
        "--features",
        "host/abi-jni",
        ...names.flatMap((name) => ["-p", name]),
      ],
      { RUSTDOCFLAGS: flags.join(" ") },
    );
    for (const name of names) {
      const selections = wanted.get(name) ?? [];
      if (selections.some(([, documented]) => documented) !== documentPrivate) continue;
      // A crate's library is named for its package, the host's apart.
      const library = name === "host" ? "convex_embedded_host" : name;
      const json = JSON.parse(readFileSync(join(target, "doc", `${library}.json`), "utf8"));
      const doc = new Rustdoc(json, documentPrivate);
      for (const selection of selections) rust[surfaceKey(selection)] = doc.read(selection[2]);
    }
    return messages;
  };
  const prefix = `path+${pathToFileURL(join(root, "crates/host")).href}#`;
  const out: string | undefined = (await document(true)).find(
    (message) =>
      message.reason === "build-script-executed" && message.package_id.startsWith(prefix),
  )?.out_dir;
  if (out === undefined) throw new Error("Cargo reported no generated host C header");
  const header = readFileSync(join(out, "convex_embedded_host.h"), "utf8");
  await document(false);
  return { rust, header };
};

const declarations = (root: string): Record<string, Record<string, string>> => {
  // The host surface reaches React Native's spec in its own package, so declarations emit from
  // `packages` and every file is named from the main package as before.
  const packages = join(root, "packages");
  const pkg = join(packages, "embedded");
  const typescript: Record<string, Record<string, string>> = {};
  for (const [name, declared] of Object.entries(DECLARATIONS)) {
    if (declared.length === 0) {
      typescript[name] = {};
      continue;
    }
    const roots = declared.map((path) => relative(packages, join(pkg, path)));
    const out = mkdtempSync(join(tmpdir(), "embedded-contract-"));
    try {
      execFileSync(bin(root, "tsrs"), [...TSC, "--rootDir", ".", "--outDir", out, ...roots], {
        cwd: packages,
        stdio: "inherit",
      });
      const reached: Record<string, string> = JSON.parse(
        read("node", [join(import.meta.dirname, "reach.ts"), out, ...roots], { cwd: root }),
      );
      typescript[name] = Object.fromEntries(
        Object.entries(reached)
          .map(([path, text]) => [relative(pkg, join(packages, path)).split("\\").join("/"), text])
          .filter(([path]) => !GENERATED.test(path))
          .toSorted(([a], [b]) => compare(a, b)),
      );
    } finally {
      rmSync(out, { recursive: true, force: true });
    }
  }
  return typescript;
};

// A crate's API as rustdoc's JSON describes it, projected to item paths and signatures. Docs,
// spans, source order and rustdoc's numeric ids are dropped, and every type names the canonical
// path of what it resolves to, so only an edit to the API itself changes the result.
type Json = Record<string, any>;

const SKIP = new Set(["id", "span", "docs", "links", "crate_id", "has_body", "visibility"]);

// The cfg predicates that select by the operating system rustdoc runs on: an item guarded by one is
// absent from the documentation on every other, so the surface leaves it out, and an identity
// derives from the contract alone (docs/spec/sync/contracts.yaml, Derived). `target_arch` and
// `unix` hold alike on every host, so the items they guard stay in it.
const MACHINE = /name: "target_(?:os|vendor|env|abi)"/;

// A `#[cfg]` is kept as a debug-printed `CfgTrace` string whose nodes carry `file:line:col` spans.
const SOURCE_SPAN = /,? ?(?:span: )?[\w./-]+\.rs:\d+:\d+: \d+:\d+ \(#\d+\)/g;

export class Rustdoc {
  readonly #index: Json;
  readonly #paths: Json;
  readonly #root: string;
  readonly #private: boolean;

  constructor(document: Json, documentPrivate: boolean) {
    this.#index = document.index;
    this.#paths = document.paths;
    this.#root = String(document.root);
    this.#private = documentPrivate;
  }

  read(select: Set<string> | undefined): Json {
    const root = this.item(this.#root);
    if (select !== undefined) {
      root.body.items = root.body.items.filter((item: Json) => select.has(item.name));
    }
    return root;
  }

  item(key: string): Json {
    const item = this.#index[key];
    const [kind, inner] = Object.entries(item.inner as Json)[0];
    return { name: item.name, kind, attrs: this.clean(item.attrs), body: this.body(kind, inner) };
  }

  body(kind: string, inner: Json): unknown {
    switch (kind) {
      case "module":
        return { items: this.items(inner.items) };
      case "struct":
        return {
          kind: this.fields(inner.kind),
          generics: this.clean(inner.generics),
          impls: this.impls(inner.impls),
        };
      case "enum":
        return {
          generics: this.clean(inner.generics),
          variants: inner.variants
            .filter((variant: unknown) => !Rustdoc.machine(this.#index[String(variant)]))
            .map((variant: unknown) => this.item(String(variant))),
          impls: this.impls(inner.impls),
        };
      case "variant":
        return { kind: this.fields(inner.kind), discriminant: inner.discriminant };
      case "trait":
        return {
          items: this.items(inner.items),
          generics: this.clean(inner.generics),
          bounds: this.clean(inner.bounds),
        };
      case "use": {
        // A re-export from a private module is the only way its item is reachable, so the item it
        // names is projected in place.
        const target = String(inner.id);
        return {
          source: inner.source,
          glob: inner.is_glob,
          item: target in this.#index ? this.item(target) : null,
        };
      }
      default:
        return this.clean(inner);
    }
  }

  items(keys: unknown[]): unknown[] {
    return sortByOrder(
      keys.filter((key) => this.visible(String(key))).map((key) => this.item(String(key))),
    );
  }

  visible(key: string): boolean {
    const item = this.#index[key];
    return (
      item !== undefined &&
      (this.#private || item.visibility === "public") &&
      !Rustdoc.machine(item)
    );
  }

  /** Whether a `#[cfg]` of the item selects it by the machine, so rustdoc shows it on some alone. */
  private static machine(item: Json): boolean {
    return (item.attrs as unknown[]).some((attr) => {
      const text = JSON.stringify(attr);
      return text.includes("CfgTrace") && MACHINE.test(text.replaceAll('\\"', '"'));
    });
  }

  impls(keys: unknown[]): unknown[] {
    const found: unknown[] = [];
    for (const key of keys) {
      const impl = this.#index[String(key)]?.inner?.impl;
      if (impl === undefined || impl === null || impl.is_synthetic || impl.blanket_impl !== null) {
        continue;
      }
      if (Rustdoc.machine(this.#index[String(key)])) continue;
      found.push(
        impl.trait === null
          ? { generics: this.clean(impl.generics), items: this.items(impl.items) }
          : { trait: this.clean(impl.trait), negative: impl.is_negative },
      );
    }
    return sortByOrder(found);
  }

  fields(kind: unknown): unknown {
    if (typeof kind !== "object" || kind === null || Array.isArray(kind)) return kind;
    const [shape, body] = Object.entries(kind as Json)[0];
    if (shape === "tuple") {
      return {
        tuple: body.map((key: unknown) => (key === null ? null : this.item(String(key as number)))),
      };
    }
    return { [shape]: { fields: this.items(body.fields), stripped: body.has_stripped_fields } };
  }

  clean(value: unknown): unknown {
    if (Array.isArray(value)) return value.map((entry) => this.clean(entry));
    if (typeof value === "string") return value.replace(SOURCE_SPAN, "");
    if (typeof value !== "object" || value === null) return value;
    const cleaned: Json = {};
    for (const [key, entry] of Object.entries(value)) {
      if (!SKIP.has(key)) cleaned[key] = this.clean(entry);
    }
    const resolved = this.#paths[String((value as Json).id)];
    // A type of another crate is named by that crate and its name: the module it sits in is the
    // crate's own layout, which `libc` differs in by operating system.
    if ("path" in value && resolved !== undefined) {
      const path: string[] = resolved.path;
      cleaned.path = resolved.crate_id === 0 ? path.join("::") : `${path[0]}::${path.at(-1)}`;
    }
    return cleaned;
  }
}
