/**
 * Every `makeFunctionReference` in the authored test suite, compared against the argument validator
 * of the Convex function it names.
 *
 * @remarks
 * `makeFunctionReference<"mutation", ArgsType, ReturnType>("documents:write")` is an unchecked type
 * assertion. The author writes what they believe the function accepts; nothing compares that claim
 * to the function's declared `args`. TypeScript accepts it, `vp check` reports nothing, and the
 * mismatch surfaces only when the argument validator rejects the call at runtime. A test suite's
 * asserted signature is a stand-in for the real one, and a stand-in more permissive than the thing
 * it replaces certifies a bug as correct — `law:fake-parity`. `tests/browser/runtime.ts` asserted
 * that `documents:write` accepted `body`; the mutation declared no such field, four call sites
 * passed it, and 18 of the browser lane's 23 failures were that one line. The browser lane is not in
 * CI, so nothing saw it. This file runs in `surface`, which is.
 *
 * The rule is one statement: **the asserted argument type must admit no call the validator
 * rejects.** Two halves fall out of it. An asserted argument the validator does not declare is
 * always a defect, because Convex's argument validator refuses an undeclared field. A required
 * argument the validator declares must be asserted, and asserted as required, because an assertion
 * that omits it or marks it optional admits a call the validator refuses for a missing field. The
 * converse is not a defect: an *optional* argument the assertion omits is an argument the test
 * never passes, which the validator accepts.
 *
 * A reference is checked only when its target module is resolvable without running anything. Three
 * resolvers establish that, each from a binding the author wrote: the namespace a test file
 * constructs and hands to the runtime, the `convexDir` a Vite project mounts for the files it runs,
 * and a namespace import of a Convex module under the name the reference spells. Everything else is
 * excluded by name in {@link EXCLUDED}, which is pinned exactly — a reference this file cannot place
 * fails the pin rather than disappearing from the count.
 *
 * @internal
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import ts from "typescript";
import { describe, expect, test } from "vitest";

const packageRoot = join(dirname(fileURLToPath(import.meta.url)), "../..");
const testsRoot = join(packageRoot, "tests");

const sources = new Map<string, ts.SourceFile>();
function parse(file: string): ts.SourceFile {
  let source = sources.get(file);
  if (source === undefined) {
    source = ts.createSourceFile(file, readFileSync(file, "utf8"), ts.ScriptTarget.ESNext, true);
    sources.set(file, source);
  }
  return source;
}

function text(node: ts.Node): string {
  return node.getSourceFile().text.slice(node.getStart(), node.getEnd());
}

function key(node: ts.PropertyName): string {
  return ts.isIdentifier(node) || ts.isStringLiteral(node) ? node.text : text(node);
}

/** One argument list, by name, with whether the name must be passed. */
type Arguments = ReadonlyMap<string, boolean>;

/** One Convex module's exports that are function registrations. */
type Namespace = ReadonlyMap<string, Arguments | undefined>;

/**
 * The `args` validator of a function registration, or `undefined` when the expression is not a
 * registration or spells its arguments through something other than an object literal.
 */
function argumentValidator(node: ts.Expression): Arguments | undefined {
  let call = node;
  // A generated-style registration is wrapped: `Object.assign(mutationGeneric({...}), {...})`.
  if (
    ts.isCallExpression(call) &&
    ts.isPropertyAccessExpression(call.expression) &&
    call.expression.name.text === "assign"
  ) {
    const wrapped = call.arguments[0];
    if (wrapped === undefined) return undefined;
    call = wrapped;
  }
  if (!ts.isCallExpression(call)) return undefined;
  const options = call.arguments[0];
  if (options === undefined || !ts.isObjectLiteralExpression(options)) return undefined;
  const args = options.properties.find(
    (property): property is ts.PropertyAssignment =>
      ts.isPropertyAssignment(property) && key(property.name) === "args",
  );
  if (args === undefined || !ts.isObjectLiteralExpression(args.initializer)) return undefined;
  const declared = new Map<string, boolean>();
  for (const property of args.initializer.properties) {
    if (!ts.isPropertyAssignment(property)) return undefined;
    const validator = property.initializer;
    const optional =
      ts.isCallExpression(validator) &&
      ts.isPropertyAccessExpression(validator.expression) &&
      validator.expression.name.text === "optional";
    declared.set(key(property.name), !optional);
  }
  return declared;
}

/** An object literal is a namespace when every member is a property and at least one registers. */
function namespaceLiteral(node: ts.Expression): Namespace | undefined {
  if (!ts.isObjectLiteralExpression(node)) return undefined;
  const namespace = new Map<string, Arguments | undefined>();
  let registers = false;
  for (const property of node.properties) {
    if (!ts.isPropertyAssignment(property)) return undefined;
    const args = argumentValidator(property.initializer);
    if (args !== undefined) registers = true;
    namespace.set(key(property.name), args);
  }
  return registers ? namespace : undefined;
}

/** Module-scope `const` initializers, so an identifier can be followed to what it holds. */
function constants(source: ts.SourceFile): ReadonlyMap<string, ts.Expression> {
  const found = new Map<string, ts.Expression>();
  for (const statement of source.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    for (const declared of statement.declarationList.declarations) {
      if (ts.isIdentifier(declared.name) && declared.initializer !== undefined)
        found.set(declared.name.text, declared.initializer);
    }
  }
  return found;
}

/**
 * Every namespace a file names, whether it wrote it as a `const` or imported the Convex module
 * whole. These are what a module binding's identifier can point at.
 */
function namedNamespaces(source: ts.SourceFile): ReadonlyMap<string, Namespace> {
  const found = new Map<string, Namespace>();
  for (const [name, initializer] of constants(source)) {
    const namespace = namespaceLiteral(initializer);
    if (namespace !== undefined) found.set(name, namespace);
  }
  for (const [name, file] of convexImports(source)) {
    const exported = moduleExports(file);
    if (exported.size > 0) found.set(name, exported);
  }
  return found;
}

/**
 * The module names a file binds to a namespace, mapped to every namespace bound under each. A name
 * maps to `undefined` when the bound expression is not statically a namespace — a parameter, say —
 * which the caller resolves against the file's own namespaces when the file binds one name only.
 */
function moduleBindings(
  source: ts.SourceFile,
): ReadonlyMap<string, ReadonlySet<Namespace | undefined>> {
  const named = namedNamespaces(source);
  const held = constants(source);
  const bound = new Map<string, Set<Namespace | undefined>>();
  const bind = (name: string, namespace: Namespace | undefined): void => {
    const set = bound.get(name) ?? new Set<Namespace | undefined>();
    set.add(namespace);
    bound.set(name, set);
  };
  const namespaceAt = (node: ts.Expression): Namespace | undefined =>
    ts.isIdentifier(node) ? named.get(node.text) : namespaceLiteral(node);
  const map = (node: ts.Expression): void => {
    const literal = ts.isIdentifier(node) ? held.get(node.text) : node;
    if (literal === undefined || !ts.isObjectLiteralExpression(literal)) return;
    for (const property of literal.properties) {
      if (ts.isShorthandPropertyAssignment(property))
        bind(property.name.text, named.get(property.name.text));
      else if (ts.isPropertyAssignment(property))
        bind(key(property.name), namespaceAt(property.initializer));
    }
  };
  const visit = (node: ts.Node): void => {
    // The runtime takes its module tree as `modules: { <module>: <namespace> }`, and the runner
    // takes the same tree as its first positional argument.
    if (ts.isPropertyAssignment(node) && key(node.name) === "modules") map(node.initializer);
    if (ts.isShorthandPropertyAssignment(node) && node.name.text === "modules") map(node.name);
    if (ts.isCallExpression(node)) {
      const first = node.arguments[0];
      if (first !== undefined && ts.isObjectLiteralExpression(first)) {
        for (const property of first.properties) {
          if (!ts.isPropertyAssignment(property)) continue;
          const namespace = namespaceLiteral(property.initializer);
          if (namespace !== undefined) bind(key(property.name), namespace);
        }
      }
    }
    node.forEachChild(visit);
  };
  visit(source);
  return bound;
}

/** The registrations one Convex module file exports, following `export *` to the module it names. */
function moduleExports(file: string, seen = new Set<string>()): Namespace {
  const exported = new Map<string, Arguments | undefined>();
  if (!existsSync(file) || seen.has(file)) return exported;
  seen.add(file);
  for (const statement of parse(file).statements) {
    if (
      ts.isExportDeclaration(statement) &&
      statement.exportClause === undefined &&
      statement.moduleSpecifier !== undefined &&
      ts.isStringLiteral(statement.moduleSpecifier)
    ) {
      const target = `${resolve(dirname(file), statement.moduleSpecifier.text)}.ts`;
      for (const [name, args] of moduleExports(target, seen)) exported.set(name, args);
    }
    if (
      !ts.isVariableStatement(statement) ||
      statement.modifiers?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword) !==
        true
    )
      continue;
    for (const declared of statement.declarationList.declarations) {
      if (!ts.isIdentifier(declared.name) || declared.initializer === undefined) continue;
      const args = argumentValidator(declared.initializer);
      if (args !== undefined) exported.set(declared.name.text, args);
    }
  }
  return exported;
}

/**
 * The Convex module directory each Vite project mounts, paired with the directories of test files
 * that project runs. A project that mounts a `convexDir` fixes the module namespace for every file
 * in its own tree, which is why this is read out of the project definitions rather than assumed.
 */
function laneRoots(): Array<{ prefixes: string[]; dir: string }> {
  const directories = new Map<string, string>();
  for (const statement of parse(join(testsRoot, "bench/harness/paths.ts")).statements) {
    if (!ts.isVariableStatement(statement)) continue;
    for (const declared of statement.declarationList.declarations) {
      if (!ts.isIdentifier(declared.name) || declared.initializer === undefined) continue;
      const url = /new URL\("\.\/([^"]+)"/.exec(text(declared.initializer));
      if (url !== null) directories.set(declared.name.text, join(packageRoot, url[1]!));
    }
  }
  const roots: Array<{ prefixes: string[]; dir: string }> = [];
  for (const entry of readdirSync(join(packageRoot, "vite"))) {
    if (!entry.endsWith(".ts")) continue;
    let dir: string | undefined;
    let include: string[] = [];
    const visit = (node: ts.Node): void => {
      if (ts.isPropertyAssignment(node) && ts.isIdentifier(node.initializer))
        if (key(node.name) === "convexDir") dir = directories.get(node.initializer.text);
      if (
        ts.isPropertyAssignment(node) &&
        key(node.name) === "include" &&
        ts.isArrayLiteralExpression(node.initializer) &&
        include.length === 0
      ) {
        include = node.initializer.elements
          .filter(ts.isStringLiteral)
          .map((element) => element.text)
          .filter((pattern) => pattern.startsWith("tests/"));
      }
      node.forEachChild(visit);
    };
    visit(parse(join(packageRoot, "vite", entry)));
    if (dir !== undefined && include.length > 0) {
      const prefixes = [...new Set(include.map((one) => one.slice(0, one.lastIndexOf("/") + 1)))];
      roots.push({ dir, prefixes });
    }
  }
  return roots;
}

const LANES = laneRoots();

/** Namespace imports of a Convex module, keyed by the local name the reference would spell. */
function convexImports(source: ts.SourceFile): ReadonlyMap<string, string> {
  const imported = new Map<string, string>();
  for (const statement of source.statements) {
    if (!ts.isImportDeclaration(statement) || !ts.isStringLiteral(statement.moduleSpecifier))
      continue;
    const specifier = statement.moduleSpecifier.text;
    if (!specifier.includes("/convex/")) continue;
    const bindings = statement.importClause?.namedBindings;
    if (bindings === undefined || !ts.isNamespaceImport(bindings)) continue;
    imported.set(bindings.name.text, `${resolve(dirname(source.fileName), specifier)}.ts`);
  }
  return imported;
}

/** The argument names a reference's second type argument claims, and whether each is required. */
function assertedArguments(node: ts.TypeNode): Arguments | undefined {
  // `Record<string, never>` is how a reference spells "this function takes no arguments".
  if (ts.isTypeReferenceNode(node) && text(node).replace(/\s+/g, "") === "Record<string,never>")
    return new Map();
  if (!ts.isTypeLiteralNode(node)) return undefined;
  const asserted = new Map<string, boolean>();
  for (const member of node.members) {
    if (!ts.isPropertySignature(member)) return undefined;
    asserted.set(key(member.name), member.questionToken === undefined);
  }
  return asserted;
}

interface Reference {
  readonly site: string;
  readonly target: string;
  readonly asserted?: Arguments;
  readonly declared: readonly Arguments[];
  readonly skipped?: string;
}

function authoredFiles(dir: string, found: string[] = []): string[] {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) {
      // A Convex module directory holds the declarations, never a reference to one.
      if (entry !== "convex" && entry !== "node_modules") authoredFiles(path, found);
    } else if (entry.endsWith(".ts")) found.push(path);
  }
  return found;
}

/** Every `makeFunctionReference` under `tests/`, each either checkable or skipped with a reason. */
function references(): Reference[] {
  const found: Reference[] = [];
  for (const file of authoredFiles(testsRoot)) {
    const source = parse(file);
    const lane = LANES.find((root) =>
      root.prefixes.some((prefix) => relative(packageRoot, file).startsWith(prefix)),
    );
    const bindings = moduleBindings(source);
    const named = namedNamespaces(source);
    const site = relative(testsRoot, file);
    const visit = (node: ts.Node): void => {
      node.forEachChild(visit);
      if (
        !ts.isCallExpression(node) ||
        !ts.isIdentifier(node.expression) ||
        node.expression.text !== "makeFunctionReference"
      )
        return;
      const target = node.arguments[0];
      if (target === undefined || !ts.isStringLiteral(target)) {
        found.push({
          declared: [],
          site,
          skipped: "the target is not a string literal",
          target: "",
        });
        return;
      }
      const [module, exported] = target.text.split(":");
      if (module === undefined || exported === undefined) {
        found.push({
          declared: [],
          site,
          skipped: "the target names no export",
          target: target.text,
        });
        return;
      }
      const skip = (why: string): void => {
        found.push({ declared: [], site, skipped: why, target: target.text });
      };

      const candidates: Namespace[] = [];
      const bound = bindings.get(module);
      if (bound !== undefined) {
        for (const namespace of bound) {
          if (namespace !== undefined) candidates.push(namespace);
          // A namespace passed in as a parameter is only placeable when the file binds one module
          // name, because then every namespace it names is a namespace for that one name.
          else if (bindings.size === 1) candidates.push(...named.values());
        }
      } else if (named.has(module)) {
        candidates.push(named.get(module)!);
      } else if (lane !== undefined) {
        candidates.push(moduleExports(join(lane.dir, `${module}.ts`)));
      }

      const declaring = candidates.filter((namespace) => namespace.has(exported));
      if (declaring.length === 0) {
        skip("no module namespace this file declares, mounts, or imports");
        return;
      }
      if (declaring.some((namespace) => namespace.get(exported) === undefined)) {
        skip("the declaration spells its args through something other than an object literal");
        return;
      }
      const claim = node.typeArguments?.[1];
      if (claim === undefined) {
        skip("the reference asserts no argument type");
        return;
      }
      const asserted = assertedArguments(claim);
      if (asserted === undefined) {
        skip("the asserted argument type is not an object literal");
        return;
      }
      found.push({
        asserted,
        declared: declaring.map((namespace) => namespace.get(exported)!),
        site,
        target: target.text,
      });
    };
    visit(source);
  }
  return found;
}

const REFERENCES = references();
const CHECKED = REFERENCES.filter((reference) => reference.skipped === undefined);
const SKIPPED = REFERENCES.filter((reference) => reference.skipped !== undefined);

/** One line per distinct skipped reference, so the pin survives a line moving. */
const skippedReasons = [
  ...new Set(
    SKIPPED.map((reference) =>
      [reference.site, reference.target, "—", reference.skipped!].filter(Boolean).join(" "),
    ),
  ),
].sort();

/**
 * Every reference this file cannot place, and why. Forty of eighty-four, in three groups.
 *
 * @remarks
 * Seven are built from a generated `api` object rather than a string, so the call carries no target
 * to read. Twenty-two name a module this file cannot place: thirteen live on the hosted application
 * deployment, a benchmark deployment, or the deployed remote fixture, none of which is a Convex
 * module directory a Vite project mounts — and two of those thirteen, `measure:materializeCost` and
 * `measure:cursorRead`, name a module that exists nowhere in the tree at all; three are synthetic
 * names a server test uses to probe refusal paths; and six are handed to a stand-in runner that
 * never resolves them, which is the whole of `tests/unit` and is by design there. Eleven resolve to
 * a real declaration but assert no argument type, so they claim nothing this rule can refuse — they
 * are `any` at the call site, and that is a separate gap this file does not close.
 */
const EXCLUDED = [
  "bench/harness/causal.ts benchmark:status — no module namespace this file declares, mounts, or imports",
  "bench/harness/compaction.ts measure:cursorRead — no module namespace this file declares, mounts, or imports",
  "bench/harness/compaction.ts measure:materializeCost — no module namespace this file declares, mounts, or imports",
  "bench/harness/metal.ts rev:get — no module namespace this file declares, mounts, or imports",
  "bench/harness/paths.ts documents:read — no module namespace this file declares, mounts, or imports",
  "bench/harness/paths.ts documents:write — no module namespace this file declares, mounts, or imports",
  "bench/harness/remote.ts documents:del — no module namespace this file declares, mounts, or imports",
  "bench/harness/remote.ts documents:write — no module namespace this file declares, mounts, or imports",
  "bench/runtime.bench.ts — the target is not a string literal",
  "bench/scale.ts — the target is not a string literal",
  "browser/harness/commands.ts documents:del — the reference asserts no argument type",
  "browser/harness/commands.ts documents:write — the reference asserts no argument type",
  "browser/harness/commands.ts rev:list — the reference asserts no argument type",
  "browser/harness/page.ts documents:del — the reference asserts no argument type",
  "browser/harness/page.ts documents:read — the reference asserts no argument type",
  "browser/harness/page.ts documents:summaries — the reference asserts no argument type",
  "browser/harness/page.ts documents:write — the reference asserts no argument type",
  "browser/runtime.ts hosted:echo — no module namespace this file declares, mounts, or imports",
  "remote/production.ts auth:read — no module namespace this file declares, mounts, or imports",
  "remote/remote.ts mutation:settlement — no module namespace this file declares, mounts, or imports",
  "runtime/client.ts messages:send — the reference asserts no argument type",
  "server/surface.ts documents:child — no module namespace this file declares, mounts, or imports",
  "server/surface.ts remote:forged — no module namespace this file declares, mounts, or imports",
  "testkit/remote.ts contract:read — no module namespace this file declares, mounts, or imports",
  "unit/auth.ts auth:read — no module namespace this file declares, mounts, or imports",
  "unit/client.ts preferences:save — no module namespace this file declares, mounts, or imports",
  "unit/doc.ts documents:body — no module namespace this file declares, mounts, or imports",
  "unit/doc.ts documents:bodyApply — no module namespace this file declares, mounts, or imports",
  "unit/repair.ts documents:body — no module namespace this file declares, mounts, or imports",
  "unit/repair.ts documents:bodyApply — no module namespace this file declares, mounts, or imports",
];

describe("the reference corpus was read", () => {
  test("every makeFunctionReference under tests is either checked or excluded by name", () => {
    expect(REFERENCES.length).toBeGreaterThanOrEqual(84);
    expect(CHECKED.length + SKIPPED.length).toBe(REFERENCES.length);
    expect(skippedReasons).toEqual(EXCLUDED);
    // A resolver that quietly stops resolving would move references into the excluded set, where
    // the pin above catches it; this floor catches the same collapse in one number.
    expect(CHECKED.length).toBeGreaterThanOrEqual(44);
  });

  test("the lane that carried the defect is inside the checked set", () => {
    const browser = CHECKED.filter((reference) => reference.site === "browser/runtime.ts");
    expect(browser.map((reference) => reference.target)).toEqual(
      expect.arrayContaining(["documents:write", "documents:read", "documents:del"]),
    );
    const write = browser.find((reference) => reference.target === "documents:write");
    expect([...(write?.declared[0]?.keys() ?? [])]).toEqual(
      expect.arrayContaining(["id", "slug", "title", "updatedAt", "splices"]),
    );
  });
});

describe("an asserted argument type admits no call its validator rejects", () => {
  test("law:fake-parity — no reference asserts an argument the validator does not declare", () => {
    const undeclared = CHECKED.flatMap((reference) =>
      reference.declared.flatMap((declared) =>
        [...reference.asserted!.keys()]
          .filter((name) => !declared.has(name))
          .map((name) => `${reference.site} ${reference.target} asserts ${name}`),
      ),
    );
    expect([...new Set(undeclared)].sort()).toEqual([]);
  });

  test("law:fake-parity — every argument a validator requires is asserted as required", () => {
    const missing = CHECKED.flatMap((reference) =>
      reference.declared.flatMap((declared) =>
        [...declared]
          .filter(([name, required]) => required && reference.asserted!.get(name) !== true)
          .map(([name]) => `${reference.site} ${reference.target} omits ${name}`),
      ),
    );
    expect([...new Set(missing)].sort()).toEqual([]);
  });
});
