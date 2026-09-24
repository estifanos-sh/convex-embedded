#!/usr/bin/env node
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { posix, relative, resolve } from "node:path";
import {
  isClassDeclaration,
  isExpressionWithTypeArguments,
  isFunctionDeclaration,
  isIdentifier,
  isInterfaceDeclaration,
  isTypeAliasDeclaration,
  isTypeQueryNode,
  isTypeReferenceNode,
  isVariableStatement,
  SyntaxKind,
  type ClassDeclaration,
  type FunctionDeclaration,
  type InterfaceDeclaration,
  type Node,
  type TypeAliasDeclaration,
  type VariableStatement,
} from "typescript/unstable/ast";
import { API, SymbolFlags, type Symbol as CheckerSymbol } from "typescript/unstable/sync";
import { parseSync, runnerImport } from "vite-plus";
import { workspaceVp } from "../../../config/workspace.ts";

type JsonObject = Record<string, unknown>;

interface SourceMutation {
  after: string;
  before: string;
  file: string;
}

interface DeclarationRoot {
  file: string;
  names: string[];
}

interface ContractDeclaration {
  kind: string;
  text: string;
}

interface WireSurface extends JsonObject {
  endpoints: { pull: string; push: string; upload: string };
  errors: string[];
}

interface Span {
  end: number;
  start: number;
  verbatim: boolean;
}

type NamedDeclaration =
  | ClassDeclaration
  | FunctionDeclaration
  | InterfaceDeclaration
  | TypeAliasDeclaration
  | VariableStatement;

/**
 * The invariant every contract ID rests on: it hashes normalized tokens, never a compiler's
 * printed output. Comments are dropped, whitespace between tokens collapses to one space, and
 * literal text stays verbatim, so the digest is independent of the TypeScript compiler, its
 * printer, and its version; only an edit to the source itself rotates it.
 */
class TokenSource {
  readonly #spans: Span[] = [];
  readonly text: string;

  constructor(file: string, text: string) {
    this.text = text;
    const parsed = parseSync(file, text);
    const error = parsed.errors[0];
    if (error) throw new Error(`${file} does not parse: ${error.message}`);
    for (const { start, end } of parsed.comments) this.#spans.push({ start, end, verbatim: false });
    this.#collect(parsed.program);
    this.#spans.sort((left, right) => left.start - right.start);
  }

  normalize(start = 0, end = this.text.length): string {
    let output = "";
    let pendingSpace = false;
    const write = (value: string) => {
      if (pendingSpace && output.length > 0) output += " ";
      pendingSpace = false;
      output += value;
    };
    let next = this.#spans.findIndex((span) => span.end > start);
    if (next < 0) next = this.#spans.length;
    let index = start;
    while (index < end) {
      const span = this.#spans[next];
      if (span !== undefined && span.start <= index) {
        next += 1;
        if (span.verbatim) write(this.text.slice(index, Math.min(span.end, end)));
        else pendingSpace = true;
        index = Math.max(index, span.end);
        continue;
      }
      const current = this.text[index] ?? "";
      index += 1;
      if (/\s/.test(current)) pendingSpace = true;
      else write(current);
    }
    return output;
  }

  #collect(value: unknown): void {
    if (typeof value !== "object" || value === null) return;
    if (Array.isArray(value)) {
      for (const item of value) this.#collect(item);
      return;
    }
    const node = value as JsonObject;
    if (
      (node.type === "Literal" || node.type === "TemplateElement" || node.type === "JSXText") &&
      typeof node.start === "number" &&
      typeof node.end === "number"
    ) {
      this.#spans.push({ start: node.start, end: node.end, verbatim: true });
      return;
    }
    for (const child of Object.values(node)) this.#collect(child);
  }
}

const root = resolve(import.meta.dirname, "../../..");
const sourceMutation = readSourceMutation();
let sourceMutationApplied = false;
const descriptor = JSON.parse(sourceText("protocol/embedded.json"));
const { checkpoint, replay, surface: wireSurface } = validateDescriptor(descriptor);
wireSurface.validators = await transportValidators();
const semanticSurfaces = new Map<string, unknown>([
  ["hosted", hostedSurface()],
  ["browser", browserSurface()],
  ["mobile", mobileSurface()],
  ["storage", storageSurface()],
]);
const id = contractId({ descriptor, hosted: semanticSurfaces.get("hosted") });
if (sourceMutation && !sourceMutationApplied) {
  // A mutation that reached no input makes "this edit did not rotate the ID" vacuously true.
  throw new Error(`test source mutation was never applied to ${sourceMutation.file}`);
}
printSemanticSurface();
const browserId = semanticContractId("browser-coordination", semanticSurfaces.get("browser"));
const mobileId = semanticContractId("mobile-bridge", semanticSurfaces.get("mobile"));
const storageId = semanticContractId("storage-binding", semanticSurfaces.get("storage"));
if (process.argv.includes("--print-contract-ids")) {
  writeFileSync(
    1,
    `${JSON.stringify({ wire: id, browser: browserId, mobile: mobileId, storage: storageId })}\n`,
  );
  process.exit(0);
}
const outputs = new Map([
  [
    resolve(root, "packages/embedded/src/contract/generated.ts"),
    `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\nexport const CURRENT_WIRE_CONTRACT_ID = ${JSON.stringify(id)} as const;\nexport const WIRE_BLOB_CHUNK_BYTES = ${checkpoint.chunkBytes};\nexport const WIRE_CHECKPOINT_MAX_BYTES = ${checkpoint.maxBytes};\nexport const WIRE_REPLAY_WINDOW_MS = ${replay.windowMs};\nexport const WIRE_SURFACE = ${JSON.stringify(wireSurface, null, 2)} as const;\nexport const WIRE_ERROR_PROTOCOL_MISMATCH = WIRE_SURFACE.errors[0];\nexport type WireContractId = typeof CURRENT_WIRE_CONTRACT_ID;\n`,
  ],
  [
    resolve(root, "crates/storage/src/contract.rs"),
    `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\npub const CURRENT_WIRE_CONTRACT_ID: &str =\n    ${JSON.stringify(id)};\npub const CURRENT_MOBILE_BRIDGE_CONTRACT_ID: &str =\n    ${JSON.stringify(mobileId)};\npub const CURRENT_STORAGE_BINDING_CONTRACT_ID: &str =\n    ${JSON.stringify(storageId)};\npub const WIRE_BLOB_CHUNK_BYTES: usize = ${rustInteger(checkpoint.chunkBytes)};\npub const WIRE_CHECKPOINT_MAX_BYTES: usize = ${rustInteger(checkpoint.maxBytes)};\npub const WIRE_REPLAY_WINDOW_MS: i64 = ${rustInteger(replay.windowMs)};\npub const WIRE_ENDPOINT_PULL: &str = ${JSON.stringify(wireSurface.endpoints.pull)};\npub const WIRE_ENDPOINT_PUSH: &str = ${JSON.stringify(wireSurface.endpoints.push)};\npub const WIRE_ENDPOINT_UPLOAD: &str = ${JSON.stringify(wireSurface.endpoints.upload)};\n`,
  ],
  [
    resolve(root, "packages/embedded/src/browser/coordinator/contract.ts"),
    `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\nexport const CURRENT_BROWSER_COORDINATION_CONTRACT_ID = ${JSON.stringify(browserId)} as const;\n`,
  ],
  [
    resolve(root, "packages/embedded/src/expo/contract.ts"),
    `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\nexport const CURRENT_MOBILE_BRIDGE_CONTRACT_ID = ${JSON.stringify(mobileId)} as const;\nexport const CURRENT_WIRE_CONTRACT_ID = ${JSON.stringify(id)} as const;\n`,
  ],
  [
    resolve(root, "packages/embedded/src/storage/contract.ts"),
    `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\nexport const CURRENT_STORAGE_BINDING_CONTRACT_ID = ${JSON.stringify(storageId)} as const;\n`,
  ],
  [
    resolve(root, "packages/embedded/src/component/_generated/component.ts"),
    generatedComponentWithContract(
      resolve(root, "packages/embedded/src/component/_generated/component.ts"),
      id,
    ),
  ],
  [
    resolve(root, "protocol/remote/envelopes.json"),
    fixtureWithCurrentContracts(resolve(root, "protocol/remote/envelopes.json"), {
      contractId: id,
    }),
  ],
  [
    resolve(root, "protocol/storage/binding.json"),
    fixtureWithCurrentContracts(resolve(root, "protocol/storage/binding.json"), {
      bindingContractId: storageId,
      wireContractId: id,
    }),
  ],
  [
    resolve(root, "protocol/embedded.json"),
    descriptorWithValidators("protocol/embedded.json", wireSurface.validators),
  ],
  [resolve(root, "crates/mobile/src/dispatch.rs"), mobileDispatch()],
  [
    resolve(root, "protocol/mobile/envelopes.json"),
    fixtureWithCurrentContracts(resolve(root, "protocol/mobile/envelopes.json"), {
      bridgeContractId: mobileId,
    }),
  ],
]);
const check = process.argv.includes("--check");
let changed = false;
const changedPaths: string[] = [];
for (const [path, content] of outputs) {
  let existing = "";
  try {
    existing = sourceText(relative(root, path));
  } catch {}
  if (!generatedEqual(path, existing, content)) {
    changed = true;
    changedPaths.push(path);
    if (!check) writeFileSync(path, content);
  }
}
if (!check && changed) {
  execFileSync(
    workspaceVp(),
    [
      "fmt",
      ...[...outputs.keys()].filter(
        (path) => path.endsWith(".ts") && !path.includes("/_generated/"),
      ),
    ],
    {
      cwd: root,
      stdio: "inherit",
    },
  );
}
if (check && changed) {
  console.error(`Generated contract drift: ${changedPaths.join(", ")}`);
  process.exitCode = 1;
}

/**
 * Prints one semantic surface and exits, so the hashed inputs can be asserted directly. Without it
 * the only observable is the digest, which cannot distinguish "no path participates" from "the path
 * happens to be unchanged".
 */
function printSemanticSurface(): void {
  const at = process.argv.indexOf("--print-surface");
  if (at < 0) return;
  const name = process.argv[at + 1] ?? "";
  if (!semanticSurfaces.has(name)) {
    throw new Error(`unknown semantic surface: ${name}`);
  }
  // Synchronous write to fd 1: process.exit discards a buffered async write to a pipe.
  writeFileSync(1, `${canonicalJson(printableSemanticSurface(semanticSurfaces.get(name)))}\n`);
  process.exit(0);
}

function printableSemanticSurface(surface: unknown): unknown {
  if (typeof surface !== "object" || surface === null || Array.isArray(surface)) return surface;
  return Object.fromEntries(
    Object.entries(surface as JsonObject).filter(([key]) => key !== "implementation"),
  );
}

// Convex codegen bakes `v.literal(CURRENT_WIRE_CONTRACT_ID)` into the component API as a literal
// type; a rotation has to carry it along or the hosted define compiles against the old contract.
function generatedComponentWithContract(path: string, contractId: string): string {
  return readFileSync(path, "utf8").replace(
    /contractId: "sha256:[0-9a-f]{64}"/g,
    `contractId: ${JSON.stringify(contractId)}`,
  );
}

function fixtureWithCurrentContracts(path: string, contracts: Record<string, string>): string {
  const source = sourceText(path);
  const fixture = JSON.parse(source) as Record<string, unknown>;
  let output = source;
  for (const [key, current] of Object.entries(contracts)) {
    const stale = fixture[key];
    if (typeof stale !== "string") {
      throw new Error(`${path} must declare a string ${key}.`);
    }
    output = output.replaceAll(stale, current);
  }
  return output;
}

/**
 * The hosted endpoints' exported Convex validators, each digested over its recursively
 * canonicalized JSON. The wire contract ID appears in them as a literal and is itself derived from
 * these digests, so it is replaced by a placeholder. The endpoints' validators read nothing from
 * the installation, so an empty schema and component expose them.
 */
async function transportValidators(): Promise<Record<string, string>> {
  const load = async (file: string): Promise<unknown> =>
    (
      await runnerImport<unknown>(resolve(root, file), {
        configFile: false,
        logLevel: "error",
        root: resolve(root, "packages/embedded"),
      })
    ).module;
  const [server, schema, generated] = await Promise.all([
    load("packages/embedded/src/server.ts"),
    load("packages/embedded/src/schema.ts"),
    load("packages/embedded/src/contract/generated.ts"),
  ]);
  const contract = Reflect.get(Object(generated), "CURRENT_WIRE_CONTRACT_ID");
  if (typeof contract !== "string") throw new Error("the generated wire contract ID is missing");
  const call = (module: unknown, name: string, ...args: unknown[]): unknown => {
    const fn = Reflect.get(Object(module), name);
    if (typeof fn !== "function") throw new Error(`${name} is not exported`);
    return Reflect.apply(fn, undefined, args);
  };
  const embedded = call(server, "defineEmbedded", {
    component: {},
    schema: call(schema, "defineEmbeddedSchema", {}),
  });
  const exported = (endpoint: string, part: "exportArgs" | "exportReturns"): string => {
    const text = call(Reflect.get(Object(embedded), endpoint), part);
    if (typeof text !== "string") throw new Error(`${endpoint} does not export its ${part}`);
    const canonical = canonicalJson(JSON.parse(text), (value) =>
      value === contract ? "$CURRENT_WIRE_CONTRACT_ID" : value,
    );
    return `sha256:${createHash("sha256").update(canonical).digest("hex")}`;
  };
  return {
    pullArgs: exported("pull", "exportArgs"),
    pushArgs: exported("push", "exportArgs"),
    uploadArgs: exported("upload", "exportArgs"),
    pullReturns: exported("pull", "exportReturns"),
    pushReturns: exported("push", "exportReturns"),
    uploadReturns: exported("upload", "exportReturns"),
  };
}

function descriptorWithValidators(path: string, validators: unknown): string {
  let output = sourceText(path);
  for (const [name, digest] of Object.entries(Object(validators))) {
    output = output.replace(
      new RegExp(`"${name}": "sha256:[0-9a-f]{64}"`),
      `"${name}": ${JSON.stringify(digest)}`,
    );
  }
  return output;
}

function canonicalJson(value: unknown, leaf: (value: unknown) => unknown = (same) => same): string {
  const current = leaf(value);
  if (current === null || typeof current !== "object") return JSON.stringify(current);
  if (Array.isArray(current))
    return `[${current.map((item) => canonicalJson(item, leaf)).join(",")}]`;
  const object = current as JsonObject;
  return `{${Object.keys(object)
    .sort()
    .map((key) => `${JSON.stringify(key)}:${canonicalJson(object[key], leaf)}`)
    .join(",")}}`;
}

/** Format generated integer literals to satisfy Rust's readability lint. */
function rustInteger(value: number): string {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new Error(`Expected a non-negative safe integer, received ${value}`);
  }
  return value.toLocaleString("en-US").replaceAll(",", "_");
}

function semanticContractId(domain: string, surface: unknown): string {
  return contractId({ domain, surface });
}

function browserSurface(): unknown {
  return {
    declarations: typescriptDeclarations([
      {
        file: "packages/embedded/src/browser/coordinator/protocol.ts",
        names: ["Term", "Message", "Frame"],
      },
      { file: "packages/embedded/src/browser/protocol.ts", names: ["RuntimeIdentity"] },
      {
        file: "packages/embedded/src/browser/identity.ts",
        names: ["BundleIdentity", "assertSameRuntimeIdentity"],
      },
    ]),
  };
}

/**
 * What a deployment admits: every source the hosted admission, commit, restore and push paths
 * import, and the protocol laws they are held to. A change to any of them is a change to what a
 * deployment accepts, which devices built against another contract must not assume.
 */
function hostedSurface(): unknown {
  return {
    implementation: typescriptImplementations(
      importClosure([
        "packages/embedded/src/component/commit.ts",
        "packages/embedded/src/component/revision.ts",
        "packages/embedded/src/component/merge/admission.ts",
        "packages/embedded/src/component/merge/engine.ts",
        "packages/embedded/src/component/merge/field.ts",
        "packages/embedded/src/server/push.ts",
      ]),
    ),
    laws: ["protocol/merge/invalid/semantic", "protocol/merge/inert"].flatMap((directory) =>
      readdirSync(resolve(root, directory))
        .filter((entry) => entry.endsWith(".json"))
        .sort(compareStrings)
        .map((entry) => {
          const file = `${directory}/${entry}`;
          return { file, law: JSON.parse(sourceText(file)) as unknown };
        }),
    ),
  };
}

/**
 * The package sources `roots` reach through relative imports. Generated contract files are
 * outputs of this digest, so reaching them would make the digest depend on itself.
 */
function importClosure(roots: string[]): string[] {
  const seen = new Set<string>();
  const visit = (file: string) => {
    if (seen.has(file) || file.includes("/_generated/") || file.includes("/src/contract/")) return;
    seen.add(file);
    for (const statement of parseSync(file, sourceText(file)).program.body) {
      const specifier =
        statement.type === "ImportDeclaration" ||
        statement.type === "ExportAllDeclaration" ||
        statement.type === "ExportNamedDeclaration"
          ? statement.source?.value
          : undefined;
      if (specifier === undefined || !specifier.startsWith(".")) continue;
      const target = posix.join(posix.dirname(file), specifier).replace(/\.js$/, "");
      const resolved = [`${target}.ts`, `${target}/index.ts`, target].find(
        (candidate) => candidate.endsWith(".ts") && existsSync(resolve(root, candidate)),
      );
      if (resolved !== undefined) visit(resolved);
    }
  };
  for (const file of roots) visit(file);
  return [...seen];
}

/** Every path the mobile binding invokes on the typed artifact table, as `ExpoBinding` spells it. */
function mobileOperations(): string[] {
  return operationsIn(
    "packages/embedded/src/expo/store.ts",
    /this\.(?:binding\.)?invoke\(\s*"([a-z][A-Za-z0-9.]*)"/g,
  );
}

/** The dispatch of every mobile operation to the Rust handler its path names, snake-cased. */
function mobileDispatch(): string {
  const arms = mobileOperations().map((operation) => {
    const handler = operation
      .replaceAll(".", "_")
      .replaceAll(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    return `        ${JSON.stringify(operation)} => Some(super::${handler}),\n`;
  });
  return `// Generated by packages/embedded/scripts/contract.ts. Do not edit.\nuse crate::Operation;\n\npub(crate) fn operation(path: &str) -> Option<Operation> {\n    match path {\n${arms.join("")}        _ => None,\n    }\n}\n`;
}

function mobileSurface(): unknown {
  return {
    declarations: typescriptDeclarations([
      {
        file: "packages/embedded/src/expo/codec.ts",
        names: ["NativeEnvelope", "NativeResponse", "encodeRequest", "decodeResponse"],
      },
      {
        file: "packages/embedded/src/expo/runtime.ts",
        names: ["NativeStoreObject", "NativeModule", "ExpoRuntime"],
      },
      { file: "packages/embedded/src/expo/store.ts", names: ["ExpoBinding", "ExpoRemote"] },
    ]),
    operations: mobileOperations(),
    markers: markersIn("packages/embedded/src/expo/codec.ts"),
    ffi: exportedRustFunctions("crates/mobile/src/ffi.rs"),
    serdeShapes: rustSerdeShapes([
      "crates/storage/src/types/doc.rs",
      "crates/storage/src/types/migration.rs",
      "crates/storage/src/types/mutation.rs",
      "crates/storage/src/types/schedule.rs",
      "crates/storage/src/types/upload.rs",
    ]),
    implementation: rustImplementations([
      "crates/mobile/src",
      "crates/storage/src",
      "crates/merge/src",
    ]),
  };
}

function storageSurface(): unknown {
  return {
    declarations: typescriptDeclarations([
      {
        file: "packages/embedded/src/storage/native.ts",
        names: [
          "BindingPage",
          "BindingCommitResult",
          "BindingRowChange",
          "BindingFieldExecution",
          "BindingRemoteStartOptions",
          "BindingDocCommit",
          "BindingDispositionWrite",
          "BindingMaterialization",
          "NativeBinding",
          "NativeClock",
          "NativeIdentity",
          "NativeMigration",
          "NativeOrigin",
          "NativeMutation",
          "NativeDoc",
          "NativeMerge",
          "NativeLedger",
          "NativeWal",
          "NativeBlob",
          "NativeResult",
          "NativeId",
          "NativeFile",
          "NativeUpload",
          "NativeSchedule",
          "NativeRemote",
          "NativeFence",
        ],
      },
      { file: "packages/embedded/src/browser/store.ts", names: ["WasmRemote", "WasmBinding"] },
      { file: "packages/embedded/src/storage/artifact.ts", names: ["ArtifactModule"] },
    ]),
    napi: napiSurface("crates/node/src"),
    opfsImports: opfsImportSurface(),
    implementation: rustImplementations([
      "crates/node/src",
      "crates/storage/src",
      "crates/merge/src",
    ]),
  };
}

function typescriptImplementations(files: string[]): Array<{ file: string; source: string }> {
  return files.sort(compareStrings).map((file) => {
    return { file, source: new TokenSource(file, sourceText(file)).normalize() };
  });
}

function rustImplementations(directories: string[]): Array<{ file: string; source: string }> {
  return directories
    .flatMap((directory) =>
      readdirSync(resolve(root, directory), { recursive: true })
        .filter((entry): entry is string => typeof entry === "string" && entry.endsWith(".rs"))
        .map((entry) => `${directory}/${entry}`.replaceAll("\\\\", "/")),
    )
    .filter(
      (file) =>
        file !== "crates/storage/src/contract.rs" &&
        file !== "crates/mobile/src/dispatch.rs" &&
        !file.includes("/contract/"),
    )
    .sort(compareStrings)
    .map((file) => ({ file, source: normalizeRust(sourceText(file)) }));
}

function normalizeRust(source: string): string {
  const input = stripRustTestItems(source);
  let output = "";
  let pendingSpace = false;
  let index = 0;
  const write = (value: string) => {
    if (pendingSpace && output.length > 0) output += " ";
    pendingSpace = false;
    output += value;
  };
  while (index < input.length) {
    const current = input[index]!;
    const next = input[index + 1];
    if (/\s/.test(current)) {
      pendingSpace = true;
      index += 1;
      continue;
    }
    if (current === "/" && next === "/") {
      index = input.indexOf("\n", index + 2);
      if (index < 0) break;
      pendingSpace = true;
      continue;
    }
    if (current === "/" && next === "*") {
      let depth = 1;
      index += 2;
      while (depth > 0 && index < input.length) {
        if (input[index] === "/" && input[index + 1] === "*") {
          depth += 1;
          index += 2;
        } else if (input[index] === "*" && input[index + 1] === "/") {
          depth -= 1;
          index += 2;
        } else {
          index += 1;
        }
      }
      pendingSpace = true;
      continue;
    }
    const literalEnd = rustLiteralEnd(input, index);
    if (literalEnd !== undefined) {
      write(input.slice(index, literalEnd));
      index = literalEnd;
      continue;
    }
    write(current);
    index += 1;
  }
  return output.trim();
}

function stripRustTestItems(source: string): string {
  let output = "";
  let index = 0;
  while (index < source.length) {
    const literalEnd = rustLiteralEnd(source, index);
    if (literalEnd !== undefined) {
      output += source.slice(index, literalEnd);
      index = literalEnd;
      continue;
    }
    if (source.startsWith("#[cfg(test)]", index)) {
      const after = index + "#[cfg(test)]".length;
      const module = /^\s*mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{/.exec(source.slice(after));
      // Unknown cfg-gated syntax stays hashed; guessing its extent can erase production code.
      if (module) {
        const open = after + module[0].length - 1;
        const close = rustBlockEnd(source, open);
        if (close < 0) throw new Error("unterminated Rust test module");
        index = close + 1;
        continue;
      }
    }
    output += source[index];
    index += 1;
  }
  return output;
}

function rustBlockEnd(source: string, open: number): number {
  let depth = 0;
  let index = open;
  while (index < source.length) {
    const literalEnd = rustLiteralEnd(source, index);
    if (literalEnd !== undefined) {
      index = literalEnd;
      continue;
    }
    if (source[index] === "{") depth += 1;
    if (source[index] === "}" && --depth === 0) return index;
    index += 1;
  }
  return -1;
}

function rustLiteralEnd(source: string, start: number): number | undefined {
  if (source.startsWith("//", start)) {
    const end = source.indexOf("\n", start + 2);
    return end < 0 ? source.length : end;
  }
  if (source.startsWith("/*", start)) {
    let depth = 1;
    let index = start + 2;
    while (index < source.length && depth > 0) {
      if (source.startsWith("/*", index)) {
        depth += 1;
        index += 2;
      } else if (source.startsWith("*/", index)) {
        depth -= 1;
        index += 2;
      } else index += 1;
    }
    if (depth !== 0) throw new Error("unterminated Rust block comment");
    return index;
  }
  if (source[start] === "r") {
    const raw = /^r(#+)?"/.exec(source.slice(start));
    if (raw) {
      const delimiter = `"${raw[1] ?? ""}`;
      const end = source.indexOf(delimiter, start + raw[0].length);
      if (end < 0) throw new Error("unterminated Rust raw string");
      return end + delimiter.length;
    }
  }
  if (source[start] === '"') {
    let index = start + 1;
    while (index < source.length) {
      if (source[index] === "\\") index += 2;
      else if (source[index++] === '"') return index;
    }
    throw new Error("unterminated Rust string");
  }
  if (source[start] === "'") {
    const character = /^'(?:\\(?:u\{[a-fA-F0-9_]+\}|x[a-fA-F0-9]{2}|.)|[^'\\\r\n])'/u.exec(
      source.slice(start),
    );
    if (character) return start + character[0].length;
  }
  return undefined;
}

function exportedRustFunctions(file: string): string[] {
  return [
    ...sourceText(file).matchAll(
      /#\[unsafe\(no_mangle\)\]\s+pub(?:\s+unsafe)?\s+extern "C" fn\s+([\s\S]*?)\{/g,
    ),
  ]
    .map((match) => match[1]!.replace(/\s+/g, " ").trim())
    .sort(compareStrings);
}

function rustSerdeShapes(files: string[]): string[] {
  const roots = new Set([
    "CountSpec",
    "MergeCheckpoint",
    "MergeEffectCursor",
    "MergeEffectPage",
    "MergeEffectRecord",
    "MergeFieldAuthorRequest",
    "MergeFieldDef",
    "MergeFieldKind",
    "MergeFieldManifest",
    "MergeObservation",
    "MergeOp",
    "MergeProjectedValue",
    "MergeRefusal",
    "MergeRefusalPage",
    "MergeToken",
    "FileStore",
    "IdMapping",
    "MutationCall",
    "OriginCursor",
    "OriginPage",
    "ReadSpec",
    "ScheduledJob",
    "StoreSchema",
    "TableDef",
    "TablePlacement",
    "WriteBatch",
  ]);
  files.push("crates/mobile/src/model.rs", "crates/mobile/src/remote.rs");
  const declarations = new Map<string, string>();
  for (const file of files) {
    const source = sourceText(file);
    for (const match of source.matchAll(/(?:#\[[^\n]+\]\s*)*pub (?:struct|enum)\s+(\w+)/g)) {
      const start = match.index!;
      const open = source.indexOf("{", start);
      if (open < 0) continue;
      let depth = 0;
      let end = open;
      for (; end < source.length; end++) {
        if (source[end] === "{") depth++;
        if (source[end] === "}" && --depth === 0) break;
      }
      declarations.set(match[1]!, source.slice(start, end + 1));
    }
  }
  const seen = new Set<string>();
  const visit = (name: string) => {
    if (seen.has(name)) return;
    seen.add(name);
    const declaration = declarations.get(name);
    if (!declaration) return;
    for (const reference of declaration.matchAll(/\b[A-Z][A-Za-z0-9_]*\b/g)) visit(reference[0]!);
  };
  for (const root of roots) visit(root);
  return [...seen]
    .flatMap((name) => declarations.get(name) ?? [])
    .map((value) =>
      value
        .replace(/\/\/[^\n]*/g, "")
        .replace(/\s+/g, " ")
        .trim(),
    )
    .sort(compareStrings);
}

/** Every napi-exported struct and method, by the receiver file that declares it. */
function napiSurface(directory: string): string[] {
  return readdirSync(resolve(root, directory))
    .filter((entry) => entry.endsWith(".rs") && entry !== "tests.rs")
    .sort(compareStrings)
    .flatMap((entry) =>
      [
        ...sourceText(`${directory}/${entry}`).matchAll(
          /#\[napi(?:\([^\n]*\))?\][\s\S]*?^ *pub (?:async )?fn\s+[^{]+|#\[napi(?:\([^\n]*\))?\][\s\S]*?^pub struct\s+[^{]+/gm,
        ),
      ]
        .map(
          (match) =>
            `${entry}: ${match[0]
              .replace(/\/\/[^\n]*/g, "")
              .replace(/\s+/g, " ")
              .trim()}`,
        )
        .sort(compareStrings),
    );
}

function opfsImportSurface(): string[] {
  const source = sourceText("packages/embedded/src/browser/opfs.ts");
  const start = source.indexOf(
    "  imports(memory: { buffer: ArrayBufferLike }): Record<string, unknown> {",
  );
  const end = source.indexOf("  static stub(): Record<string, unknown> {", start);
  if (start < 0 || end < 0) throw new Error("OPFS import surface is missing");
  const imports = source.slice(start, end);
  const methods = [...imports.matchAll(/^\s+(opfs_[A-Za-z0-9_]+): guarded\(\s*\(([^)]*)\)/gm)].map(
    (match) => `${match[1]}:${arity(match[2]!)}`,
  );
  const properties = [
    ...imports.matchAll(/^\s+(opfs_[A-Za-z0-9_]+):(?!\s*guarded\()\s*[^,]+,$/gm),
  ].map((match) => `${match[1]}:0`);
  const stub = source.slice(end).match(/return \{([\s\S]*?)\n\s*\};/)?.[1] ?? "";
  const stubKeys = [...stub.matchAll(/^\s+(opfs_[A-Za-z0-9_]+):/gm)].map((match) => match[1]!);
  const keys = [...methods, ...properties];
  if (
    keys
      .map((entry) => entry.slice(0, entry.indexOf(":")))
      .sort(compareStrings)
      .join(",") !== stubKeys.sort(compareStrings).join(",")
  )
    throw new Error("OPFS real and stub imports disagree");
  return keys.sort(compareStrings);
}

function arity(parameters: string): number {
  const trimmed = parameters.trim();
  return trimmed ? trimmed.split(",").length : 0;
}

function operationsIn(
  file: string,
  pattern: RegExp,
  map: (match: RegExpMatchArray) => string[] = (match) =>
    match[1] === undefined ? [] : [match[1]],
): string[] {
  const values = new Set<string>();
  for (const match of sourceText(file).matchAll(pattern)) {
    for (const value of map(match)) values.add(value);
  }
  return sortStrings([...values]);
}

function sortStrings(values: string[]): string[] {
  return values.sort((left, right) => left.localeCompare(right));
}

/**
 * Orders by UTF-16 code unit. `localeCompare` collates by the host's locale and ICU version, which
 * two machines need not share; a contract identity that depends on the sort order of its inputs
 * must not be able to differ between a developer's machine and CI.
 */
function compareStrings(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function markersIn(file: string): string[] {
  const source = sourceText(file);
  const values: string[] = [];
  for (const name of ["BUFFER", "FLOAT", "INTEGER"]) {
    const match = source.match(new RegExp(`const ${name} = "([^"\\n]+)";`));
    if (!match) throw new Error(`mobile codec marker ${name} is missing`);
    values.push(match[1]!);
  }
  return values;
}

function readSourceMutation(): SourceMutation | undefined {
  const index = process.argv.indexOf("--test-source-mutation");
  if (index < 0) return undefined;
  const [file, before, after] = process.argv.slice(index + 1, index + 4);
  if (!file || before === undefined || after === undefined) {
    throw new Error("--test-source-mutation needs <file> <before> <after>");
  }
  return { after, before, file };
}

function sourceText(file: string): string {
  return applySourceMutation(file, readFileSync(resolve(root, file), "utf8"));
}

function applySourceMutation(file: string, source: string): string {
  if (!sourceMutation || sourceMutation.file !== file) return source;
  if (!source.includes(sourceMutation.before)) {
    throw new Error(`test source mutation did not match ${file}`);
  }
  sourceMutationApplied = true;
  return source.replace(sourceMutation.before, sourceMutation.after);
}

function typescriptDeclarations(entries: DeclarationRoot[]): ContractDeclaration[] {
  const config = resolve(root, "tsconfig.contract.json");
  const rootPrefix = `${root}/`;
  const api = new API({
    cwd: root,
    fs: {
      fileExists: (fileName) => (fileName === config ? true : undefined),
      // The program reads through the same mutation hook as {@link sourceText}, so
      // `--test-source-mutation` reaches the declaration closure and not only the implementations.
      readFile: (fileName) => {
        if (fileName === config) {
          return JSON.stringify({
            compilerOptions: {
              module: "esnext",
              moduleResolution: "bundler",
              noEmit: true,
              skipLibCheck: true,
              target: "esnext",
            },
            files: entries.map(({ file }) => resolve(root, file)),
          });
        }
        const file = fileName.startsWith(rootPrefix) ? fileName.slice(rootPrefix.length) : "";
        return sourceMutation?.file === file ? sourceText(file) : undefined;
      },
    },
  });
  try {
    using snapshot = api.updateSnapshot({ openProjects: [config] });
    const project = snapshot.getProject(config);
    if (!project) throw new Error("contract declaration program did not open");
    const { checker, program } = project;
    /**
     * Every reached declaration participates except TypeScript's own standard library. `Promise`,
     * `Uint8Array`, and `ReadonlyArray` are the host language rather than this ABI: Rust, Swift,
     * and Kotlin implement them natively and never read `lib.es5.d.ts`, so no edit to one changes
     * what crosses a boundary.
     *
     * Dependency declarations are deliberately kept. `StoreSchema` embeds `ValidatorJSON` from the
     * `convex` peer dependency by structure and the Rust binding decodes exactly that shape, so a
     * change to it is a real ABI change. Excluding node_modules wholesale would silence it, and a
     * binary that loads against a shape it cannot decode is worse than one rebuild too many.
     */
    const declarations = new Map<string, ContractDeclaration>();
    const visited = new Set<number>();
    const sources = new Map<string, TokenSource>();
    const tokens = (fileName: string, text: string): TokenSource => {
      const cached = sources.get(fileName);
      if (cached) return cached;
      const parsed = new TokenSource(fileName, text);
      sources.set(fileName, parsed);
      return parsed;
    };

    const addSymbol = (input: CheckerSymbol | undefined): void => {
      if (!input) return;
      const symbol = input.flags & SymbolFlags.Alias ? checker.getAliasedSymbol(input) : input;
      if (visited.has(symbol.id)) return;
      visited.add(symbol.id);
      for (const handle of symbol.declarations) {
        const declaration = handle.resolve(project);
        if (!declaration) throw new Error(`declaration of ${symbol.name} did not resolve`);
        const file = declaration.getSourceFile();
        if (program.isSourceFileDefaultLibrary(file)) continue;
        const start = declaration.getStart(file);
        // Dedupe key only; the hashed value is `{ kind, text }`, so the absolute path stays out of
        // the surface while remaining correct for a declaration resolved outside the repo root.
        declarations.set(`${file.fileName}:${start}`, {
          kind: SyntaxKind[declaration.kind],
          text: tokens(file.fileName, file.text).normalize(start, declaration.end),
        });
        visitTypeReferences(declaration);
      }
    };
    const visitTypeReferences = (node: Node): void => {
      const names: Node[] = [];
      const visit = (child: Node): void => {
        const name = isTypeQueryNode(child)
          ? child.exprName
          : isExpressionWithTypeArguments(child)
            ? child.expression
            : isTypeReferenceNode(child)
              ? child.typeName
              : undefined;
        if (name) names.push(name);
        child.forEachChild(visit);
      };
      node.forEachChild(visit);
      // One checker round trip per declaration rather than one per reference.
      if (names.length > 0)
        for (const symbol of checker.getSymbolAtLocation(names)) addSymbol(symbol);
    };
    for (const { file, names } of entries) {
      const source = program.getSourceFile(resolve(root, file));
      if (!source) throw new Error(`contract source ${file} was not loaded`);
      for (const name of names) {
        const nameNode = source.statements
          .filter(
            (statement): statement is NamedDeclaration =>
              isClassDeclaration(statement) ||
              isFunctionDeclaration(statement) ||
              isInterfaceDeclaration(statement) ||
              isTypeAliasDeclaration(statement) ||
              isVariableStatement(statement),
          )
          .map(declarationNameNode)
          .find((node) => node !== undefined && isIdentifier(node) && node.text === name);
        if (!nameNode) throw new Error(`contract declaration ${name} is missing from ${file}`);
        addSymbol(checker.getSymbolAtLocation(nameNode));
      }
    }
    return [...declarations.values()].sort((left, right) =>
      compareStrings(`${left.kind}:${left.text}`, `${right.kind}:${right.text}`),
    );
  } finally {
    api.close();
  }
}

function declarationNameNode(declaration: NamedDeclaration): Node | undefined {
  if (isVariableStatement(declaration)) return declaration.declarationList.declarations[0]?.name;
  return declaration.name;
}

function contractId(value: unknown): string {
  return `sha256:${createHash("sha256").update(canonicalJson(value)).digest("hex")}`;
}

function generatedEqual(path: string, left: string, right: string): boolean {
  if (!path.endsWith(".ts")) return left === right;
  return normalizeGeneratedTypescript(left) === normalizeGeneratedTypescript(right);
}

function normalizeGeneratedTypescript(source: string): string {
  return source
    .replace(/"([A-Za-z_$][A-Za-z0-9_$]*)":/g, "$1:")
    .replace(/\s+/g, "")
    .replace(/,([}\]])/g, "$1");
}

function validateDescriptor(value: unknown): {
  checkpoint: { chunkBytes: number; maxBytes: number };
  replay: { windowMs: number };
  surface: WireSurface;
} {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("protocol/embedded.json must be an object");
  }
  const object = value as JsonObject;
  const surface = object.surface;
  validateSurface(surface);
  const checkpoint = object.checkpoint;
  if (typeof checkpoint !== "object" || checkpoint === null || Array.isArray(checkpoint)) {
    throw new Error("protocol/embedded.json must define a checkpoint object");
  }
  const checkpointObject = checkpoint as JsonObject;
  const integer = (field: string): number => {
    const candidate = checkpointObject[field];
    if (typeof candidate !== "number" || !Number.isSafeInteger(candidate) || candidate <= 0) {
      throw new Error(`protocol/embedded.json checkpoint.${field} must be a positive safe integer`);
    }
    return candidate;
  };
  const chunkBytes = integer("chunkBytes");
  const maxBytes = integer("maxBytes");
  if (checkpointObject.owner !== "server") {
    throw new Error("protocol/embedded.json checkpoint must declare the server owner");
  }
  // The replica assembles a checkpoint chunk by chunk and bounds both the total and the count, so a
  // ceiling that is not a whole number of chunks would make one of those two bounds bind first and
  // silently refuse a checkpoint the deployment is entitled to write.
  if (maxBytes % chunkBytes !== 0) {
    throw new Error(
      `protocol/embedded.json checkpoint.maxBytes must be a whole multiple of ${chunkBytes}`,
    );
  }
  // The deployment keeps a request's replay row this long; a device that finds its queued push
  // older treats the push as expired and sends it as a fresh request.
  const replay = object.replay;
  if (typeof replay !== "object" || replay === null || Array.isArray(replay)) {
    throw new Error("protocol/embedded.json must define a replay object");
  }
  const replayObject = replay as JsonObject;
  const windowMs = replayObject.windowMs;
  if (typeof windowMs !== "number" || !Number.isSafeInteger(windowMs) || windowMs <= 0) {
    throw new Error("protocol/embedded.json replay.windowMs must be a positive safe integer");
  }
  if (replayObject.owner !== "server") {
    throw new Error("protocol/embedded.json replay must declare the server owner");
  }
  return {
    checkpoint: { chunkBytes, maxBytes },
    replay: { windowMs },
    surface: surface as WireSurface,
  };
}

function validateSurface(surface: unknown): asserts surface is JsonObject {
  if (typeof surface !== "object" || surface === null || Array.isArray(surface)) {
    throw new Error("protocol/embedded.json surface must be an object");
  }
  const object = surface as JsonObject;
  const endpoints = object.endpoints;
  if (typeof endpoints !== "object" || endpoints === null || Array.isArray(endpoints)) {
    throw new Error("protocol validator surface must define endpoints");
  }
  for (const [name, expected] of Object.entries({
    pull: "embedded:pull",
    push: "embedded:push",
    upload: "embedded:upload",
  })) {
    if ((endpoints as JsonObject)[name] !== expected)
      throw new Error(`protocol endpoint ${name} must be ${expected}`);
  }
  for (const group of ["pull", "push"]) {
    if (typeof object[group] !== "object" || object[group] === null) {
      throw new Error(`protocol validator surface must define ${group} variants`);
    }
    for (const [kind, variant] of Object.entries(object[group] as JsonObject)) {
      const variantObject = variant as JsonObject | null;
      if (variantObject === null || !Array.isArray(variantObject.fields)) {
        throw new Error(`protocol ${group}.${kind} must define fields`);
      }
      const fields = variantObject.fields;
      if (
        fields.some((field) => typeof field !== "string") ||
        new Set(fields).size !== fields.length
      ) {
        throw new Error(`protocol ${group}.${kind} fields must be unique strings`);
      }
    }
  }
  if (
    !Array.isArray((object.upload as JsonObject | undefined)?.fields) ||
    !Array.isArray(object.errors) ||
    typeof object.validators !== "object" ||
    object.validators === null ||
    Array.isArray(object.validators)
  ) {
    throw new Error("protocol validator surface must define upload fields, errors, and validators");
  }
  for (const name of [
    "pullArgs",
    "pushArgs",
    "uploadArgs",
    "pullReturns",
    "pushReturns",
    "uploadReturns",
  ]) {
    const validator = (object.validators as JsonObject)[name];
    if (typeof validator !== "string" || !/^sha256:[0-9a-f]{64}$/.test(validator)) {
      throw new Error(`protocol validator surface validators.${name} must be a SHA-256 digest`);
    }
  }
}
