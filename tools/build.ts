// Builds a shipped Rust artifact and proves it was built as its profile says: the browser module
// (`wasm`), the Node addon (`native`), the mobile libraries (`mobile`), QuickJS-ng's pack compiler and the gate runner (`runtime`), the
// pack compiler for linux-x64-gnu built in Docker (`linux`), or
// everything `npm pack` ships (`all`). Cargo can silently drop a
// profile setting (it dropped `lto` while the root crate also had an `rlib` crate type), so each
// setting is read back from the root rustc invocation in cargo's verbose log, never inferred from
// the artifact's size. It imports nothing outside Node: an EAS builder runs it before install.
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import {
  appendFileSync,
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  lstatSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { cpus, homedir, tmpdir } from "node:os";
import { delimiter, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { Capabilities } from "./cold.ts";
import { Dataset } from "./icu.ts";
import { Notices, type Shipment } from "./notices.ts";
import { Failure, SOURCES, source } from "./sources.ts";

type Env = Record<string, string | undefined>;
type Settings = Record<string, unknown>;

const ROOT = dirname(dirname(fileURLToPath(import.meta.url)));
const PACKAGE = join(ROOT, "packages/embedded");
// The packages published in lockstep with `PACKAGE`: a Node platform's addon and pack compiler each,
// and React Native's module.
const PLATFORMS = join(ROOT, "packages/platforms");
const REACT_NATIVE = join(PLATFORMS, "react-native");
if (existsSync(join(ROOT, ".env.local"))) process.loadEnvFile(join(ROOT, ".env.local"));
// The macOS the Node addon and the pack compiler run on, which rustc and `cc` read from here.
process.env.MACOSX_DEPLOYMENT_TARGET = "15.0";
const TARGET = process.env.CARGO_TARGET_DIR
  ? resolve(ROOT, process.env.CARGO_TARGET_DIR)
  : join(ROOT, "target");
const VP = process.env.CONVEX_EMBEDDED_VP || join(ROOT, "node_modules/.bin/vp");
// `prepare` installs rustup without touching a shell's PATH, so a later phase of the same machine's
// build (an EAS post-install hook) finds it here.
process.env.PATH = [
  process.env.PATH ?? "",
  join(process.env.CARGO_HOME ?? join(homedir(), ".cargo"), "bin"),
].join(delimiter);
// `cargo rustc` builds the library as this one crate type: beside an `rlib`, cargo would drop the
// profile's LTO.
const LIBRARY = ["--lib", "--verbose", "--crate-type"];
// The native and mobile libraries carry no panic locations, as `.cargo/config.toml` has the browser
// module's: a panic still ends its store as `EMBEDDED_INVARIANT`, and only its file:line is lost.
// Joined after each target's own rustflags.
const LOCATIONS = ["--config", `target.'cfg(all())'.rustflags=["-Zlocation-detail=none"]`];
// `tools/pin.ts` pins each crate's id, so a shipped native build names its own functions the same on
// every target, which is what LLVM matches a profile on.
const PINNED: Env = { RUSTC_WRAPPER: join(ROOT, "tools/pin.ts") };
const rustflags = (...flags: string[]): string[] => [
  "--config",
  `target.'cfg(all())'.rustflags=[${["-Zlocation-detail=none", ...flags].map((flag) => JSON.stringify(flag)).join(", ")}]`,
];
const MEMORY_SECTION = "convex-embedded.memory";
const ICU_SECTION = "convex-embedded.icu";
const COLD_SECTION = "convex-embedded.cold";
const PLACEHOLDERS_SECTION = "convex-embedded.placeholders";
// Each capability module's name, which the bench reads to say which ones a session loaded.
const CAPABILITY_SECTION = "convex-embedded.capability";
// A module with no sections, which every module's encoding starts from.
const EMPTY_MODULE = Buffer.from([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
const PAGE = 65536;
// Every engine with OPFS sync access handles runs SIMD (Chrome 91, Firefox 89, Safari 16.4), and
// LLVM lowers memcpy and memset to v128 loads and stores: 2% smaller in brotli at no cost in speed.
// docs/engineering/size.yaml, Browser
const WASM_FEATURES = ["+simd128"];
const BUILD_STD = {
  // Rebuilds std size-optimized; panic_abort must be listed or the build fails with a duplicate
  // lang item.
  CARGO_UNSTABLE_BUILD_STD: "std,panic_abort",
  CARGO_UNSTABLE_BUILD_STD_FEATURES: "optimize_for_size",
};

const fail = (message: string): never => {
  throw new Failure(message);
};

/** `value` as a WASM unsigned LEB128. */
const leb = (value: number): number[] => {
  const bytes: number[] = [];
  for (let rest = value; ; rest = Math.floor(rest / 128)) {
    if (rest < 128) return [...bytes, rest];
    bytes.push((rest % 128) | 0x80);
  }
};

/** `value` as a WASM signed LEB128. */
const sleb = (value: number): number[] => {
  const bytes: number[] = [];
  for (let rest = value; ; rest >>= 7) {
    const byte = rest & 0x7f;
    if ((rest >> 7 === 0 && (byte & 0x40) === 0) || (rest >> 7 === -1 && (byte & 0x40) !== 0))
      return [...bytes, byte];
    bytes.push(byte | 0x80);
  }
};

const run = (command: string, args: string[], options: { cwd?: string; env?: Env } = {}): void => {
  const result = spawnSync(command, args, {
    cwd: options.cwd ?? ROOT,
    env: { ...process.env, ...options.env },
    stdio: "inherit",
  });
  if (result.status !== 0) fail(`${command} ${args.join(" ")} exited ${result.status}`);
};

const read = (command: string, args: string[], options: { cwd?: string; env?: Env } = {}): string =>
  execFileSync(command, args, {
    cwd: options.cwd ?? ROOT,
    env: { ...process.env, ...options.env },
    encoding: "utf8",
    maxBuffer: 1 << 30,
    stdio: ["ignore", "pipe", "inherit"],
  });

/**
 * The bench's software passkey (`packages/embedded/bench/scale/passkey.ts`) signs the enterprise
 * run's devices in and never ships: a shipped tree that names it refuses every build, as the
 * `engines` check refuses the bench's stock iroh.
 */
const BENCH_PASSKEYS = String.raw`bench/scale/passkey`;
const SHIPPED = [
  "packages/embedded/src",
  "packages/swift",
  "packages/kotlin",
  "packages/platforms",
  "demos/notes",
];

// Build and tool output beside the sources, which a shipped tree never names the bench's passkeys in.
const GENERATED = new Set([
  "node_modules",
  "dist",
  "build",
  ".build",
  ".gradle",
  ".cxx",
  ".kotlin",
  ".swiftpm",
  "xcuserdata",
  "Pods",
  ".expo",
  "DerivedData",
  "jniLibs",
]);
// What `mobile`, `native`, `icu` and `packer` place in the tree, which is binary.
const PLACED = new Set([
  "packages/platforms/react-native/native",
  "packages/platforms/react-native/icu",
  "packages/swift/ConvexEmbedded.xcframework",
]);
const BINARY = /\.(?:node|so|a|dylib|wasm|pack|aar|jar|dat|bin|png|jpe?g|ttf|otf)$|^pack$/;

/** The checkout's own files, read from the tree so a container without git or `.git` checks the same set. */
const fenced = (): void => {
  const named: string[] = [];
  const pattern = new RegExp(BENCH_PASSKEYS);
  const walk = (directory: string): void => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) {
        if (!GENERATED.has(entry.name) && !PLACED.has(relative(ROOT, path))) walk(path);
      } else if (
        entry.isFile() &&
        !BINARY.test(entry.name) &&
        pattern.test(readFileSync(path, "latin1"))
      )
        named.push(relative(ROOT, path));
    }
  };
  for (const each of SHIPPED) walk(join(ROOT, each));
  if (named.length > 0) fail(`shipped files name the bench's passkeys: ${named.sort().join(", ")}`);
};

/** Run cargo with its output in a fresh log, which the profile check reads back. */
const cargo = (name: string, args: string[], env: Env = {}): string => {
  const log = join(TARGET, "build", `${name}.log`);
  mkdirSync(dirname(log), { recursive: true });
  console.log(`cargo output: ${log}`);
  const result = spawnSync("cargo", args, {
    cwd: ROOT,
    env: { ...process.env, ...env },
    encoding: "utf8",
    maxBuffer: 1 << 30,
  });
  writeFileSync(log, `${result.stdout ?? ""}${result.stderr ?? ""}`);
  if (result.status !== 0) {
    const tail = readFileSync(log, "utf8").trimEnd().split("\n").slice(-40).join("\n");
    fail(`cargo ${args.join(" ")} exited ${result.status}\n${tail}`);
  }
  return log;
};

/** The `[profile.*]` tables of a Cargo manifest: `key = value` with strings, integers and bools. */
const profiles = (manifest: string): Record<string, Settings> => {
  const found: Record<string, Settings> = {};
  let table: Settings | undefined;
  for (const raw of readFileSync(manifest, "utf8").split("\n")) {
    const line = raw.replace(/\s+#.*$/, "").trim();
    if (line === "" || line.startsWith("#")) continue;
    const header = /^\[([^\]]+)\]$/.exec(line);
    if (header) {
      const path = header[1].split(".").map((part) => part.trim().replace(/^"(.*)"$/, "$1"));
      if (path[0] !== "profile" || path.length < 2) {
        table = undefined;
        continue;
      }
      table = found[path[1]] ??= {};
      for (const key of path.slice(2)) table = (table[key] ??= {}) as Settings;
      continue;
    }
    const assignment = /^([A-Za-z0-9_-]+)\s*=\s*(.+)$/.exec(line);
    if (table === undefined || assignment === null) continue;
    const text = assignment[2];
    table[assignment[1]] = /^["']/.test(text)
      ? text.slice(1, -1)
      : text === "true" || text === "false"
        ? text === "true"
        : Number(text.replaceAll("_", ""));
  }
  return found;
};

const DEFAULTS: Record<string, Settings> = {
  release: { "opt-level": 3, "codegen-units": 16, lto: false },
  dev: { "opt-level": 0, "codegen-units": 256, lto: false },
};

/** A profile's effective settings: its inheritance chain, then cargo's environment overrides. */
const profile = (name: string, env: Env = process.env): Settings => {
  const all = profiles(join(ROOT, "Cargo.toml"));
  const chain: string[] = [];
  for (let at: string | undefined = name; at !== undefined;) {
    chain.push(at);
    const inherits: unknown = all[at]?.inherits;
    at = typeof inherits === "string" ? inherits : undefined;
  }
  const settings: Settings = {};
  for (const link of chain.reverse()) {
    Object.assign(settings, DEFAULTS[link] ?? {}, all[link] ?? {});
    const prefix = `CARGO_PROFILE_${link.toUpperCase().replaceAll("-", "_")}_`;
    for (const [variable, value] of Object.entries(env)) {
      if (!variable.startsWith(prefix) || value === undefined) continue;
      const key = variable.slice(prefix.length).toLowerCase().replaceAll("_", "-");
      settings[key] = value === "true" ? true : value === "false" ? false : value;
    }
  }
  return settings;
};

const CODEGEN = ["opt-level", "codegen-units", "strip", "panic"];
// A setting rustc takes by default, so cargo passes no flag for it.
const IMPLIED: Record<string, string> = { strip: "none", panic: "unwind" };
const OPTION = /(?:^|\s)-C\s*([a-z-]+)(?:=(\S+?))?(?=\s|`|$)/g;

const options = (invocation: string): Array<[string, string]> =>
  [...invocation.matchAll(OPTION)].map((match) => [match[1], match[2] ?? ""]);

const mismatched = (invocation: string, settings: Settings): string[] => {
  const applied = new Map(options(invocation));
  return CODEGEN.filter(
    (key) => key in settings && (applied.get(key) ?? IMPLIED[key]) !== String(settings[key]),
  ).map((key) => `${key}=${String(settings[key])}`);
};

/**
 * Check a build's root invocation against `settings`, each overridden package against its own,
 * and the root and `std` (built with the `std` feature) against every target feature.
 */
const verify = (
  log: string,
  pkg: string,
  crate: string,
  settings: Settings,
  std?: string,
  features: string[] = [],
  shipped = false,
  profiled?: string,
): void => {
  const lines = readFileSync(log, "utf8").split("\n");
  if (shipped) {
    const measured = lines.filter(
      (line) =>
        line.includes("Running `") && /feature="(counters|heap)"/.test(line.replaceAll("\\", "")),
    );
    if (measured.length > 0) {
      return fail(`the ${crate} build enables the bench's counters or heap (log: ${log})`);
    }
  }
  const invocations = new Map<string, string>();
  for (const line of lines) {
    const name = line.includes("Running `") ? /--crate-name (\S+)/.exec(line) : null;
    if (name) invocations.set(name[1], line);
  }
  const fresh = (name: string): boolean => lines.some((line) => line.includes(`Fresh ${name} `));
  const root = invocations.get(crate);
  if (root === undefined) {
    if (fresh(pkg)) return;
    return fail(`the ${crate} build: no rustc in ${log}`);
  }
  const overrides = (settings.package ?? {}) as Record<string, Settings>;
  const missing = mismatched(root, { ...settings, ...overrides[pkg] });
  const lto = (settings.lto ?? false) as string | boolean;
  if (![false, "off", "false"].includes(lto) && !options(root).some(([key]) => key === "lto")) {
    missing.push(`lto=${String(lto)}`);
  }
  for (const [name, override] of Object.entries(overrides)) {
    const invocation = invocations.get(name.replaceAll("-", "_"));
    if (invocation !== undefined && name !== pkg) {
      missing.push(...mismatched(invocation, override).map((flag) => `${name} ${flag}`));
    }
  }
  const core = invocations.get("core");
  if (
    std !== undefined &&
    ((core === undefined && !fresh("core")) ||
      (core !== undefined && !core.includes(`feature="${std}"`)))
  ) {
    missing.push(`build-std feature ${std}`);
  }
  for (const [name, invocation] of [
    [crate, root],
    ["core", core],
  ] as const) {
    if (invocation === undefined) continue;
    const applied = options(invocation);
    for (const feature of features) {
      if (!applied.some(([key, value]) => key === "target-feature" && value === feature)) {
        missing.push(`${name} target-feature=${feature}`);
      }
    }
  }
  if (profiled !== undefined) {
    for (const [name, invocation] of invocations) {
      if (!/ --target /.test(invocation)) continue;
      if (
        !options(invocation).some(([key, value]) => key === "profile-use" && value === profiled)
      ) {
        missing.push(`${name} profile-use`);
      }
    }
  }
  if (missing.length > 0) {
    fail(`the ${crate} build: cargo did not apply ${missing.join(", ")} (log: ${log})`);
  }
};

const contract = (source: string, name: string): string => {
  const text = readFileSync(join(PACKAGE, source), "utf8");
  return new RegExp(`${name}\\s*=\\s*"([^"]+)"`).exec(text)?.[1] ?? fail(`no ${name} in ${source}`);
};

/** Copy to a fresh inode: macOS caches a code signature per file, so a rewrite in place is killed. */
const place = (source: string, destination: string): void => {
  if (!existsSync(source)) fail(`no artifact at ${source}`);
  mkdirSync(dirname(destination), { recursive: true });
  rmSync(destination, { force: true });
  copyFileSync(source, destination);
};

const addonTarget = (): string => {
  const { platform, arch } = process;
  if (platform !== "linux") return `${platform}-${arch}`;
  const header = process.report.getReport() as { header?: { glibcVersionRuntime?: string } };
  return `linux-${arch}-${header.header?.glibcVersionRuntime ? "gnu" : "musl"}`;
};

const hostTriple = (): string =>
  /^host: (\S+)$/m.exec(read("rustc", ["-vV"]))?.[1] ?? fail("rustc -vV names no host");

const LIBRARY_FILE = { darwin: "libnode.dylib", win32: "node.dll" }[process.platform as string];

/**
 * The profile every shipped native library is built with: the Node addon built instrumented for the
 * host (`-Cprofile-generate`), the training workloads (`packages/embedded/bench/pgo.ts`) run
 * through it offline, the raw profiles merged by the toolchain's `llvm-profdata`. The mobile
 * libraries build from this host profile too: LLVM matches a function by its name, so a function
 * whose crate is built differently for a target (`cfg`, features) has no profile and is built
 * without one (`docs/engineering/size.yaml`, Profiles).
 */
const profdata = (): string => {
  const tool = join(
    read("rustc", ["--print", "sysroot"]).trim(),
    "lib/rustlib",
    hostTriple(),
    "bin/llvm-profdata",
  );
  if (!existsSync(tool)) fail(`no ${tool}: rustup component add llvm-tools`);
  return tool;
};

const CRATES = ["core", "alloc", "std", "hashbrown"];
const PROBE = `pub fn f(n: u8) -> usize {
    let mut v: Vec<u8> = Vec::new();
    v.push(n);
    let o: Option<u8> = v.first().copied();
    let mut m = std::collections::HashMap::<u8, u8>::new();
    m.insert(n, o.unwrap());
    v.len() + m.len()
}
`;

/**
 * The ids rustc gives the prebuilt \`core\`, \`alloc\`, \`std\` and \`hashbrown\` of \`triple\` in a v0 symbol
 * (\`Cs<id>_4core\`), read from a probe compiled to IR: they differ per target, and a function that
 * instantiates a std generic carries them in its name.
 */
const standardIds = (triple: string): Map<string, string> => {
  const directory = join(TARGET, "pgo", "probe");
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, "probe.rs"), PROBE);
  const ir = join(directory, `${triple}.ll`);
  run("rustc", [
    "--crate-type=lib",
    "--target",
    triple,
    "-Csymbol-mangling-version=v0",
    "-Copt-level=0",
    "--emit=llvm-ir",
    "-o",
    ir,
    join(directory, "probe.rs"),
  ]);
  const text = readFileSync(ir, "utf8");
  const ids = new Map<string, string>();
  for (const name of CRATES) {
    const found = new RegExp(`Cs([0-9A-Za-z]+)_${name.length}${name}`).exec(text);
    if (found?.[1] === undefined) fail(`no ${name} id in the probe for ${triple}`);
    else ids.set(name, found[1]);
  }
  return ids;
};

/**
 * The host profile with each standard crate's id renamed to \`triple\`'s: a name's backward references
 * are offsets into it, so only an id of the same length can be renamed without breaking them, and
 * the rest stay the host's (their functions go unprofiled).
 */
const retarget = (merged: string, triple: string): string => {
  const host = hostTriple();
  if (triple === host) return merged;
  const retargeted = merged.replace(/\.profdata$/, `-${triple}.profdata`);
  if (existsSync(retargeted)) return retargeted;
  const from = standardIds(host);
  const to = standardIds(triple);
  const tool = profdata();
  const text = `${retargeted}.txt`;
  run(tool, ["merge", "--text", "-o", text, merged]);
  let body = readFileSync(text, "utf8");
  for (const name of CRATES) {
    const [old, next] = [from.get(name) ?? "", to.get(name) ?? ""];
    if (old.length === next.length)
      body = body.replaceAll(`Cs${old}_${name.length}${name}`, `Cs${next}_${name.length}${name}`);
  }
  writeFileSync(text, body);
  run(tool, ["merge", "-o", retargeted, text]);
  rmSync(text, { force: true });
  return retargeted;
};

const training = (merged: string): void => {
  const directory = join(TARGET, "pgo");
  if (!existsSync(join(ROOT, "node_modules/.bin/vp")) && !process.env.CONVEX_EMBEDDED_VP) {
    fail(
      `no profile ${merged}: training needs the installed workspace (vp install), so a build that runs before install takes it from the build inputs, where \`node tools/build.ts pgo\` left it`,
    );
  }
  const raw = join(directory, "raw");
  const host = hostTriple();
  // Cargo does not fingerprint the wrapper, so an instrumented build of other sources starts clean.
  rmSync(join(directory, "generate"), { recursive: true, force: true });
  rmSync(raw, { recursive: true, force: true });
  mkdirSync(raw, { recursive: true });
  const instrumented = cargo(
    "native-generate",
    [
      "rustc",
      "-p",
      "node",
      ...LIBRARY,
      "cdylib",
      "--profile",
      "release-native",
      "--target",
      host,
      ...rustflags(`-Cprofile-generate=${raw}`),
      "--locked",
    ],
    { ...PINNED, CARGO_TARGET_DIR: join(directory, "generate") },
  );
  verify(instrumented, "node", "node", profile("release-native"));
  const addon = join(directory, "convex-embedded.node");
  place(join(directory, "generate", host, "release-native", LIBRARY_FILE ?? "libnode.so"), addon);
  packer();
  icuData();
  run(VP, ["pack"], { cwd: PACKAGE });
  run(VP, ["build", "--config", "bench/node.config.ts"], { cwd: PACKAGE });
  const stores = mkdtempSync(join(directory, "stores-"));
  run("node", [join(PACKAGE, "node_modules/.cache/linear-node-build/pgo.mjs"), stores], {
    env: { CONVEX_EMBEDDED_NATIVE: addon },
  });
  rmSync(stores, { recursive: true, force: true });
  const tool = profdata();
  run(tool, ["merge", "-o", merged, raw]);
  const total = /Total functions: (\d+)/.exec(read(tool, ["show", merged]))?.[1];
  console.log(`profile: ${total ?? "?"} functions, ${statSync(merged).size} bytes`);
};

/** What decides a profile: the sources it is trained on and the toolchain and wrapper that name their functions. */
const sourceDigest = (): string => {
  const hash = createHash("sha256");
  const walk = (path: string): void => {
    if (statSync(path).isDirectory()) {
      for (const entry of readdirSync(path).sort()) walk(join(path, entry));
    } else hash.update(relative(ROOT, path)).update(readFileSync(path));
  };
  for (const path of [
    "crates",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "tools/pin.ts",
    "packages/embedded/bench/pgo.ts",
  ])
    walk(join(ROOT, path));
  return hash.digest("hex").slice(0, 16);
};

class Trained {
  #merged: string | undefined;

  get merged(): string {
    if (this.#merged !== undefined) return this.#merged;
    const merged = join(TARGET, "pgo", `${sourceDigest()}.profdata`);
    if (!existsSync(merged)) training(merged);
    this.#merged = merged;
    return merged;
  }
}

const trained = new Trained();

/** The flags that build a shipped native library with the profile, which a run trains once. */
const profiled = (triple = hostTriple()): { file: string; flags: string[] } => {
  const file = retarget(trained.merged, triple);
  return {
    file,
    flags: rustflags(`-Cprofile-use=${file}`, "-Cllvm-args=-pgo-warn-missing-function=false"),
  };
};

// The module the Convex component runs, at most its linear memory's 64 MiB.
const sequence = (): string => {
  const target = join(TARGET, "component");
  const rustflags = [
    ...WASM_FEATURES.map((feature) => `-Ctarget-feature=${feature}`),
    "-Clink-arg=--max-memory=67108864",
  ];
  const log = cargo(
    "sequence",
    [
      "rustc",
      "-p",
      "sequence",
      ...LIBRARY,
      "cdylib",
      "--features",
      "component",
      "--profile",
      "release-wasm",
      "--target",
      "wasm32-unknown-unknown",
      "--config",
      `target.wasm32-unknown-unknown.rustflags=${JSON.stringify(rustflags)}`,
      "--locked",
    ],
    { CARGO_TARGET_DIR: target, RUSTC: rustc(), ...BUILD_STD },
  );
  verify(
    log,
    "sequence",
    "sequence",
    profile("release-wasm"),
    "optimize_for_size",
    WASM_FEATURES,
    true,
  );
  const artifact = join(PACKAGE, "dist/wasm/sequence.wasm");
  place(join(target, "wasm32-unknown-unknown/release-wasm/sequence.wasm"), artifact);
  wasmOpt(artifact);
  writeFileSync(
    join(PACKAGE, "dist/wasm/sequence.js"),
    `export default "${readFileSync(artifact).toString("base64")}";\n`,
  );
  return artifact;
};

const native = (heap: boolean): string => {
  const name = heap ? "release-native-heap" : "release-native";
  const host = hostTriple();
  const use = heap ? undefined : profiled();
  const target = heap ? join(TARGET, name) : TARGET;
  const log = cargo(
    heap ? `native-${name}` : "native",
    [
      "rustc",
      "-p",
      "node",
      ...LIBRARY,
      "cdylib",
      "--profile",
      name,
      ...(heap ? ["--features", "heap"] : []),
      "--target",
      host,
      ...(use?.flags ?? LOCATIONS),
      "--locked",
    ],
    { ...(heap ? {} : PINNED), CARGO_TARGET_DIR: target },
  );
  verify(log, "node", "node", profile(name), undefined, [], !heap, use?.file);
  const library = LIBRARY_FILE;
  const destination = heap
    ? join(TARGET, "heap/native/convex-embedded.node")
    : join(PLATFORMS, addonTarget(), "convex-embedded.node");
  place(join(target, host, name, library ?? "libnode.so"), destination);
  // A copy is loaded, so the addon itself stays unlocked (Windows locks a loaded one).
  const probe = join(TARGET, `convex-embedded-native-probe-${process.pid}-${randomUUID()}.node`);
  copyFileSync(destination, probe);
  try {
    const addon = createRequire(import.meta.url)(probe) as {
      bindingContractId?: () => string;
      contractId?: () => string;
    };
    if (
      addon.bindingContractId?.() !==
      contract("src/storage/contract.ts", "CURRENT_STORAGE_BINDING_CONTRACT_ID")
    ) {
      fail(`native artifact binding contract mismatch: ${destination}`);
    }
    if (
      addon.contractId?.() !== contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID")
    ) {
      fail(`native artifact wire contract mismatch: ${destination}`);
    }
  } finally {
    rmSync(probe, { force: true });
  }
  return destination;
};

const BINARYEN_FEATURES = [
  "--enable-bulk-memory",
  "--enable-bulk-memory-opt",
  "--enable-nontrapping-float-to-int",
  "--enable-simd",
];

const wasmOpt = (artifact: string, names = false, skipped: readonly string[] = []): void => {
  if (process.env.CONVEX_EMBEDDED_SKIP_WASM_OPT === "1") {
    console.log("Skipping wasm-opt -Oz: CONVEX_EMBEDDED_SKIP_WASM_OPT=1.");
    return;
  }
  const binary = [PACKAGE, ROOT]
    .map((base) => join(base, "node_modules/.bin/wasm-opt"))
    .find((path) => existsSync(path));
  if (binary === undefined) {
    fail("no wasm-opt: run `vp install` for binaryen, or set CONVEX_EMBEDDED_SKIP_WASM_OPT=1");
    return;
  }
  const digest = (): string => createHash("sha256").update(readFileSync(artifact)).digest("hex");
  const linked = digest();
  run(binary, [
    "-Oz",
    // LLVM has already inlined; binaryen inlining each one-caller function again unrolls distinct
    // call sites into bodies brotli cannot share (-7% brotli, +3% raw).
    "--one-caller-inline-max-function-size",
    "0",
    ...(names ? ["-g", "--strip-dwarf"] : ["--strip-debug", "--strip-dwarf"]),
    "--strip-producers",
    ...skipped.map((pass) => `--skip-pass=${pass}`),
    ...BINARYEN_FEATURES,
    artifact,
    "-o",
    artifact,
  ]);
  if (digest() === linked) fail(`wasm-opt left ${artifact} byte-identical`);
};

/** A WASM custom section (id 0) named `name` holding `payload`. */
const custom = (name: string, payload: Uint8Array): Buffer => {
  const label = Buffer.from(name);
  const body = Buffer.concat([Buffer.from(leb(label.length)), label, payload]);
  return Buffer.concat([Buffer.from([0, ...leb(body.length)]), body]);
};

/** The minimum page count of the memory a WASM module imports. */
const memory = (data: Buffer): number => {
  for (const { id, body } of new Wasm(data).sections()) {
    if (id !== 2) continue;
    for (const { kind, limits } of new Wasm(body, 0).imports())
      if (kind === 2) return limits?.minimum ?? fail("a WASM memory import without limits");
    break;
  }
  return fail("no memory import in the WASM artifact");
};

/** Every name the name section of a WASM module gives a function. */
const functionNames = (data: Buffer): string[] => {
  const names: string[] = [];
  for (const { id, body } of new Wasm(data).sections()) {
    const wasm = new Wasm(body, 0);
    if (id !== 0 || wasm.name() !== "name") continue;
    while (!wasm.done) {
      const sub = wasm.byte();
      const end = wasm.unsigned() + wasm.offset;
      if (sub === 1) {
        for (let count = wasm.unsigned(); count > 0; count--) {
          wasm.unsigned();
          names.push(wasm.name());
        }
      }
      wasm.offset = end;
    }
  }
  return names;
};

const wasmSplit = async (): Promise<string> => join(await source("binaryen"), "bin/wasm-split");

/** A table's or memory's limits: its minimum and its maximum, if it has one. */
interface Limits {
  readonly minimum: number;
  readonly maximum: number | undefined;
}

/** One import of a WASM module: for a function its type index, for a table its element type. */
interface Import {
  readonly space: string;
  readonly name: string;
  readonly kind: number;
  readonly type: number;
  readonly limits: Limits | undefined;
}

/** An element segment: for an active one its table and its offset, if constant; what it places. */
interface Segment {
  readonly active: boolean;
  readonly table: number;
  readonly offset: number | undefined;
  readonly functions: (number | undefined)[];
}

/** A cursor over a WASM module's bytes. */
class Wasm {
  readonly bytes: Buffer;
  offset: number;

  // Plain fields, not parameter properties: Node runs this file with its type stripping.
  constructor(bytes: Buffer, offset = 8) {
    this.bytes = bytes;
    this.offset = offset;
  }

  get done(): boolean {
    return this.offset >= this.bytes.length;
  }

  byte(): number {
    const byte = this.bytes[this.offset++];
    return byte ?? fail("a WASM module ends inside a section");
  }

  unsigned(): number {
    let value = 0;
    for (let shift = 0; ; shift += 7) {
      if (shift > 28) fail("a WASM unsigned LEB past 5 bytes");
      const byte = this.byte();
      value += (byte & 0x7f) * 2 ** shift;
      if ((byte & 0x80) === 0) return value;
    }
  }

  name(): string {
    const length = this.unsigned();
    this.offset += length;
    return this.bytes.subarray(this.offset - length, this.offset).toString("utf8");
  }

  limits(): Limits {
    const flags = this.unsigned();
    if (flags > 1) fail(`WASM limits with flags ${flags}`);
    const minimum = this.unsigned();
    return { minimum, maximum: flags === 1 ? this.unsigned() : undefined };
  }

  /** The entries of an import section, the cursor at its count. */
  imports(): Import[] {
    const imports: Import[] = [];
    for (let count = this.unsigned(); count > 0; count--) {
      const space = this.name();
      const name = this.name();
      const kind = this.byte();
      if (kind === 0) imports.push({ space, name, kind, type: this.unsigned(), limits: undefined });
      else if (kind === 1)
        imports.push({ space, name, kind, type: this.byte(), limits: this.limits() });
      else if (kind === 2) imports.push({ space, name, kind, type: 0, limits: this.limits() });
      else if (kind === 3) {
        this.offset += 2;
        imports.push({ space, name, kind, type: 0, limits: undefined });
      } else fail(`a WASM import of kind ${kind}`);
    }
    return imports;
  }

  /** One element segment, the cursor at its flags. */
  segment(): Segment {
    const flags = this.unsigned();
    const active = (flags & 1) === 0;
    const table = active && (flags & 2) !== 0 ? this.unsigned() : 0;
    let offset: number | undefined;
    if (active) {
      const op = this.byte();
      if (op === 0x41) offset = this.unsigned();
      else if (op === 0x23) this.unsigned();
      else fail(`a WASM element segment offset starts with ${op}`);
      if (this.byte() !== 0x0b) fail("a WASM element segment offset is not one instruction");
    }
    if (flags !== 0 && flags !== 4) this.byte();
    const functions: (number | undefined)[] = [];
    for (let count = this.unsigned(); count > 0; count--) {
      if ((flags & 4) === 0) functions.push(this.unsigned());
      else if (this.byte() === 0xd2) {
        functions.push(this.unsigned());
        this.byte();
      } else {
        this.byte();
        this.byte();
        functions.push(undefined);
      }
    }
    return { active, table, offset, functions };
  }

  /** The bytes from `start` to the cursor. */
  since(start: number): Buffer {
    return this.bytes.subarray(start, this.offset);
  }

  /** Every section of the module: its id and its body. */
  sections(): { readonly id: number; readonly body: Buffer }[] {
    const sections: { id: number; body: Buffer }[] = [];
    while (!this.done) {
      const id = this.byte();
      const length = this.unsigned();
      this.offset += length;
      sections.push({ id, body: this.since(this.offset - length) });
    }
    return sections;
  }
}

/** A module of `sections`, each its id and body. */
const assemble = (
  sections: readonly { readonly id: number; readonly body: Uint8Array }[],
): Buffer =>
  Buffer.concat([
    EMPTY_MODULE,
    ...sections.flatMap(({ id, body }) => [Buffer.from([id, ...leb(body.length)]), body]),
  ]);

/** Limits as a table type encodes them. */
const limits = (minimum: number, maximum: number | undefined): number[] =>
  maximum === undefined ? [0, ...leb(minimum)] : [1, ...leb(minimum), ...leb(maximum)];

/**
 * Rewrites the split engine at `artifact` and its capability modules at `paths` in place so that
 * a module reaches every engine function it calls through a slot of the split's table, never an
 * import: each function import becomes a function of the module, at the import's index, whose body
 * is a `call_indirect` through its slot, and the engine gains an element segment that places those
 * functions past the slots its capability modules fill, and exports none of them but those it
 * exported before the split (`kept`). V8 builds a JavaScript wrapper for every function a module
 * exports when it is instantiated, which the worker's heap holds for the engine's life
 * (docs/engineering/size.yaml, Split).
 */
const throughTable = (
  artifact: string,
  paths: readonly string[],
  kept: ReadonlySet<string>,
): void => {
  const engine = new Wasm(readFileSync(artifact)).sections();
  const modules = paths.map((path) => new Wasm(readFileSync(path)).sections());
  const table = slots(readFileSync(paths[0] ?? fail("the split wrote no capability module"))).table;
  const exports = new Map<string, { kind: number; index: number }>();
  let tables = 0;
  for (const { id, body } of engine) {
    const wasm = new Wasm(body, 0);
    if (id === 2) {
      for (let count = wasm.unsigned(); count > 0; count--) {
        wasm.name();
        wasm.name();
        const kind = wasm.byte();
        if (kind === 0) wasm.unsigned();
        else if (kind === 1) {
          wasm.byte();
          wasm.limits();
          tables++;
        } else if (kind === 2) wasm.limits();
        else if (kind === 3) wasm.offset += 2;
        else fail(`a WASM import of kind ${kind}`);
      }
    } else if (id === 7) {
      for (let count = wasm.unsigned(); count > 0; count--) {
        const name = wasm.name();
        exports.set(name, { kind: wasm.byte(), index: wasm.unsigned() });
      }
    }
  }
  const exported = exports.get(table);
  if (exported?.kind !== 1) fail(`the engine exports no table ${table}`);
  const index = exported?.index ?? 0;
  if (index < tables) fail(`the engine imports the table ${table} its capability modules fill`);
  const slot = new Map<string, number>();
  const calls = modules.map((sections) =>
    sections.flatMap(({ id, body }) => {
      if (id !== 2) return [];
      const wasm = new Wasm(body, 0);
      const imported: { name: string; type: number }[] = [];
      for (let count = wasm.unsigned(); count > 0; count--) {
        wasm.name();
        const name = wasm.name();
        const kind = wasm.byte();
        if (kind === 0) imported.push({ name, type: wasm.unsigned() });
        else if (kind === 1) {
          wasm.byte();
          wasm.limits();
        } else if (kind === 2) wasm.limits();
        else if (kind === 3) wasm.offset += 2;
        else fail(`a WASM import of kind ${kind}`);
      }
      for (const { name } of imported) if (!slot.has(name)) slot.set(name, slot.size);
      return imported;
    }),
  );
  let base = 0;
  let maximum: number | undefined;
  const rewritten = engine.map(({ id, body }) => {
    const wasm = new Wasm(body, 0);
    if (id === 4) {
      const entries: number[] = [];
      const count = wasm.unsigned();
      for (let at = 0; at < count; at++) {
        const type = wasm.byte();
        const found = wasm.limits();
        if (at + tables !== index) {
          entries.push(type, ...limits(found.minimum, found.maximum));
          continue;
        }
        base = found.minimum;
        const minimum = base + slot.size;
        maximum = found.maximum === undefined ? undefined : Math.max(found.maximum, minimum);
        entries.push(type, ...limits(minimum, maximum));
      }
      return { id, body: Buffer.from([...leb(count), ...entries]) };
    }
    if (id === 7) {
      const entries: Buffer[] = [];
      const count = wasm.unsigned();
      for (let at = 0; at < count; at++) {
        const start = wasm.offset;
        const name = wasm.name();
        wasm.byte();
        wasm.unsigned();
        if (kept.has(name) || !slot.has(name)) entries.push(wasm.since(start));
      }
      return { id, body: Buffer.concat([Buffer.from(leb(entries.length)), ...entries]) };
    }
    if (id === 9) {
      const count = wasm.unsigned();
      const functions = [...slot.keys()].flatMap((name) => {
        const found = exports.get(name);
        if (found?.kind !== 0) fail(`a capability module imports ${name}, no engine function`);
        return leb(found?.index ?? 0);
      });
      const segment = [
        ...(index === 0 ? [0] : [2, ...leb(index)]),
        0x41,
        ...sleb(base),
        0x0b,
        ...(index === 0 ? [] : [0]),
        ...leb(slot.size),
        ...functions,
      ];
      return {
        id,
        body: Buffer.concat([
          Buffer.from(leb(count + 1)),
          body.subarray(wasm.offset),
          Buffer.from(segment),
        ]),
      };
    }
    return { id, body };
  });
  if (!engine.some(({ id }) => id === 9)) fail("the engine has no element section");
  writeFileSync(artifact, assemble(rewritten));
  for (const [at, sections] of modules.entries()) {
    const imported = calls[at] ?? [];
    const params: number[] = [];
    let held = 0;
    let through = -1;
    const module = sections.map(({ id, body }) => {
      const wasm = new Wasm(body, 0);
      if (id === 1) {
        for (let count = wasm.unsigned(); count > 0; count--) {
          if (wasm.byte() !== 0x60)
            fail("a capability module declares a type that is not a function's");
          const taken = wasm.unsigned();
          params.push(taken);
          wasm.offset += taken;
          const results = wasm.unsigned();
          wasm.offset += results;
        }
        return { id, body };
      }
      if (id === 2) {
        const entries: Buffer[] = [];
        for (let count = wasm.unsigned(); count > 0; count--) {
          const start = wasm.offset;
          const space = wasm.name();
          const name = wasm.name();
          const kind = wasm.byte();
          if (kind === 0) {
            wasm.unsigned();
            continue;
          }
          if (kind === 1) {
            const type = wasm.byte();
            wasm.limits();
            if (name === table) {
              through = held;
              const label = (text: string): number[] => [
                ...leb(Buffer.byteLength(text)),
                ...Buffer.from(text),
              ];
              entries.push(
                Buffer.from([
                  ...label(space),
                  ...label(name),
                  1,
                  type,
                  ...limits(base + slot.size, maximum),
                ]),
              );
              held++;
              continue;
            }
            held++;
          } else if (kind === 2) wasm.limits();
          else if (kind === 3) wasm.offset += 2;
          entries.push(wasm.since(start));
        }
        return { id, body: Buffer.concat([Buffer.from(leb(entries.length)), ...entries]) };
      }
      if (id === 3) {
        const count = wasm.unsigned();
        return {
          id,
          body: Buffer.concat([
            Buffer.from([
              ...leb(count + imported.length),
              ...imported.flatMap(({ type }) => leb(type)),
            ]),
            body.subarray(wasm.offset),
          ]),
        };
      }
      if (id === 10) {
        const count = wasm.unsigned();
        const bodies = imported.flatMap(({ name, type }) => {
          const code = [
            0,
            ...Array.from({ length: params[type] ?? 0 }, (_, param) => [
              0x20,
              ...leb(param),
            ]).flat(),
            0x41,
            ...sleb(base + (slot.get(name) ?? 0)),
            0x11,
            ...leb(type),
            ...leb(through),
            0x0b,
          ];
          return [...leb(code.length), ...code];
        });
        return {
          id,
          body: Buffer.concat([
            Buffer.from([...leb(count + imported.length), ...bodies]),
            body.subarray(wasm.offset),
          ]),
        };
      }
      return { id, body };
    });
    if (through < 0) fail(`${paths[at]} imports no table ${table}`);
    writeFileSync(paths[at] ?? "", assemble(module));
  }
  checkTable(
    artifact,
    paths,
    table,
    exports,
    slot,
    calls.map((each) => each.map(({ name }) => name)),
  );
  console.log(
    `split: capability modules call ${slot.size} engine functions through ${table}[${base}..${base + slot.size}), ${calls.reduce((sum, each) => sum + each.length, 0)} imports in all`,
  );
};

/**
 * Reads back what `throughTable` wrote: each slot of the engine's appended element segment holds
 * the function the engine exported as the name its module calls through it (`exported`, as it
 * stood before the split dropped the exports), and each module's import of the table asks for no
 * more than the engine's table holds. A wrong slot or a table of the wrong size would otherwise
 * trap at the first call of a capability, or fail to link, in the user's browser.
 */
const checkTable = (
  artifact: string,
  paths: readonly string[],
  table: string,
  exported: ReadonlyMap<string, { kind: number; index: number }>,
  slot: ReadonlyMap<string, number>,
  called: readonly (readonly string[])[],
): void => {
  let imported = 0;
  let index = -1;
  const defined: Limits[] = [];
  let segment: Segment | undefined;
  for (const { id, body } of new Wasm(readFileSync(artifact)).sections()) {
    const wasm = new Wasm(body, 0);
    if (id === 2) imported = wasm.imports().filter(({ kind }) => kind === 1).length;
    else if (id === 4) {
      for (let count = wasm.unsigned(); count > 0; count--) {
        wasm.byte();
        defined.push(wasm.limits());
      }
    } else if (id === 7) {
      for (let count = wasm.unsigned(); count > 0; count--) {
        const name = wasm.name();
        const kind = wasm.byte();
        const at = wasm.unsigned();
        if (name === table && kind === 1) index = at;
      }
    } else if (id === 9) {
      for (let count = wasm.unsigned(); count > 0; count--) segment = wasm.segment();
    }
  }
  const engine = defined[index - imported] ?? fail(`the engine defines no table ${table}`);
  const placed = segment ?? fail("the engine has no element segment");
  if (placed.functions.length !== slot.size)
    fail(
      `the engine's last element segment places ${placed.functions.length} of ${slot.size} slots`,
    );
  for (const [at, path] of paths.entries()) {
    for (const name of called[at] ?? []) {
      const found = slot.get(name) ?? fail(`${path} calls ${name}, which has no slot`);
      const want = exported.get(name)?.index;
      const have = placed.functions[found];
      if (have !== want)
        fail(
          `${path} calls ${name} through ${table}[${(placed.offset ?? 0) + found}], which holds function ${have}, not ${want}`,
        );
    }
    const sections = new Wasm(readFileSync(path)).sections();
    for (const { name, limits } of sections.flatMap(({ id, body }) =>
      id === 2 ? new Wasm(body, 0).imports() : [],
    )) {
      if (name !== table || limits === undefined) continue;
      if (limits.minimum > engine.minimum)
        fail(
          `${path} imports ${table} with minimum ${limits.minimum}, the engine's holds ${engine.minimum}`,
        );
      if (limits.maximum !== undefined && limits.maximum !== engine.maximum)
        fail(
          `${path} imports ${table} with maximum ${limits.maximum}, the engine's is ${engine.maximum}`,
        );
    }
  }
};

/** One capability module as the split wrote it: its name, its bytes and the engine slots it fills. */
interface Capability {
  readonly name: string;
  readonly bytes: Buffer;
  readonly slots: Slots;
}

/**
 * Splits the browser module at `artifact` in place into the engine and a module for each
 * capability of `tools/cold.ts` whose paths hold a function, written one after another, in the
 * list's order, into `cold`, which the worker places whole and reads one module of at a time
 * (`packages/embedded/src/browser/cold.ts`). The engine reaches every moved function through a
 * slot of one table that its module's element segment fills, and a module reaches another's
 * through the same table, as it does every engine function it calls (`throughTable`). Each module
 * imports the engine's memory, tables and globals from `primary`, and no function.
 */
const split = async (artifact: string, cold: string, names: boolean): Promise<Capability[]> => {
  const all = functionNames(readFileSync(artifact));
  if (all.length === 0) fail(`${artifact} names no function: the split needs its name section`);
  const capabilities = new Capabilities();
  const owned = new Map<string, string[]>(Object.keys(Capabilities.LIST).map((name) => [name, []]));
  for (const name of all) {
    const capability = capabilities.of(name);
    if (capability !== undefined) owned.get(capability)?.push(name);
  }
  const listed = [...owned].filter(([, functions]) => functions.length > 0);
  const kept = new Set(
    WebAssembly.Module.exports(new WebAssembly.Module(readFileSync(artifact))).map(
      ({ name }) => name,
    ),
  );
  const directory = join(TARGET, "build", "capabilities");
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  const manifest = join(directory, "manifest.txt");
  writeFileSync(
    manifest,
    listed.map(([name, functions]) => [name, ...functions].join("\n")).join("\n\n"),
  );
  run(await wasmSplit(), [
    "--multi-split",
    artifact,
    `--manifest=${manifest}`,
    `--out-prefix=${directory}/`,
    "-o",
    artifact,
    "--import-namespace=primary",
    "--no-placeholders",
    "-g",
    ...BINARYEN_FEATURES,
  ]);
  const paths = listed.map(([name]) => join(directory, `${name}.wasm`));
  throughTable(artifact, paths, kept);
  wasmOpt(artifact, names);
  const modules = listed.map(([name], at) => {
    const path = paths[at] ?? "";
    wasmOpt(path, names);
    checkCold(artifact, path, kept);
    const bytes = Buffer.concat([
      readFileSync(path),
      custom(CAPABILITY_SECTION, Buffer.from(name)),
    ]);
    return { name, bytes, slots: slots(bytes) };
  });
  writeFileSync(cold, Buffer.concat(modules.map(({ bytes }) => bytes)));
  const moved = listed.reduce((sum, [, functions]) => sum + functions.length, 0);
  console.log(
    `split: ${moved} of ${all.length} functions into ${modules.length} capability modules (${statSync(artifact).size} bytes engine; ${modules.map(({ name, bytes }) => `${name} ${bytes.length}`).join(", ")})`,
  );
  return modules;
};

/**
 * The engine imports nothing new and exports no function it did not export before the split
 * (`kept`), and a capability module imports no function and nothing but the engine's exports.
 */
const checkCold = (artifact: string, path: string, kept: ReadonlySet<string>): void => {
  const engine = new WebAssembly.Module(readFileSync(artifact));
  const modules = new Set(["env", "icu", "wasi_snapshot_preview1"]);
  for (const { module, name } of WebAssembly.Module.imports(engine))
    if (!modules.has(module)) fail(`the engine imports ${module}.${name}`);
  const exports = WebAssembly.Module.exports(engine);
  for (const { kind, name } of exports)
    if (kind === "function" && !kept.has(name)) fail(`the engine exports the function ${name}`);
  const exported = new Set(exports.map(({ name }) => name));
  for (const { module, name, kind } of WebAssembly.Module.imports(
    new WebAssembly.Module(readFileSync(path)),
  )) {
    if (module !== "primary" || kind === "function" || !exported.has(name))
      fail(`${path} imports the ${kind} ${module}.${name}, not an engine table, memory or global`);
  }
};

/** A run of slots one element segment fills: where it starts, and each slot's function type. */
interface Range {
  readonly offset: number;
  /** Each slot's function type as its type section encodes it, from `0x60` on. */
  readonly types: Buffer[];
}

/** The slots a capability module fills: the engine's export of their table, and its runs of them. */
interface Slots {
  readonly table: string;
  readonly ranges: Range[];
}

/** A capability module's element segments, each active over one imported table, read with the types of the functions they place. */
const slots = (module: Buffer): Slots => {
  const types: Buffer[] = [];
  const functions: number[] = [];
  const tables: string[] = [];
  for (const { id, body } of new Wasm(module).sections()) {
    const wasm = new Wasm(body, 0);
    if (id === 1) {
      for (let count = wasm.unsigned(); count > 0; count--) {
        const start = wasm.offset;
        if (wasm.byte() !== 0x60)
          fail("a capability module declares a type that is not a function's");
        for (const _ of [0, 1]) {
          const length = wasm.unsigned();
          wasm.offset += length;
        }
        types.push(wasm.since(start));
      }
    } else if (id === 2) {
      for (const { name, kind, type } of wasm.imports()) {
        if (kind === 0) functions.push(type);
        else if (kind === 1) tables.push(name);
      }
    } else if (id === 3) {
      for (let count = wasm.unsigned(); count > 0; count--) functions.push(wasm.unsigned());
    } else if (id === 9) {
      const filled = new Set<string>();
      const ranges: Range[] = [];
      for (let segments = wasm.unsigned(); segments > 0; segments--) {
        const segment = wasm.segment();
        const table = tables[segment.table];
        if (table === undefined) fail("a capability module fills a table it defines");
        filled.add(table ?? "");
        if (!segment.active || segment.offset === undefined)
          fail("a capability module's element segment has no constant offset");
        const placed = segment.functions.map(
          (function_) =>
            types[functions[function_ ?? -1] ?? -1] ??
            fail("a capability module places a function of no type"),
        );
        ranges.push({ offset: segment.offset ?? 0, types: placed });
      }
      const [table] = filled;
      if (filled.size !== 1 || table === undefined)
        fail(`a capability module fills ${filled.size} tables`);
      return { table: table ?? "", ranges };
    }
  }
  return fail("a capability module has no element segment");
};

/**
 * The module whose functions first fill every capability's slots in the engine's table: each
 * slot's function, of the moved function's own type, calls `cold.load` with its module's index,
 * which instantiates that module (its element segment replacing its slots), and then calls through
 * its slot again. It imports the engine's table, so no function of it is a JavaScript value: an
 * engine call into a capability never leaves WebAssembly but for the one `load`.
 */
const placeholders = (modules: readonly Slots[]): Buffer => {
  const name = (text: string): number[] => [...leb(text.length), ...Buffer.from(text)];
  const section = (id: number, count: number, body: number[]): Buffer =>
    Buffer.from([id, ...leb(leb(count).length + body.length), ...leb(count), ...body]);
  const runs = modules.flatMap(({ ranges }, module) =>
    ranges.map((range) => ({ module, ...range })),
  );
  const slotted = runs.flatMap(({ module, offset, types }) =>
    types.map((type, at) => ({ module, slot: offset + at, type })),
  );
  // `load`'s own type, (i32) -> (), is the first.
  const distinct = new Map<string, number>([["60 01 7f 00", 0]]);
  const indices = slotted.map(({ type }) => {
    const key = [...type].map((byte) => byte.toString(16).padStart(2, "0")).join(" ");
    if (!distinct.has(key)) distinct.set(key, distinct.size);
    return distinct.get(key) ?? 0;
  });
  const declared = [...distinct.keys()].flatMap((key) =>
    key.split(" ").map((hex) => parseInt(hex, 16)),
  );
  const bodies = slotted.flatMap(({ module, slot, type }, at) => {
    const params = type[1] ?? 0;
    if (params >= 0x80) fail("a moved function of more than 127 parameters");
    const body = [
      0,
      0x41,
      ...sleb(module),
      0x10,
      0,
      ...Array.from({ length: params }, (_, param) => [0x20, ...leb(param)]).flat(),
      0x41,
      ...sleb(slot),
      0x11,
      ...leb(indices[at] ?? 0),
      0,
      0x0b,
    ];
    return [...leb(body.length), ...body];
  });
  const end = Math.max(0, ...runs.map(({ offset, types }) => offset + types.length));
  let first = 1;
  const segments = runs.flatMap(({ offset, types }) => {
    const functions = Array.from({ length: types.length }, (_, at) => first + at);
    first += types.length;
    return [
      0,
      0x41,
      ...sleb(offset),
      0x0b,
      ...leb(functions.length),
      ...functions.flatMap((index) => leb(index)),
    ];
  });
  return Buffer.concat([
    EMPTY_MODULE,
    section(1, distinct.size, declared),
    section(2, 2, [
      ...name("cold"),
      ...name("load"),
      0,
      0,
      ...name("cold"),
      ...name("table"),
      1,
      0x70,
      0,
      ...leb(end),
    ]),
    section(
      3,
      slotted.length,
      indices.flatMap((index) => leb(index)),
    ),
    section(9, runs.length, segments),
    section(10, slotted.length, bodies),
  ]);
};

const rustc = (): string => read("rustup", ["which", "rustc"]).trim();

/** wasi-sdk's `bin` directory, with the clang, wasm-ld and sysroot QuickJS and ICU4C compile against. */
const wasiSdk = async (): Promise<string> => join(await source("wasi-sdk"), "bin");

/** The environment `cc` reads to build C for `wasm32-wasip1` with wasi-sdk. */
const wasiEnv = (bin: string): Env => ({
  CC_wasm32_wasip1: join(bin, "clang"),
  CXX_wasm32_wasip1: join(bin, "clang++"),
  AR_wasm32_wasip1: join(bin, "llvm-ar"),
});

/** ICU4C's configuration, the one `crates/icu/build.rs` compiles natively. */
const ICU_DEFINES = [
  "U_CONVEX_EMBEDDED=1",
  "U_STATIC_IMPLEMENTATION",
  "U_CHARSET_IS_UTF8=1",
  "U_ENABLE_DYLOAD=0",
  "U_USING_ICU_NAMESPACE=0",
  "U_DISABLE_RENAMING=1",
  "U_HAVE_MMAP=0",
  "UCONFIG_NO_CONVERSION=1",
  "UCONFIG_NO_TRANSLITERATION=1",
  "UCONFIG_NO_FILE_IO=1",
  "UCONFIG_USE_WINDOWS_LCID_MAPPING_API=0",
  "U_COMMON_IMPLEMENTATION",
  "U_I18N_IMPLEMENTATION",
  "NDEBUG",
  // wasi-libc has no tzset, timezone or tzname; every call names its zone, so none is detected.
  "U_HAVE_TZSET=1",
  "U_HAVE_TIMEZONE=1",
  "U_HAVE_TZNAME=1",
];

/**
 * ICU4C, with wasi-libc and libc++, as a WebAssembly module of its own that imports the engine's
 * memory and exports what `crates/icu` imports from the `icu` module. wasi-sdk ships
 * no position-independent libc, so its data starts at `base`, the page just past the engine's
 * initial memory. The host creates the shared memory with the ICU module's pages already in it,
 * since the engine's allocator takes whatever `memory.grow` answers from its first allocation on,
 * long before ICU is instantiated; past those pages both allocators take theirs from
 * `memory.grow`, so neither touches the other's. It imports
 * `convex_icu_read` from the engine and holds no ICU data.
 */
const icu = async (output: string, base: number): Promise<string> => {
  const bin = await wasiSdk();
  const icu4c = await source("icu4c");
  const objects = join(TARGET, "icu-wasm");
  mkdirSync(objects, { recursive: true });
  const files: string[] = [];
  const collect = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) collect(path);
      else if (entry.name.endsWith(".cpp")) files.push(path);
    }
  };
  for (const dir of [join(icu4c, "source/common"), join(icu4c, "source/i18n")]) collect(dir);
  files.push(join(icu4c, "source/stubdata/stubdata.cpp"));
  const flags = [
    "--target=wasm32-wasip1",
    "-std=c++17",
    "-Oz",
    "-D_WASI_EMULATED_SIGNAL",
    "-fno-exceptions",
    "-fvisibility=hidden",
    "-ffunction-sections",
    "-fdata-sections",
    "-mbulk-memory",
    "-msimd128",
    "-w",
    ...ICU_DEFINES.map((define) => `-D${define}`),
    `-I${join(icu4c, "source/common")}`,
    `-I${join(icu4c, "source/i18n")}`,
  ];
  const compile = (file: string): Promise<string> =>
    new Promise((resolve, reject) => {
      const object = join(
        objects,
        `${createHash("sha256").update(file).digest("hex").slice(0, 16)}.o`,
      );
      const child = spawn(join(bin, "clang++"), [...flags, "-c", file, "-o", object], {
        stdio: ["ignore", "inherit", "inherit"],
      });
      child.on("exit", (code) =>
        code === 0 ? resolve(object) : reject(new Failure(`clang++ ${file} exited ${code}`)),
      );
    });
  const built: string[] = [];
  const workers = Array.from({ length: Math.max(1, cpus().length) }, async () => {
    for (let file = files.pop(); file !== undefined; file = files.pop())
      built.push(await compile(file));
  });
  await Promise.all(workers);
  // Every function an `extern "C"` block of `crates/icu` declares, which the engine imports.
  const exported = new Set<string>();
  const crate = join(ROOT, "crates/icu/src");
  for (const name of readdirSync(crate)) {
    for (const block of readFileSync(join(crate, name), "utf8").matchAll(
      /extern "C" \{([^}]*)\}/g,
    )) {
      for (const declared of block[1].matchAll(/\bfn (\w+)\s*\(/g)) exported.add(declared[1]);
    }
  }
  mkdirSync(dirname(output), { recursive: true });
  run(join(bin, "clang++"), [
    "--target=wasm32-wasip1",
    "-Oz",
    "-mexec-model=reactor",
    "-fuse-ld=lld",
    "-Wl,--import-memory",
    `-Wl,--global-base=${base}`,
    // Stack-first would put the stack at address 0, inside the engine's own.
    "-Wl,--no-stack-first",
    "-Wl,--gc-sections",
    "-Wl,--allow-undefined",
    "-lwasi-emulated-signal",
    ...[...exported].sort().map((name) => `-Wl,--export=${name}`),
    ...built.sort(),
    "-o",
    output,
  ]);
  return output;
};

/** The ICU module's imports beyond wasi-libc's own (which the host stubs): the engine's memory and the pack's read. */
const checkIcu = (path: string): void => {
  const imports = WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(path)))
    .filter(({ module }) => module !== "wasi_snapshot_preview1")
    .map(({ module, name }) => `${module}.${name}`)
    .sort();
  const expected = ["env.convex_icu_read", "env.memory"];
  if (imports.join() !== expected.join()) fail(`the ICU module imports ${imports.join(", ")}`);
};

const wasm = async (names: boolean, heap: boolean): Promise<string> => {
  const [output, name] = heap
    ? [join(TARGET, "heap/wasm"), "release-wasm-heap"]
    : names
      ? [join(TARGET, "names/wasm"), "release-wasm-names"]
      : [join(PACKAGE, "dist/wasm"), "release-wasm"];
  // A target directory per profile, so the shipped, names and heap builds can run at once.
  const target = join(TARGET, name);
  const log = cargo(
    `wasm-${name}`,
    [
      "rustc",
      "-p",
      "node",
      ...LIBRARY,
      "cdylib",
      "--profile",
      name,
      "--target",
      "wasm32-wasip1",
      // Joined after `.cargo/config.toml`'s rustflags, and applied to std as build-std rebuilds it.
      "--config",
      `target.wasm32-wasip1.rustflags=[${WASM_FEATURES.map((feature) => `"-Ctarget-feature=${feature}"`).join(", ")}]`,
      ...(heap ? ["--features", "heap"] : []),
      "--locked",
    ],
    { CARGO_TARGET_DIR: target, RUSTC: rustc(), ...BUILD_STD, ...wasiEnv(await wasiSdk()) },
  );
  verify(log, "node", "node", profile(name), "optimize_for_size", WASM_FEATURES, !heap);
  const artifact = join(output, "index.wasm");
  place(join(target, `wasm32-wasip1/${name}/node.wasm`), artifact);
  // The split keys by the linker's names, so the pass before it merges no two bodies under one
  // of them: a capability's no-op the engine's vtables share would otherwise load its module. The
  // engine and each module merge their own afterwards.
  wasmOpt(artifact, true, ["duplicate-function-elimination", "merge-similar-functions"]);
  const cold = join(output, "cold.bin");
  rmSync(join(output, "cold.wasm"), { force: true });
  const capabilities = await split(artifact, cold, names);
  const module = new WebAssembly.Module(readFileSync(artifact));
  const bench = WebAssembly.Module.exports(module).filter(({ name }) => name.startsWith("lsm_"));
  if (bench.length > 0) fail("the shipped browser module exports the LSM benchmark ABI");
  // The pages the module's memory starts with, as a custom section of the module itself
  // (`Program`, `packages/embedded/src/browser/program.ts`): a sidecar file small enough for an
  // application's bundler to inline as a `data:` URL is refused by a page's `connect-src`.
  const initial = memory(readFileSync(artifact));
  const pages = Buffer.alloc(4);
  pages.writeUInt32LE(initial);
  appendFileSync(artifact, custom(MEMORY_SECTION, pages));
  const icuModule = await icu(join(output, "icu.wasm"), initial * PAGE);
  checkIcu(icuModule);
  wasmOpt(icuModule);
  // The ICU module as the worker places it (`Program`): its digest names its placed file, and its
  // memory import's pages are the engine memory's start, before any of its bytes are read.
  const icuBytes = readFileSync(icuModule);
  const image = Buffer.alloc(40);
  createHash("sha256").update(icuBytes).digest().copy(image, 0);
  image.writeUInt32LE(icuBytes.length, 32);
  image.writeUInt32LE(memory(icuBytes), 36);
  appendFileSync(artifact, custom(ICU_SECTION, image));
  // The capability modules as the worker places them (`Program`): one file, whose digest names
  // its placed file, then the slots' table, then each module's size and name in the file's order.
  const coldBytes = readFileSync(cold);
  const coldImage = Buffer.alloc(36);
  createHash("sha256").update(coldBytes).digest().copy(coldImage, 0);
  coldImage.writeUInt32LE(coldBytes.length, 32);
  const tables = new Set(capabilities.map(({ slots }) => slots.table));
  const [table] = tables;
  if (tables.size !== 1 || table === undefined)
    fail(`the capability modules fill ${tables.size} tables`);
  const label = (text: string): Buffer => {
    const bytes = Buffer.from(text);
    if (bytes.length > 255) fail(`${text} is longer than 255 bytes`);
    return Buffer.concat([Buffer.from([bytes.length]), bytes]);
  };
  const listed = capabilities.map(({ name, bytes }) => {
    const size = Buffer.alloc(4);
    size.writeUInt32LE(bytes.length);
    return Buffer.concat([size, label(name)]);
  });
  appendFileSync(
    artifact,
    custom(COLD_SECTION, Buffer.concat([coldImage, label(table ?? ""), ...listed])),
  );
  const placeholder = placeholders(capabilities.map(({ slots }) => slots));
  new WebAssembly.Module(placeholder);
  appendFileSync(artifact, custom(PLACEHOLDERS_SECTION, placeholder));
  return artifact;
};

/** Clippy over the crates and features `wasm` compiles, for the same target, flags and environment. */
const clippyWasm = async (): Promise<void> => {
  run(
    "cargo",
    [
      "clippy",
      "-p",
      "node",
      "--lib",
      "--target",
      "wasm32-wasip1",
      "--config",
      `target.wasm32-wasip1.rustflags=[${WASM_FEATURES.map((feature) => `"-Ctarget-feature=${feature}"`).join(", ")}]`,
      "--locked",
    ],
    { env: wasiEnv(await wasiSdk()) },
  );
};

const RUNTIME_PROFILE = "release-native";
const EXECUTABLE = process.platform === "win32" ? "pack.exe" : "pack";

const runtimeBuild = (pkg: string, crate: string, args: string[]): void => {
  const log = cargo(
    `runtime-${crate}`,
    ["build", "-p", pkg, ...args, "--profile", RUNTIME_PROFILE, "--locked", "--verbose"],
    { CARGO_TARGET_DIR: join(TARGET, "runtime") },
  );
  verify(log, pkg, crate, profile(RUNTIME_PROFILE));
};

/** The pack compiler (`crates/runtime`, the `compile` feature) in `target/runtime`. */
const compiler = (): string => {
  runtimeBuild("runtime", "pack", ["--features", "compile", "--bin", "pack"]);
  return join(TARGET, "runtime", RUNTIME_PROFILE, EXECUTABLE);
};

/**
 * The ICU data file a device installs (`crates/pack`, `Dat`), into `dist/icu`, and into React
 * Native's package, whose podspec can name only a resource under its own directory.
 */
const icuData = (): string => {
  const destination = join(PACKAGE, "dist/icu/icu.dat");
  place(Dataset.file(ROOT), destination);
  place(Dataset.file(ROOT), join(REACT_NATIVE, "icu/icu.dat"));
  return destination;
};

/**
 * A shipped program made executable where it is written. `pnpm pack` writes every file 0644 but a
 * `bin` or one `publishConfig.executableFiles` names, so a program the manifest does not name
 * ships unrunnable (`spawn EACCES`).
 */
const executable = (file: string): string => {
  chmodSync(file, 0o755);
  if ((statSync(file).mode & 0o111) !== 0o111) fail(`${file} is not executable`);
  const root = dirname(file);
  const manifest = JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as {
    publishConfig?: { executableFiles?: string[] };
  };
  const shipped = relative(root, file);
  if (!manifest.publishConfig?.executableFiles?.some((entry) => join(entry) === shipped))
    fail(`package.json's publishConfig.executableFiles does not name ${shipped}`);
  return file;
};

/** The pack compiler placed beside the Node addon in its platform package, where the bundler resolves it. */
const packer = (): string => {
  const destination = join(PLATFORMS, addonTarget(), EXECUTABLE);
  place(compiler(), destination);
  return executable(destination);
};

/**
 * The relay an operator runs for a deployment (`crates/relay`, docs/spec/sync/peers.yaml,
 * Admitted): its own workspace, built against iroh-relay as `crates/relay/iroh-relay.patch`
 * leaves it, into `target/relay`.
 */
const relay = async (): Promise<string> => {
  const patched = await source("iroh-relay");
  cargo("relay", [
    "build",
    "--release",
    "--locked",
    "--manifest-path",
    join(ROOT, "crates/relay/Cargo.toml"),
    "--target-dir",
    join(TARGET, "relay"),
    "--config",
    `patch.crates-io.iroh-relay.path=${JSON.stringify(patched)}`,
    "--config",
    'build.warnings="allow"',
  ]);
  return join(TARGET, "relay/release/convex-embedded-relay");
};

const LINUX = "linux-x64-gnu";
const LINUX_IMAGE = "convex-embedded-linux";

/**
 * The pack compiler for a consumer's Linux CI, which runs the bundler there: the `packer` step
 * itself, run in an amd64 container (`tools/linux.Dockerfile`) over this checkout, its cargo
 * output in `target/linux`.
 */
const linux = (): string => {
  const [host, sha256] = RUSTUP_INSTALLERS["linux-x64"].split(":");
  const platform = ["--platform", "linux/amd64"];
  run("docker", [
    "build",
    ...platform,
    "--file",
    join(ROOT, "tools/linux.Dockerfile"),
    "--build-arg",
    `RUSTUP=https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${host}/rustup-init`,
    "--build-arg",
    `RUSTUP_SHA256=${sha256}`,
    "--tag",
    LINUX_IMAGE,
    ROOT,
  ]);
  run("docker", [
    "run",
    "--rm",
    ...platform,
    "--volume",
    `${ROOT}:/work`,
    "--volume",
    "convex-embedded-cargo:/usr/local/cargo/registry",
    "--workdir",
    "/work",
    "--env",
    "CARGO_TARGET_DIR=target/linux",
    LINUX_IMAGE,
    "node",
    "tools/build.ts",
    "packer",
  ]);
  const destination = join(PLATFORMS, LINUX, "pack");
  present(destination);
  // ELF's magic, then e_machine 62 (x86-64) at byte 18.
  const header = readFileSync(destination).subarray(0, 20);
  if (header.readUInt32BE(0) !== 0x7f454c46 || header.readUInt16LE(18) !== 62)
    fail(`${destination} is not an x86-64 ELF executable`);
  return executable(destination);
};

/**
 * QuickJS-ng's pack compiler (`crates/runtime`, the `compile` feature) and the compatibility gate's
 * runner (`bench/gate`), through the native profile into `target/runtime`; then the compatibility gate
 * (`packages/embedded/bench/compat/gate.ts`): the gate application's functions in Convex's own runtime and in
 * QuickJS-ng through the device pack, row by row. A row whose answers differ is what
 * `--gate` fails on. The gate's pack carries ICU's data as its `icu` section, the file a device
 * installs, placed where the gate packs it. The gate imports the bundler and the backend, which an EAS builder never
 * reaches, so it loads only here.
 */
const runtime = async (
  gate: boolean,
  only: string[],
  core: boolean,
  smoke: boolean,
): Promise<string> => {
  const target = join(TARGET, "runtime");
  compiler();
  runtimeBuild("bench-gate", "bench_gate", []);
  place(Dataset.file(ROOT), join(TARGET, "runtime/gate/icu.dat"));
  const compat = await import("../packages/embedded/bench/compat/gate.ts");
  const paths = {
    root: ROOT,
    target: TARGET,
    pack: join(target, RUNTIME_PROFILE, "pack"),
    bench: join(target, RUNTIME_PROFILE, "bench-gate"),
    core,
  };
  if (smoke) {
    await compat.smoke(paths);
    return join(TARGET, "runtime/gate/gate.pack");
  }
  const differ = await compat.gate(paths, only);
  if (gate && differ.length > 0) {
    fail(
      `${differ.length} rows differ from Convex's runtime: ${differ.map((row) => row.name).join(", ")}`,
    );
  }
  return join(TARGET, "runtime/gate/gate.pack");
};

const ANDROID_NDK_VERSION = "28.1.13356709";
const CARGO_NDK_VERSION = "4.1.2";
const IOS_DEPLOYMENT_TARGET = "18.0";
// The Android API the libraries are linked for, and the `minSdk` of the Kotlin library and the React Native module.
const ANDROID_MIN_SDK = "31";
const IOS_TRIPLES = ["aarch64-apple-ios", "aarch64-apple-ios-sim"];
const ANDROID_TARGETS: Record<string, string> = {
  "arm64-v8a": "aarch64-linux-android",
  "armeabi-v7a": "armv7-linux-androideabi",
  x86: "i686-linux-android",
  x86_64: "x86_64-linux-android",
};
const ANDROID_MACHINES: Record<string, string> = {
  "arm64-v8a": "AArch64",
  "armeabi-v7a": "ARM",
  x86: "Intel 80386",
  x86_64: "Advanced Micro Devices X86-64",
};
const MOBILE = "libconvex_embedded_host";
const MOBILE_PROFILE = "release-native";
// `cargo rustc` builds the library as the one crate type a platform links: beside the `rlib` the
// crate's own tests link, cargo would drop the profile's LTO.
const MOBILE_CRATE = [
  "--package",
  "host",
  "--lib",
  "--profile",
  MOBILE_PROFILE,
  "--locked",
  "--verbose",
  "--crate-type",
];
const C_SYMBOLS = [
  "cem_admit",
  "cem_open_path",
  "cem_store_slot",
  "cem_delete_path",
  "cem_call",
  "cem_give",
  "cem_frame",
  "cem_network",
  "cem_pressed",
  "cem_export_file",
  "cem_transfer_chunk",
  "cem_transfer_append",
  "cem_close",
  "cem_value_walk",
  "cem_map",
  "cem_place",
  "cem_json_read",
  "cem_buffer_free",
];
const JNI_SYMBOLS = [
  ...[
    "admit",
    "open",
    "storeSlot",
    "map",
    "post",
    "give",
    "frame",
    "transferChunk",
    "transferAppend",
    "jsonRead",
    "close",
  ].map((name) => `Java_sh_estifanos_convex_embedded_host_Native_${name}`),
  ...["attach", "settle", "slotted", "failure", "exportFile", "fileImport", "fileFill"].map(
    (name) => `Java_sh_estifanos_convex_embedded_rn_Native_${name}`,
  ),
];
// The C the Android module (`android/CMakeLists.txt`) links against: its row and value builders,
// its placing of a device pack, and its platform (`crates/host/src/abi/jni/android.rs`).
const MODULE_SYMBOLS = [
  "cem_value_walk",
  "cem_buffer_free",
  "cem_place",
  ...[
    "resolve",
    "assets",
    "key",
    "opened",
    "perform",
    "closing",
    "export_file",
    "release_file",
    "import_blob",
    "export_blob",
    "slot_clear",
  ].map((name) => `cem_android_${name}`),
];
// What a diagnostics build adds (`CONVEX_EMBEDDED_DIAGNOSTICS=1`) and a shipped one must lack.
const DIAGNOSTIC_SYMBOLS = ["cem_android_memory", "cem_gate", "cem_tally"];
// Android 15 devices use 16 KiB pages; every LOAD segment must be aligned to them.
const PAGE_ALIGNMENT = 0x4000;
const NATIVE = join(REACT_NATIVE, "native");
const HEADER = join(ROOT, "crates/host/include/convex_embedded_host.h");
const MODULE_MAP = join(ROOT, "crates/host/include/module.modulemap");

/** The slices `CONVEX_EMBEDDED_MOBILE_SLICES` selects from `every`, else all. */
const slices = (every: string[]): string[] => {
  const requested = process.env.CONVEX_EMBEDDED_MOBILE_SLICES;
  if (!requested) return every;
  const selected = requested.split(",").map((part) => part.trim());
  const chosen = every.filter((value) => selected.includes(value));
  if (chosen.length !== selected.length) {
    fail(
      `CONVEX_EMBEDDED_MOBILE_SLICES ${requested}: expected distinct slices from ${every.join(", ")}`,
    );
  }
  return chosen;
};

const sdks = (env: Env): string[] => [
  ...[env.ANDROID_HOME || env.ANDROID_SDK_ROOT].filter((path): path is string => !!path),
  join(homedir(), "Library/Android/sdk"),
  join(homedir(), "Android/Sdk"),
  "/opt/homebrew/share/android-commandlinetools",
  "/usr/local/share/android-commandlinetools",
];

const pinned = (ndk: string | undefined): boolean =>
  ndk !== undefined &&
  existsSync(join(ndk, "source.properties")) &&
  readFileSync(join(ndk, "source.properties"), "utf8").includes(
    `Pkg.Revision = ${ANDROID_NDK_VERSION}`,
  );

/** The SDK holding the pinned NDK, else one with command-line tools, else any. */
const androidSdk = (env: Env): string | undefined => {
  const candidates = sdks(env);
  return (
    candidates.find((sdk) => pinned(join(sdk, "ndk", ANDROID_NDK_VERSION))) ??
    candidates.find((sdk) => existsSync(join(sdk, "cmdline-tools"))) ??
    candidates.find((sdk) => existsSync(sdk))
  );
};

const androidNdk = (env: Env): string => {
  const configured = env.ANDROID_NDK_HOME || env.ANDROID_NDK_ROOT;
  if (configured) return configured;
  return (
    sdks(env)
      .map((sdk) => join(sdk, "ndk", ANDROID_NDK_VERSION))
      .find((ndk) => existsSync(join(ndk, "source.properties"))) ??
    fail(
      `no Android NDK ${ANDROID_NDK_VERSION}: set ANDROID_NDK_HOME, or install it under ANDROID_HOME`,
    )
  );
};

const present = (path: string): void => {
  if (!existsSync(path) || statSync(path).size === 0)
    fail(`missing or empty mobile artifact ${path}`);
};

const requireSymbols = (output: string, symbols: string[], name: string): void => {
  const exported = new Set(
    output
      .split("\n")
      .map((line) => line.trim().replace(/^_/, ""))
      .filter((line) => line !== ""),
  );
  for (const symbol of symbols)
    if (!exported.has(symbol)) fail(`no native symbol ${symbol} in ${name}`);
};

const contractIds = (path: string, name: string): void => {
  const data = readFileSync(path);
  for (const [label, source, constant] of [
    ["host bridge", "src/native/contract.ts", "CURRENT_HOST_BRIDGE_CONTRACT_ID"],
    ["storage binding", "src/storage/contract.ts", "CURRENT_STORAGE_BINDING_CONTRACT_ID"],
    ["wire", "src/native/contract.ts", "CURRENT_WIRE_CONTRACT_ID"],
  ]) {
    const value = contract(source, constant);
    if (!data.includes(value)) fail(`no current ${label} contract ID ${value} in ${name}`);
  }
};

const verifyHeader = (path = HEADER, name = "the host C header"): void => {
  const text = readFileSync(path, "utf8");
  for (const symbol of C_SYMBOLS) if (!text.includes(symbol)) fail(`no ${symbol} in ${name}`);
};

const appleIdentifier = (triple: string): string =>
  triple === "aarch64-apple-ios" ? "ios-arm64" : "ios-arm64-simulator";

const version = (value: string): number[] => {
  const parts = value.split(".").map(Number);
  return [...parts, 0, 0, 0, 0].slice(0, 4);
};

const newer = (left: number[], right: number[]): boolean => {
  for (let at = 0; at < 4; at++) if (left[at] !== right[at]) return left[at] > right[at];
  return false;
};

/** Refuse an object in an `otool -l` listing that targets an iOS newer than the package minimum. */
const deployment = (listing: string): void => {
  let current = "unknown object";
  let relevant = false;
  for (const line of listing.split("\n")) {
    if (line.endsWith(":")) {
      [current, relevant] = [line.slice(0, -1), false];
      continue;
    }
    const command = /^\s*cmd (LC_[A-Z0-9_]+)/.exec(line);
    if (command) {
      relevant = command[1] === "LC_BUILD_VERSION" || command[1] === "LC_VERSION_MIN_IPHONEOS";
      continue;
    }
    const found = /^\s*(?:minos|version) ([0-9]+(?:\.[0-9]+)*)$/.exec(line);
    if (relevant && found && newer(version(found[1]), version(IOS_DEPLOYMENT_TARGET))) {
      fail(
        `${current}'s iOS target ${found[1]} is past the package minimum ${IOS_DEPLOYMENT_TARGET}`,
      );
    }
  }
};

const appleSymbols = (library: string): void => {
  const architecture = read("xcrun", ["lipo", "-archs", library]).trim();
  if (architecture !== "arm64") fail(`${library}'s architecture is ${architecture}, not arm64`);
  const work = mkdtempSync(join(tmpdir(), "convex-embedded-mobile-"));
  try {
    const members = read("xcrun", ["ar", "-t", library])
      .split("\n")
      .filter((member) => member.startsWith("convex_embedded_host") && member.endsWith(".o"));
    if (members.length === 0) fail(`no ${architecture} object files in ${library}`);
    read("xcrun", ["ar", "-x", library], { cwd: work });
    const symbols = members
      .map((member) => read("xcrun", ["nm", "-gUj", member], { cwd: work }))
      .join("");
    requireSymbols(symbols, C_SYMBOLS, `${library} (${architecture})`);
    const objects = readdirSync(work)
      .filter((name) => name.endsWith(".o"))
      .sort();
    // `otool -l` takes the objects in batches, so a large archive never overruns ARG_MAX.
    for (let start = 0; start < objects.length; start += 64) {
      deployment(
        read("xcrun", ["otool", "-l", ...objects.slice(start, start + 64)], { cwd: work }),
      );
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
};

const appleFiles = (root: string, identifier: string, library: string, headers: string): string => {
  const path = join(root, identifier, library);
  present(path);
  contractIds(path, identifier);
  const header = join(root, identifier, headers, "convex_embedded_host.h");
  const map = join(root, identifier, headers, "module.modulemap");
  present(header);
  present(map);
  if (!readFileSync(map, "utf8").includes('header "convex_embedded_host.h"')) {
    fail(`the ${identifier} module map names no header`);
  }
  verifyHeader(header, `the ${identifier} packaged header`);
  return path;
};

const verifyApple = (): void => {
  verifyHeader();
  const framework = join(NATIVE, "apple/ConvexEmbedded.xcframework");
  if (!existsSync(framework)) fail(`no mobile Apple artifact ${framework}`);
  const info = join(framework, "Info.plist");
  present(info);
  const expected = slices(IOS_TRIPLES);
  if (process.platform !== "darwin") {
    const text = readFileSync(info, "utf8");
    for (const triple of expected) {
      const identifier = appleIdentifier(triple);
      if (!text.includes(identifier)) fail(`no ${identifier} in the Apple XCFramework`);
      appleFiles(framework, identifier, `${MOBILE}.a`, "Headers");
    }
    return;
  }
  const plist = JSON.parse(read("plutil", ["-convert", "json", "-o", "-", info])) as {
    AvailableLibraries?: Array<Record<string, unknown>>;
  };
  const libraries = plist.AvailableLibraries ?? [];
  if (libraries.length !== expected.length) {
    fail(
      `the Apple XCFramework's slices are not exactly ${expected.map(appleIdentifier).join(", ")}`,
    );
  }
  for (const triple of expected) {
    const identifier = appleIdentifier(triple);
    const entry = libraries.find((item) => item.LibraryIdentifier === identifier);
    const variant = triple === "aarch64-apple-ios" ? undefined : "simulator";
    if (
      entry === undefined ||
      entry.SupportedPlatform !== "ios" ||
      entry.SupportedPlatformVariant !== variant ||
      String(entry.SupportedArchitectures) !== "arm64" ||
      entry.BinaryPath !== `${MOBILE}.a`
    ) {
      fail(
        `the Apple XCFramework's ${identifier} declaration is not an ios arm64 ${MOBILE}.a slice`,
      );
      return;
    }
    appleSymbols(
      appleFiles(framework, identifier, String(entry.LibraryPath), String(entry.HeadersPath)),
    );
  }
};

const androidTool = (name: string): string => {
  let ndk: string;
  try {
    ndk = androidNdk(process.env);
  } catch {
    return name === "llvm-readelf" ? "readelf" : "nm";
  }
  const prebuilt = join(ndk, "toolchains/llvm/prebuilt");
  const hosts = readdirSync(prebuilt).filter((entry) => !entry.startsWith("."));
  if (hosts.length !== 1) fail(`found ${hosts.length} hosts under ${prebuilt}, not one ${name}`);
  const tool = join(prebuilt, hosts[0], "bin", name);
  present(tool);
  return tool;
};

const verifyAndroid = (env: Env = process.env): void => {
  verifyHeader();
  present(join(NATIVE, "android/include/convex_embedded_host.h"));
  const [readelf, nm] = [androidTool("llvm-readelf"), androidTool("llvm-nm")];
  for (const abi of slices(Object.keys(ANDROID_TARGETS))) {
    const library = join(NATIVE, "android", abi, `${MOBILE}.so`);
    present(library);
    contractIds(library, abi);
    if (!read(readelf, ["-hW", library]).includes(ANDROID_MACHINES[abi])) {
      fail(`the ${abi} Android artifact is not built for its ABI`);
    }
    const alignments = read(readelf, ["-lW", library])
      .split("\n")
      .filter((line) => /^\s*LOAD\s/.test(line))
      .map((line) => Number.parseInt(line.trim().split(/\s+/).at(-1) ?? "0", 16));
    if (alignments.length === 0 || alignments.some((alignment) => alignment < PAGE_ALIGNMENT)) {
      fail(`the ${abi} Android artifact is not 16 KiB page aligned`);
    }
    if (read(readelf, ["-dW", library]).includes("libc++_shared.so")) {
      fail(`the ${abi} Android artifact needs libc++_shared.so, which an app need not ship`);
    }
    const unresolved = read(nm, ["-D", "--undefined-only", "--just-symbol-name", library])
      .split("\n")
      .filter((symbol) => /^_Z(?:N?St|TVN10__cxxabiv1)/.test(symbol));
    if (unresolved.length > 0) {
      fail(
        `the ${abi} Android artifact leaves libc++ symbols unresolved: ${unresolved.join(", ")}`,
      );
    }
    const symbols = read(nm, ["-D", "--defined-only", "--just-symbol-name", library]);
    requireSymbols(symbols, JNI_SYMBOLS, abi);
    requireSymbols(symbols, MODULE_SYMBOLS, abi);
    if (env.CONVEX_EMBEDDED_DIAGNOSTICS === "1") requireSymbols(symbols, DIAGNOSTIC_SYMBOLS, abi);
    else
      for (const symbol of DIAGNOSTIC_SYMBOLS)
        if (symbols.includes(symbol))
          fail(`${symbol} is in ${abi}, which is not a diagnostics build`);
  }
};

const mobileFlags = (log: string, env: Env, file: string): void =>
  verify(
    log,
    "host",
    MOBILE.replace(/^lib/, ""),
    profile(MOBILE_PROFILE, env),
    undefined,
    [],
    true,
    file,
  );

/** The iOS minimum the Swift package and the podspec name is the one the library is built for. */
const iosMinimum = (): void => {
  for (const [file, pattern] of [
    [join(ROOT, "packages/swift/Package.swift"), /\.iOS\("([\d.]+)"\)/],
    [
      join(ROOT, "packages/platforms/react-native/ConvexEmbeddedNative.podspec"),
      /:ios => "([\d.]+)"/,
    ],
  ] as const) {
    const named = pattern.exec(readFileSync(file, "utf8"))?.[1];
    if (named !== IOS_DEPLOYMENT_TARGET)
      fail(`${relative(ROOT, file)} names iOS ${named ?? "nothing"}, not ${IOS_DEPLOYMENT_TARGET}`);
  }
};

const ios = (env: Env = process.env): void => {
  if (process.platform !== "darwin") fail("iOS XCFrameworks need Xcode on macOS");
  iosMinimum();
  const chosen = slices(IOS_TRIPLES);
  for (const triple of chosen) {
    const use = profiled(triple);
    const log = cargo(
      `mobile-${triple}`,
      [
        "rustc",
        ...MOBILE_CRATE,
        "staticlib",
        "--features",
        env.CONVEX_EMBEDDED_DIAGNOSTICS === "1" ? "abi-c,diagnostics" : "abi-c",
        "--target",
        triple,
        ...use.flags,
        "--",
        "--cfg",
        "regions",
      ],
      {
        ...env,
        ...PINNED,
        CARGO_TARGET_DIR: TARGET,
        IPHONEOS_DEPLOYMENT_TARGET: IOS_DEPLOYMENT_TARGET,
      },
    );
    mobileFlags(log, env, use.file);
  }
  const work = join(TARGET, "mobile-xcframework");
  const headers = join(work, "headers");
  const destination = join(NATIVE, "apple/ConvexEmbedded.xcframework");
  rmSync(work, { recursive: true, force: true });
  rmSync(destination, { recursive: true, force: true });
  mkdirSync(headers, { recursive: true });
  copyFileSync(HEADER, join(headers, "convex_embedded_host.h"));
  copyFileSync(MODULE_MAP, join(headers, "module.modulemap"));
  const libraries = chosen.flatMap((triple) => {
    const library = join(TARGET, triple, MOBILE_PROFILE, `${MOBILE}.a`);
    present(library);
    return ["-library", library, "-headers", headers];
  });
  mkdirSync(dirname(destination), { recursive: true });
  run("xcodebuild", ["-create-xcframework", ...libraries, "-output", destination], { env });
  placeSources(join(SWIFT, "Sources/ConvexEmbedded"), join(NATIVE, "apple/ConvexEmbedded"));
  verifyApple();
};

/**
 * The native library's sources, which React Native's module compiles beside its own
 * (docs/spec/runtime/native.yaml, Platform), placed as files: CocoaPods lists a pod's files
 * without descending into a linked directory, and Android lint fails resolving a class whose
 * source it reached through one.
 */
const placeSources = (source: string, destination: string): void => {
  rmSync(destination, { recursive: true, force: true });
  cpSync(source, destination, { recursive: true });
};

const SWIFT = join(ROOT, "packages/swift");

const ANDROID_TRIPLES = Object.values(ANDROID_TARGETS);

/** What each artifact statically links (`tools/notices.ts`): its crates, per target. */
const SWIFT_SHIPMENT: Shipment = {
  linked: [{ crate: "host", targets: IOS_TRIPLES, features: "abi-c" }],
};
const KOTLIN = join(ROOT, "packages/kotlin");
const KOTLIN_SHIPMENT: Shipment = {
  linked: [{ crate: "host", targets: ANDROID_TRIPLES, features: "abi-jni" }],
};
const PACKAGE_NAME = "@estifanos-sh/convex-embedded";
const PLATFORM_SHIPMENTS: Record<string, Shipment> = {
  embedded: {
    linked: [{ crate: "node", targets: ["wasm32-wasip1"] }],
    bundled: join(PACKAGE, "dist"),
  },
  "darwin-arm64": {
    linked: [
      { crate: "node", targets: ["aarch64-apple-darwin"] },
      { crate: "runtime", targets: ["aarch64-apple-darwin"], features: "compile" },
    ],
  },
  "linux-x64-gnu": {
    linked: [{ crate: "runtime", targets: ["x86_64-unknown-linux-gnu"], features: "compile" }],
  },
  "react-native": {
    linked: [
      { crate: "host", targets: IOS_TRIPLES, features: "abi-c" },
      { crate: "host", targets: ANDROID_TRIPLES, features: "abi-jni" },
    ],
    combined: "LICENSES",
  },
};

/**
 * The license files an artifact carries, written into `directory`: the license, the NOTICE that
 * names the files derived from the Convex SDKs, and the notices for what `shipment` links.
 */
const noticed = (directory: string, heading: string, shipment: Shipment): void => {
  copyFileSync(join(ROOT, "LICENSE"), join(directory, "LICENSE"));
  copyFileSync(join(ROOT, "NOTICE"), join(directory, "NOTICE"));
  const notices = new Notices(ROOT).render(heading, shipment);
  writeFileSync(join(directory, "THIRD_PARTY_NOTICES"), notices);
  if (shipment.combined === undefined) return;
  writeFileSync(
    join(directory, shipment.combined),
    [
      readFileSync(join(ROOT, "LICENSE"), "utf8"),
      readFileSync(join(ROOT, "NOTICE"), "utf8"),
      notices,
    ].join("\n\n"),
  );
};
const LOCAL_BINARY =
  '.binaryTarget(name: "ConvexEmbeddedHost", path: "ConvexEmbedded.xcframework")';

/**
 * The Swift package `version` releases, under `dir`: `package/`, the tree its git repository holds
 * at the tag `version`, whose `Package.swift` names the XCFramework by URL and checksum, and
 * beside it `ConvexEmbedded.xcframework.zip`, which that URL serves.
 */
const swiftRelease = (version: string | undefined, dir: string | undefined): void => {
  if (version === undefined || !/^\d+\.\d+\.\d+$/.test(version) || dir === undefined)
    return fail("--release takes a version (0.0.19) and a directory outside the checkout");
  iosMinimum();
  const out = resolve(dir);
  if (!relative(ROOT, out).startsWith("..")) fail(`${out} is inside the checkout`);
  const tree = join(out, "package");
  const zip = join(out, "ConvexEmbedded.xcframework.zip");
  rmSync(out, { recursive: true, force: true });
  mkdirSync(tree, { recursive: true });
  run("ditto", [
    "-c",
    "-k",
    "--sequesterRsrc",
    "--keepParent",
    join(NATIVE, "apple/ConvexEmbedded.xcframework"),
    zip,
  ]);
  // `swift package` leaves a `.build` directory where it runs.
  const scratch = mkdtempSync(join(tmpdir(), "convex-embedded-checksum-"));
  const checksum = read("swift", ["package", "compute-checksum", zip], { cwd: scratch }).trim();
  rmSync(scratch, { recursive: true, force: true });
  const manifest = readFileSync(join(SWIFT, "Package.swift"), "utf8");
  if (!manifest.includes(LOCAL_BINARY))
    fail(`packages/swift/Package.swift names no ${LOCAL_BINARY}`);
  const url = `https://pkg.estifanos.sh/embedded/${version}/ConvexEmbedded.xcframework.zip`;
  writeFileSync(
    join(tree, "Package.swift"),
    manifest.replace(
      LOCAL_BINARY,
      `.binaryTarget(\n      name: "ConvexEmbeddedHost",\n      url: "${url}",\n      checksum: "${checksum}")`,
    ),
  );
  for (const name of ["Sources", "Plugins", "Tests"])
    cpSync(join(SWIFT, name), join(tree, name), { recursive: true });
  // The plugins share `Application.swift` by a link in the checkout; the release holds the file.
  for (const file of readdirSync(join(tree, "Plugins"), { recursive: true, encoding: "utf8" })) {
    const at = join(tree, "Plugins", file);
    if (!lstatSync(at).isSymbolicLink()) continue;
    rmSync(at);
    copyFileSync(join(SWIFT, "Plugins", file), at);
  }
  noticed(tree, "the Swift package", SWIFT_SHIPMENT);
  console.log(`checksum ${checksum}`);
  built(tree);
  built(zip);
};

const cargoNdk = (env: Env): string => {
  try {
    return read("cargo", ["ndk", "--version"], { env });
  } catch {
    return "";
  }
};

/** The `minSdk` the Kotlin library and the React Native module name is the API the libraries are linked for. */
const androidMinimum = (): void => {
  for (const [file, pattern] of [
    [join(ROOT, "packages/kotlin/build.gradle.kts"), /minSdk = (\d+)/],
    [join(REACT_NATIVE, "android/build.gradle"), /minSdk (\d+)/],
  ] as const) {
    const named = pattern.exec(readFileSync(file, "utf8"))?.[1];
    if (named !== ANDROID_MIN_SDK)
      fail(`${relative(ROOT, file)} names minSdk ${named ?? "nothing"}, not ${ANDROID_MIN_SDK}`);
  }
};

const android = (env: Env = process.env): void => {
  androidMinimum();
  const ndk = androidNdk(env);
  const found = cargoNdk(env);
  if (!found.includes(CARGO_NDK_VERSION))
    fail(`cargo-ndk ${CARGO_NDK_VERSION} needed, found "${found.trim()}"`);
  const revision = existsSync(join(ndk, "source.properties"))
    ? /Pkg\.Revision\s*=\s*(\S+)/.exec(readFileSync(join(ndk, "source.properties"), "utf8"))?.[1]
    : undefined;
  if (revision !== ANDROID_NDK_VERSION)
    fail(`the NDK at ${ndk} is ${revision ?? "not an NDK"}, not ${ANDROID_NDK_VERSION}`);
  const abis = slices(Object.keys(ANDROID_TARGETS));
  const output = join(TARGET, "mobile-android");
  rmSync(output, { recursive: true, force: true });
  for (const abi of abis) {
    const use = profiled(ANDROID_TARGETS[abi]);
    const log = cargo(
      `mobile-${abi}`,
      [
        "ndk",
        "--platform",
        ANDROID_MIN_SDK,
        "--target",
        abi,
        "--output-dir",
        output,
        "rustc",
        ...MOBILE_CRATE,
        "cdylib",
        "--features",
        env.CONVEX_EMBEDDED_DIAGNOSTICS === "1" ? "abi-jni,diagnostics" : "abi-jni",
        ...use.flags,
        "--",
        "--cfg",
        "regions",
        "-C",
        "link-arg=-lc++abi",
      ],
      // ICU's C++ links libc++ and its ABI library statically: a native Kotlin app ships no
      // `libc++_shared.so`, and the library's own copy keeps its symbols hidden beside React
      // Native's.
      {
        ...env,
        ...PINNED,
        CARGO_TARGET_DIR: TARGET,
        ANDROID_NDK_HOME: ndk,
        ANDROID_NDK_ROOT: ndk,
        CXXSTDLIB: "c++_static",
      },
    );
    mobileFlags(log, env, use.file);
  }
  for (const abi of abis) {
    const source = join(output, abi, `${MOBILE}.so`);
    present(source);
    const destination = join(NATIVE, "android", abi, `${MOBILE}.so`);
    mkdirSync(dirname(destination), { recursive: true });
    renameSync(source, destination);
  }
  // The module's row builder (`android/CMakeLists.txt`) compiles against the library's header.
  mkdirSync(join(NATIVE, "android/include"), { recursive: true });
  copyFileSync(HEADER, join(NATIVE, "android/include/convex_embedded_host.h"));
  placeSources(join(ROOT, "packages/kotlin/src/main/kotlin"), join(NATIVE, "android/library"));
  verifyAndroid(env);
};

const RUSTUP_VERSION = "1.28.2";
const RUSTUP_INSTALLERS: Record<string, string> = {
  "darwin-arm64":
    "aarch64-apple-darwin:20ef5516c31b1ac2290084199ba77dbbcaa1406c45c1d978ca68558ef5964ef5",
  "linux-x64":
    "x86_64-unknown-linux-gnu:20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c",
};
// Gradle refuses a JDK newer than it knows, so the Android build takes this major, never `java`.
const JDK_MAJOR = 17;

const jdk = (env: Env): string | undefined => {
  const candidates = [env.JAVA_HOME].filter((home): home is string => !!home);
  if (process.platform === "darwin") {
    // java_home answers its newest JDK when none matches, so its answer is checked too.
    try {
      candidates.push(read("/usr/libexec/java_home", ["-v", String(JDK_MAJOR)], { env }).trim());
    } catch {}
  }
  candidates.push(
    "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
  );
  return candidates.find((home) => {
    try {
      const release = readFileSync(join(home, "release"), "utf8");
      return Number(/^JAVA_VERSION="(?:1\.)?(\d+)/m.exec(release)?.[1]) === JDK_MAJOR;
    } catch {
      return false;
    }
  });
};

/**
 * Install the pinned toolchain a mobile build needs on a bare machine (an EAS builder): rustup,
 * the pinned channel and targets, and for Android cargo-ndk, the JDK and the NDK. Returns the
 * environment the build runs in.
 */
const prepare = async (target: string, dry: boolean): Promise<Env> => {
  const env: Env = { ...process.env };
  const step = (command: string, args: string[]): void => {
    console.log(`+ ${[command, ...args].join(" ")}`);
    if (!dry) run(command, args, { env });
  };
  const probe = (command: string, args: string[]): string => {
    if (dry) return "";
    try {
      return read(command, args, { env });
    } catch {
      return "";
    }
  };
  const path = (...directories: string[]): void => {
    env.PATH = [...directories, env.PATH ?? ""].join(delimiter);
  };
  env.CARGO_HOME ??= join(homedir(), ".cargo");
  env.RUSTUP_HOME ??= join(homedir(), ".rustup");
  path(join(env.CARGO_HOME, "bin"));
  if (probe("rustup", ["--version"]).trim() === "") {
    const installer = RUSTUP_INSTALLERS[`${process.platform}-${process.arch}`];
    if (installer === undefined)
      fail(`rustup ${RUSTUP_VERSION} bootstraps only on macOS arm64 and Linux x64`);
    const [host, sha256] = installer.split(":");
    const url = `https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/${host}/rustup-init`;
    console.log(`+ curl ${url}`);
    if (!dry) {
      const bytes = new Uint8Array(await (await fetch(url)).arrayBuffer());
      const digest = createHash("sha256").update(bytes).digest("hex");
      if (digest !== sha256) fail(`the rustup installer's SHA-256 is ${digest}, not ${sha256}`);
      const work = mkdtempSync(join(tmpdir(), "convex-embedded-rustup-"));
      const file = join(work, "rustup-init");
      writeFileSync(file, bytes);
      chmodSync(file, 0o755);
      step(file, ["-y", "--profile", "minimal", "--default-toolchain", "none", "--no-modify-path"]);
      rmSync(work, { recursive: true, force: true });
    }
  }
  const toolchain = readFileSync(join(ROOT, "rust-toolchain.toml"), "utf8");
  const channel = /channel\s*=\s*"([^"]+)"/.exec(toolchain)?.[1];
  const components = /components\s*=\s*\[([^\]]+)\]/.exec(toolchain)?.[1];
  if (channel === undefined || components === undefined) {
    fail("no channel or components in rust-toolchain.toml");
    return env;
  }
  step("rustup", [
    "toolchain",
    "install",
    channel,
    "--profile",
    "minimal",
    ...[...components.matchAll(/"([^"]+)"/g)].flatMap((match) => ["--component", match[1]]),
  ]);
  const targets =
    target === "ios"
      ? slices(IOS_TRIPLES)
      : slices(Object.keys(ANDROID_TARGETS)).map((abi) => ANDROID_TARGETS[abi]);
  step("rustup", ["target", "add", "--toolchain", channel, ...targets]);
  if (target !== "android") return env;
  const home = jdk(env);
  if (home !== undefined) {
    env.JAVA_HOME = home;
    path(join(home, "bin"));
  }
  if (!probe("cargo", ["ndk", "--version"]).includes(CARGO_NDK_VERSION)) {
    step("cargo", [
      `+${channel}`,
      "install",
      "cargo-ndk",
      "--version",
      CARGO_NDK_VERSION,
      "--locked",
      "--force",
    ]);
  }
  const sdk = androidSdk(env);
  if (sdk !== undefined) env.ANDROID_HOME = env.ANDROID_SDK_ROOT = sdk;
  const configured = env.ANDROID_NDK_HOME || env.ANDROID_NDK_ROOT;
  const wanted = sdk === undefined ? undefined : join(sdk, "ndk", ANDROID_NDK_VERSION);
  const found = [configured, wanted].find((ndk) => pinned(ndk));
  if (found !== undefined) {
    env.ANDROID_NDK_HOME = env.ANDROID_NDK_ROOT = found;
    return env;
  }
  if (sdk === undefined || wanted === undefined) {
    if (dry) {
      console.log(`+ sdkmanager 'ndk;${ANDROID_NDK_VERSION}'`);
      return env;
    }
    fail("no Android SDK: point ANDROID_HOME or ANDROID_SDK_ROOT at it");
    return env;
  }
  const tools = join(sdk, "cmdline-tools");
  if (existsSync(tools)) {
    path(
      ...readdirSync(tools)
        .map((entry) => join(tools, entry, "bin"))
        .filter((bin) => existsSync(bin)),
    );
  }
  step("sdkmanager", ["--install", `ndk;${ANDROID_NDK_VERSION}`]);
  if (!dry && !pinned(wanted))
    fail(`installing Android NDK ${ANDROID_NDK_VERSION} left none at ${wanted}`);
  env.ANDROID_NDK_HOME = env.ANDROID_NDK_ROOT = wanted;
  return env;
};

const mobile = async (
  action: string,
  prepared: boolean,
  dry: boolean,
  release: string[] | undefined,
): Promise<void> => {
  let target = action;
  if (target === "eas") {
    target = process.env.EAS_BUILD_PLATFORM ?? "";
    if (target !== "ios" && target !== "android")
      fail('EAS_BUILD_PLATFORM must be "android" or "ios"');
    prepared = true;
  }
  let env: Env = process.env;
  if (prepared) {
    if (target !== "ios" && target !== "android")
      fail(`--prepare takes ios, android or eas, not ${target}`);
    env = await prepare(target, dry);
    if (dry) {
      console.log(`+ node tools/build.ts mobile ${target}`);
      return;
    }
  }
  if (release !== undefined && target !== "ios") fail("--release takes ios");
  if (target === "ios") {
    ios(env);
    if (release !== undefined) swiftRelease(release[0], release[1]);
  } else if (target === "android") android(env);
  else if (target === "verify") {
    verifyApple();
    verifyAndroid();
  } else if (target === "verify:ios") verifyApple();
  else if (target === "verify:android") verifyAndroid();
  else fail(`mobile takes ios, android, eas, verify, verify:ios or verify:android, not ${target}`);
};

/** Type-checks the Swift and Kotlin libraries against the core's header and wire types, both halves reporting. */
/** Gradle over `project`, on the JDK and Android SDK this machine has. */
const gradle = (project: string, tasks: string[], env: Env): void => {
  const home = jdk(env);
  const sdk = androidSdk(env);
  if (home === undefined)
    fail(`no JDK ${JDK_MAJOR}: set JAVA_HOME or install openjdk@${JDK_MAJOR}`);
  if (sdk === undefined) fail("no Android SDK: point ANDROID_HOME or ANDROID_SDK_ROOT at it");
  run("gradle", ["-p", project, ...tasks], {
    env: { ...env, JAVA_HOME: home, ANDROID_HOME: sdk, ANDROID_SDK_ROOT: sdk },
  });
};

const hosts = (env: Env = process.env): void => {
  const failures: string[] = [];
  const attempt = (half: () => void): void => {
    try {
      half();
    } catch (error) {
      if (!(error instanceof Failure)) throw error;
      failures.push(error.message);
    }
  };
  attempt(() => {
    const sources = readdirSync(join(SWIFT, "Sources/ConvexEmbedded"), { recursive: true })
      .map(String)
      .filter((file) => file.endsWith(".swift"))
      .map((file) => join(SWIFT, "Sources/ConvexEmbedded", file));
    const sdk = read("xcrun", ["--sdk", "iphonesimulator", "--show-sdk-path"], { env }).trim();
    run(
      "swiftc",
      [
        "-typecheck",
        "-swift-version",
        "5",
        "-target",
        `arm64-apple-ios${IOS_DEPLOYMENT_TARGET}-simulator`,
        "-sdk",
        sdk,
        "-I",
        dirname(HEADER),
        ...sources,
      ],
      { env },
    );
  });
  attempt(() => gradle(join(ROOT, "packages/kotlin"), ["compileDebugKotlin"], env));
  if (failures.length > 0) fail(failures.join("\n"));
};

/** The bytes of `path`, and of every file under it when it is a directory; a link counts as itself. */
const bytes = (path: string): number => {
  const stat = lstatSync(path);
  if (!stat.isDirectory()) return stat.size;
  return readdirSync(path).reduce((sum, name) => sum + bytes(join(path, name)), 0);
};

const built = (artifact: string): void => {
  const where = relative(ROOT, artifact);
  const shown = where.startsWith("..") || isAbsolute(where) ? artifact : where;
  console.log(`${shown}  ${(bytes(artifact) / 1_000_000).toFixed(1)} MB`);
  console.log(artifact);
};

/**
 * Every package published beside `PACKAGE` at its version, each carrying its license and the
 * notices for what it links: they publish in lockstep, and the main package names its platform
 * packages at that exact version. The Android library and the Gradle plugin read the version from
 * `PACKAGE`'s manifest themselves and take their notices from here.
 */
const lockstep = (): string => {
  const field = /^ {2}"version": "([^"]+)",$/m;
  const version =
    field.exec(readFileSync(join(PACKAGE, "package.json"), "utf8"))?.[1] ??
    fail("packages/embedded/package.json names no version");
  for (const name of readdirSync(PLATFORMS)) {
    const at = join(PLATFORMS, name, "package.json");
    if (!existsSync(at)) continue;
    const text = readFileSync(at, "utf8");
    if (!field.test(text)) fail(`${at} names no version`);
    writeFileSync(at, text.replace(field, `  "version": "${version}",`));
    noticed(
      join(PLATFORMS, name),
      `${PACKAGE_NAME}-${name}`,
      PLATFORM_SHIPMENTS[name] ?? fail(`no shipment for ${name}`),
    );
  }
  // The main package's notices name what its bundles inline, so they follow `vp pack`, which
  // `all` runs first; a platform package's `prepack` runs this without a `dist`.
  if (existsSync(join(PACKAGE, "dist")))
    noticed(PACKAGE, PACKAGE_NAME, PLATFORM_SHIPMENTS.embedded);
  // Gradle packs `src/main/resources` into the library's and the plugin's jars.
  for (const [directory, heading, shipment] of [
    [KOTLIN, "the Android library", KOTLIN_SHIPMENT],
    [join(KOTLIN, "plugin"), "the Gradle plugin", { linked: [] }],
  ] as const) {
    const meta = join(directory, "src/main/resources/META-INF");
    mkdirSync(meta, { recursive: true });
    noticed(meta, `sh.estifanos.convex.embedded: ${heading}`, shipment);
  }
  return PLATFORMS;
};

/** The packages `publish` releases: the workspace's public packages, which publish in lockstep. */
const RELEASED = [
  PACKAGE_NAME,
  `${PACKAGE_NAME}-darwin-arm64`,
  `${PACKAGE_NAME}-linux-x64-gnu`,
  `${PACKAGE_NAME}-react-native`,
];

/** What every released artifact says of where it lives; `publish` refuses one that says otherwise. */
const RELEASE_URLS = {
  homepage: "https://estifanos.sh/convex-embedded/",
  repository: "https://github.com/estifanos-sh/convex-embedded",
  bugs: "https://github.com/estifanos-sh/convex-embedded/issues",
} as const;

const repositoryOf = (url: string): string =>
  url
    .replace(/^git\+/, "")
    .replace(/^scm:git:(?:ssh:\/\/git@)?/, "https://")
    .replace(/\.git$/, "");

/** The URLs the npm packages, the Cargo manifests and the React Native podspec carry. */
const checkManifestUrls = (directories: readonly string[]): string[] => {
  const wrong: string[] = [];
  const expect = (
    where: string,
    name: string,
    actual: string | undefined,
    wanted: string,
  ): void => {
    if (actual !== wanted) wrong.push(`${where} ${name} is ${actual ?? "missing"}, not ${wanted}`);
  };
  for (const directory of directories) {
    const manifest: unknown = JSON.parse(readFileSync(join(directory, "package.json"), "utf8"));
    const field = (key: string): unknown =>
      typeof manifest === "object" && manifest !== null && key in manifest
        ? Reflect.get(manifest, key)
        : undefined;
    const text = (value: unknown, key: string): string | undefined => {
      const inner =
        typeof value === "object" && value !== null ? Reflect.get(value, key) : undefined;
      return typeof inner === "string" ? inner : undefined;
    };
    const where = relative(ROOT, join(directory, "package.json"));
    const homepage = field("homepage");
    expect(
      where,
      "homepage",
      typeof homepage === "string" ? homepage : undefined,
      RELEASE_URLS.homepage,
    );
    expect(where, "bugs.url", text(field("bugs"), "url"), RELEASE_URLS.bugs);
    const repository = text(field("repository"), "url");
    expect(
      where,
      "repository.url",
      repository && repositoryOf(repository),
      RELEASE_URLS.repository,
    );
  }
  const literal = (file: string, key: string): string | undefined =>
    new RegExp(`^${key} = "([^"]*)"$`, "m").exec(readFileSync(join(ROOT, file), "utf8"))?.[1];
  for (const file of ["Cargo.toml", "crates/relay/Cargo.toml"]) {
    expect(file, "homepage", literal(file, "homepage"), RELEASE_URLS.homepage);
    expect(file, "repository", literal(file, "repository"), RELEASE_URLS.repository);
  }
  for (const group of ["crates", "bench"])
    for (const each of readdirSync(join(ROOT, group))) {
      const file = join(group, each, "Cargo.toml");
      if (!existsSync(join(ROOT, file)) || each === "relay") continue;
      const text = readFileSync(join(ROOT, file), "utf8");
      for (const key of ["homepage", "repository"])
        if (!text.includes(`${key}.workspace = true`))
          wrong.push(`${file} does not inherit ${key}`);
    }
  const podspec = "packages/platforms/react-native/ConvexEmbeddedNative.podspec";
  const pod = readFileSync(join(ROOT, podspec), "utf8");
  if (/^\s*s\.(?:homepage|source) = .*https?:/m.test(pod))
    wrong.push(`${podspec} names a URL its package.json does not`);
  if (!pod.includes('package["homepage"]') || !pod.includes('package["repository"]'))
    wrong.push(`${podspec} does not take its homepage and source from package.json`);
  return wrong;
};

/** The URLs every POM `publishAllPublicationsToLocalRepository` wrote carries. */
const checkPomUrls = (repositories: readonly string[]): string[] => {
  const wrong: string[] = [];
  for (const repository of repositories) {
    const poms: string[] = [];
    const collect = (directory: string): void => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) collect(path);
        else if (entry.name.endsWith(".pom")) poms.push(path);
      }
    };
    if (existsSync(repository)) collect(repository);
    if (poms.length === 0) wrong.push(`${relative(ROOT, repository)} holds no POM`);
    for (const pom of poms) {
      const text = readFileSync(pom, "utf8");
      const url = (block: string): string | undefined =>
        new RegExp(`<${block}>[\\s\\S]*?<url>([^<]*)</url>`).exec(text)?.[1];
      const top = text
        .replace(/<(scm|issueManagement|licenses|organization|developers)>[\s\S]*?<\/\1>/g, "")
        .match(/<url>([^<]*)<\/url>/)?.[1];
      const where = relative(ROOT, pom);
      const scm = url("scm");
      const found: [string, string | undefined, string][] = [
        ["homepage", top, RELEASE_URLS.homepage],
        ["scm url", scm && repositoryOf(scm), RELEASE_URLS.repository],
        ["issueManagement url", url("issueManagement"), RELEASE_URLS.bugs],
      ];
      for (const [name, actual, wanted] of found)
        if (actual !== wanted)
          wrong.push(`${where} ${name} is ${actual ?? "missing"}, not ${wanted}`);
    }
  }
  return wrong;
};

/**
 * Every release is made here: it builds everything `npm pack` ships, writes the Android library
 * and Gradle plugin to their local repositories (`build/repo`), and only then, unless `dry`,
 * publishes the npm packages and, given a repository URL, the Maven ones. `pnpm publish` run by
 * hand stops at each package's `prepublishOnly`.
 */
const publish = async (dry: boolean, maven: string | undefined): Promise<void> => {
  const listed: unknown = JSON.parse(read("pnpm", ["ls", "-r", "--depth", "-1", "--json"]));
  const found = new Set<string>();
  const directories: string[] = [];
  for (const each of Array.isArray(listed) ? listed : []) {
    if (typeof each !== "object" || each === null || ("private" in each && each.private === true))
      continue;
    if ("name" in each && typeof each.name === "string") found.add(each.name);
    if ("path" in each && typeof each.path === "string") directories.push(each.path);
  }
  if (found.size !== RELEASED.length || RELEASED.some((name) => !found.has(name)))
    fail(
      `the workspace's public packages are ${[...found].join(", ")}, not ${RELEASED.join(", ")}`,
    );
  const unfit = checkManifestUrls(directories);
  if (unfit.length > 0) fail(`a manifest's URLs differ from the release's:\n${unfit.join("\n")}`);
  if (!dry) {
    if (read("git", ["status", "--porcelain", "--untracked-files=no"]).trim() !== "")
      fail("the working tree has changes: release from a committed tree");
    if (maven !== undefined && !process.env.ORG_GRADLE_PROJECT_signingInMemoryKey)
      fail("a Maven release is signed: set ORG_GRADLE_PROJECT_signingInMemoryKey");
  }
  await ARTIFACTS.all.build();
  const library = join(ROOT, "packages/kotlin");
  const plugin = join(library, "plugin");
  gradle(library, ["publishReleasePublicationToLocalRepository"], process.env);
  gradle(plugin, ["publishAllPublicationsToLocalRepository"], process.env);
  const askew = checkPomUrls([join(library, "build/repo"), join(plugin, "build/repo")]);
  if (askew.length > 0) fail(`a POM's URLs differ from the release's:\n${askew.join("\n")}`);
  if (dry) {
    run("pnpm", ["publish", "-r", "--ignore-scripts", "--no-git-checks", "--dry-run"]);
    return;
  }
  run("pnpm", ["publish", "-r", "--ignore-scripts"]);
  if (maven === undefined) return;
  gradle(
    library,
    ["publishReleasePublicationToRemoteRepository", `-PconvexEmbeddedMaven=${maven}`],
    process.env,
  );
  gradle(
    plugin,
    ["publishAllPublicationsToRemoteRepository", `-PconvexEmbeddedMaven=${maven}`],
    process.env,
  );
};

/** What one artifact name builds: its usage, the source trees it fetches first, and its build. */
interface Artifact {
  /** Its arguments, `""` for none, and what it builds, wrapped at the usage text's column. */
  readonly args: string;
  readonly does: string;
  /** The external source trees (`tools/sources.ts`) it needs fetched before it runs. */
  readonly sources: readonly string[];
  readonly build: () => Promise<void>;
}

const ENGINE = ["icu4c", "quickjs-ng"];
const EVERY = SOURCES.map(({ name }) => name);
const COLUMN = 25;

const [name, ...rest] = process.argv.slice(2);
const flag = (arg: string): boolean => rest.includes(arg);

const ARTIFACTS: Record<string, Artifact> = {
  wasm: {
    args: "[--names|--heap]",
    does: `the browser module and its capability modules into dist/wasm (--names,
                         --heap: target/names, target/heap; never packed)`,
    sources: EVERY,
    build: async () => {
      if (flag("--names") && flag("--heap")) fail("--names and --heap: one of them");
      built(await wasm(flag("--names"), flag("--heap")));
    },
  },
  sequence: {
    args: "",
    does: "the module the Convex component runs into dist/wasm",
    sources: [],
    build: async () => built(sequence()),
  },
  native: {
    args: "[--heap]",
    does: "the Node addon into packages/platforms/<target> (--heap: target/heap/native)",
    sources: ENGINE,
    build: async () => built(native(flag("--heap"))),
  },
  hosts: {
    args: "",
    does: "type-check the Swift and Kotlin libraries (swiftc, gradle compileDebugKotlin)",
    sources: [],
    build: async () => hosts(),
  },
  mobile: {
    args: `<ios|android|eas|verify|verify:ios|verify:android> [--prepare] [--dry-run]
         [--release <version> <dir>]`,
    does: `(--release, with ios: the released Swift package into <dir>/package and
                         its zipped XCFramework beside it, named by URL and checksum)`,
    sources: ENGINE,
    build: async () => {
      const at = rest.indexOf("--release");
      await mobile(
        rest.find((arg) => !arg.startsWith("--")) ?? "verify",
        flag("--prepare"),
        flag("--dry-run"),
        at < 0 ? undefined : rest.slice(at + 1, at + 3),
      );
    },
  },
  pgo: {
    args: "",
    does: `the profile the native libraries build with, trained on the Node addon and
                         kept in target/pgo by the digest of its sources; a build that runs before
                         install takes it from there`,
    sources: ENGINE,
    build: async () => built(profiled().file),
  },
  packer: {
    args: "",
    does: "the pack compiler into packages/platforms/<target>, beside the Node addon",
    sources: ENGINE,
    build: async () => built(packer()),
  },
  linux: {
    args: "",
    does: `the packer step in an amd64 Docker container: the pack compiler into
                         packages/platforms/linux-x64-gnu`,
    sources: ENGINE,
    build: async () => built(linux()),
  },
  icu: {
    args: "",
    does: `the ICU data file every host installs, into dist/icu and the React
                         Native package`,
    sources: ENGINE,
    build: async () => built(icuData()),
  },
  version: {
    args: "",
    does: `every packages/platforms package at the main package's version, with
                         its license and third-party notices`,
    sources: [],
    build: async () => built(lockstep()),
  },
  runtime: {
    args: "[--gate] [--core] [--smoke] [--rows a,b]",
    does: `QuickJS-ng's pack compiler and the gate runner into target/runtime, and the
                         compatibility gate's rows (--gate: fail while a row differs;
                         --rows: only the rows whose names start with these prefixes;
                         --core: run each row in the product's core through the Node host, over
                         the platform package and dist/icu, comparing values and failures; --smoke: only
                         open the gate pack in the engine, run a mutation and read its row back)`,
    sources: ENGINE,
    build: async () => {
      const at = rest.indexOf("--rows");
      const only = at >= 0 ? (rest[at + 1] ?? "").split(",").filter((prefix) => prefix !== "") : [];
      built(await runtime(flag("--gate"), only, flag("--core"), flag("--smoke")));
    },
  },
  clippy: {
    args: "",
    does: "clippy over the crates the browser module compiles, for wasm32-wasip1",
    sources: EVERY,
    build: clippyWasm,
  },
  relay: {
    args: "",
    does: `the relay an operator runs for a deployment into target/relay, against
                         its patched iroh-relay`,
    sources: [],
    build: async () => built(await relay()),
  },
  sources: {
    args: "",
    does: `fetch the external source trees into target/sources (wasi-sdk, ICU4C,
                         QuickJS-ng, iroh-relay, binaryen's wasm-split)`,
    sources: EVERY,
    build: async () => console.log(`target/sources`),
  },
  publish: {
    args: "[--dry-run] [--maven <url>]",
    does: `a release: everything npm pack ships, then the four npm packages in lockstep
                         (pnpm publish -r) and, with --maven, the Android library and Gradle plugin
                         to that repository, signed with the key in ORG_GRADLE_PROJECT_signingInMemoryKey;
                         --dry-run publishes nothing and leaves the Maven files in
                         packages/kotlin/build/repo and packages/kotlin/plugin/build/repo`,
    sources: EVERY,
    build: async () => {
      const at = rest.indexOf("--maven");
      const url = at < 0 ? undefined : rest[at + 1];
      if (at >= 0 && (url === undefined || url.startsWith("--")))
        fail("--maven takes a repository URL");
      await publish(flag("--dry-run"), url);
    },
  },
  all: {
    args: "",
    does: `everything npm pack ships in the four packages, and the root README.md
                         and CHANGELOG.md beside the main package's`,
    sources: EVERY,
    build: async () => {
      run("node", [join(ROOT, "tools/generate.ts"), "--check"]);
      // The tree's one README is the root's; the tarball carries a gitignored copy.
      // pnpm 11 stats every packed file after `postpack`, so a `postpack` that removes the copy fails the pack.
      copyFileSync(join(ROOT, "README.md"), join(PACKAGE, "README.md"));
      copyFileSync(join(ROOT, "CHANGELOG.md"), join(PACKAGE, "CHANGELOG.md"));
      run(VP, ["pack"], { cwd: PACKAGE });
      built(lockstep());
      built(await wasm(false, false));
      built(native(false));
      built(packer());
      built(linux());
      built(icuData());
      ios();
      android();
    },
  },
};

const usage = (): string =>
  [
    "usage: node tools/build.ts <artifact>",
    ...Object.entries(ARTIFACTS).map(([each, { args, does }]) => {
      const head = `  ${[each, args].filter((part) => part !== "").join(" ")}`;
      return head.length < COLUMN
        ? `${head.padEnd(COLUMN)}${does}`
        : `${head}\n${" ".repeat(COLUMN)}${does}`;
    }),
  ].join("\n");

const artifact = name !== undefined && Object.hasOwn(ARTIFACTS, name) ? ARTIFACTS[name] : undefined;
try {
  if (artifact === undefined) {
    console.error(usage());
    process.exitCode = 2;
  } else {
    fenced();
    for (const each of artifact.sources) await source(each);
    await artifact.build();
  }
} catch (error) {
  if (!(error instanceof Failure)) throw error;
  console.error(`build failed: ${error.message}`);
  process.exitCode = 1;
}
