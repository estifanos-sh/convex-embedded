// Prints the declarations reachable from the roots' exports, file by file, as JSON. tsc emits a
// declaration file for every module a root imports, even one only its bodies use; a boundary is
// what its exported declarations name, transitively, and nothing else.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

import { parseSync } from "vite-plus";

interface Node {
  type: string;
  start: number;
  end: number;
  [key: string]: unknown;
}

interface Binding {
  source: string;
  imported: string;
}

interface Module {
  text: string;
  body: Node[];
  locals: Map<string, number[]>;
  imports: Map<string, Binding>;
  exports: Map<string, { statement: number; local?: string; binding?: Binding }>;
  stars: Array<{ statement: number; source: string }>;
  // `declare module "…"` and `declare global` blocks, which merge into declarations elsewhere.
  augmentations: Array<{ statement: number; source: string | undefined }>;
}

const [directory, ...roots] = process.argv.slice(2);

const node = (value: unknown): value is Node =>
  typeof value === "object" && value !== null && "type" in value && "start" in value;

const name = (value: unknown): string | undefined => {
  if (!node(value)) return undefined;
  if (typeof value.name === "string") return value.name;
  if (typeof value.value === "string") return value.value;
  return undefined;
};

const bound = (pattern: unknown): string[] => {
  if (!node(pattern)) return [];
  if (pattern.type === "ObjectPattern" && Array.isArray(pattern.properties)) {
    return pattern.properties.flatMap((item: unknown) =>
      node(item) ? bound(item.type === "RestElement" ? item.argument : item.value) : [],
    );
  }
  if (pattern.type === "ArrayPattern" && Array.isArray(pattern.elements)) {
    return pattern.elements.flatMap(bound);
  }
  if (pattern.type === "AssignmentPattern") return bound(pattern.left);
  const id = name(pattern);
  return id === undefined ? [] : [id];
};

const declared = (declaration: unknown): string[] => {
  if (!node(declaration)) return [];
  if (declaration.type === "VariableDeclaration" && Array.isArray(declaration.declarations)) {
    return declaration.declarations.flatMap((item: unknown) => (node(item) ? bound(item.id) : []));
  }
  const id = name(declaration.id);
  return id === undefined ? [] : [id];
};

const files = (root: string): string[] =>
  readdirSync(root, { recursive: true, encoding: "utf8" })
    .filter((path) => path.endsWith(".d.ts"))
    .map((path) => resolve(root, path));

const target = (from: string, source: string): string | undefined => {
  if (!source.startsWith(".")) return undefined;
  const base = resolve(dirname(from), source).replace(/\.(m|c)?[jt]sx?$/, "");
  return [`${base}.d.ts`, join(base, "index.d.ts")].find((path) => modules.has(path));
};

const open = (path: string): Module => {
  const text = readFileSync(path, "utf8");
  const { program, errors } = parseSync(path, text, { lang: "dts" });
  if (errors.length > 0) throw new Error(`${path}: ${errors[0].message}`);
  const body = program.body.flatMap((statement: unknown) => (node(statement) ? [statement] : []));
  const module: Module = {
    text,
    body,
    locals: new Map(),
    imports: new Map(),
    exports: new Map(),
    stars: [],
    augmentations: [],
  };
  body.forEach((statement, index) => {
    const source = name(statement.source);
    if (statement.type === "ImportDeclaration" && source !== undefined) {
      for (const specifier of Array.isArray(statement.specifiers) ? statement.specifiers : []) {
        const local = node(specifier) ? name(specifier.local) : undefined;
        if (local === undefined || !node(specifier)) continue;
        const imported =
          specifier.type === "ImportNamespaceSpecifier"
            ? "*"
            : specifier.type === "ImportDefaultSpecifier"
              ? "default"
              : (name(specifier.imported) ?? local);
        module.imports.set(local, { source, imported });
      }
      return;
    }
    if (statement.type === "ExportAllDeclaration" && source !== undefined) {
      const exported = name(statement.exported);
      if (exported === undefined) module.stars.push({ statement: index, source });
      else module.exports.set(exported, { statement: index, binding: { source, imported: "*" } });
      return;
    }
    if (
      statement.type === "TSModuleDeclaration" &&
      node(statement.id) &&
      (statement.id.type === "Literal" || name(statement.id) === "global")
    ) {
      const source = statement.id.type === "Literal" ? name(statement.id) : undefined;
      module.augmentations.push({ statement: index, source });
      return;
    }
    if (statement.type === "ExportDefaultDeclaration" || statement.type === "TSExportAssignment") {
      const declaration =
        statement.type === "ExportDefaultDeclaration"
          ? statement.declaration
          : statement.expression;
      const ids =
        node(declaration) && declaration.type === "Identifier"
          ? [name(declaration)].filter((id) => id !== undefined)
          : declared(declaration);
      if (!(node(declaration) && declaration.type === "Identifier")) {
        for (const id of ids) module.locals.set(id, [...(module.locals.get(id) ?? []), index]);
      }
      const entry = ids.length > 0 ? { statement: index, local: ids[0] } : { statement: index };
      module.exports.set("default", entry);
      if (statement.type === "TSExportAssignment") module.exports.set("=", entry);
      return;
    }
    const declaration =
      statement.type === "ExportNamedDeclaration" ? statement.declaration : statement;
    for (const id of declared(declaration)) {
      module.locals.set(id, [...(module.locals.get(id) ?? []), index]);
      if (declaration !== statement) module.exports.set(id, { statement: index, local: id });
    }
    if (statement.type === "ExportNamedDeclaration" && Array.isArray(statement.specifiers)) {
      for (const specifier of statement.specifiers) {
        const local = node(specifier) ? name(specifier.local) : undefined;
        const exported = node(specifier) ? (name(specifier.exported) ?? local) : undefined;
        if (local === undefined || exported === undefined) continue;
        module.exports.set(exported, {
          statement: index,
          ...(source === undefined ? { local } : { binding: { source, imported: local } }),
        });
      }
    }
  });
  return module;
};

const modules = new Map(files(directory).map((path) => [path, open(path)]));
// A relative augmentation is kept with the module it merges into; an ambient one or a global one
// can merge into any type a boundary names, so it is always kept.
const augmenting = new Map<string, Array<{ path: string; statement: number }>>();
const ambient: Array<{ path: string; statement: number }> = [];
for (const [path, module] of modules) {
  for (const augmentation of module.augmentations) {
    const destination =
      augmentation.source === undefined ? undefined : target(path, augmentation.source);
    if (augmentation.source !== undefined && augmentation.source.startsWith(".")) {
      if (destination === undefined) continue;
      augmenting.set(destination, [
        ...(augmenting.get(destination) ?? []),
        { path, statement: augmentation.statement },
      ]);
    } else {
      ambient.push({ path, statement: augmentation.statement });
    }
  }
}
const kept = new Map<string, Set<number>>();
const bindings = new Map<string, Set<string>>();
const seen = new Set<string>();
const queue: Array<{ path: string; id: string; exported: boolean }> = roots.map((root) => ({
  path: resolve(directory, root.replace(/\.tsx?$/, ".d.ts")),
  id: "*",
  exported: true,
}));

const keep = (path: string, statement: number): void => {
  const set = kept.get(path) ?? new Set();
  if (set.has(statement)) return;
  set.add(statement);
  kept.set(path, set);
  const module = modules.get(path);
  if (module === undefined) return;
  const references = new Set<string>();
  collect(module.body[statement], references, path);
  for (const id of references) queue.push({ path, id, exported: false });
};

// Every name a declaration's types or values mention. A property key or the right of a
// qualified name names no binding; any other identifier is followed, so a name that happens to
// match a declaration only widens the surface.
const collect = (value: unknown, references: Set<string>, path: string): void => {
  if (Array.isArray(value)) {
    for (const item of value) collect(item, references, path);
    return;
  }
  if (!node(value)) {
    if (typeof value === "object" && value !== null) {
      for (const item of Object.values(value)) collect(item, references, path);
    }
    return;
  }
  if (value.type === "Identifier") {
    const id = name(value);
    if (id !== undefined) references.add(id);
    collect(value.typeAnnotation, references, path);
    return;
  }
  if (value.type === "TSQualifiedName" || value.type === "MemberExpression") {
    collect(value.type === "TSQualifiedName" ? value.left : value.object, references, path);
    if (value.computed === true) collect(value.property, references, path);
    return;
  }
  if (value.type === "TSExternalModuleReference") {
    const destination = target(path, name(value.expression) ?? "");
    if (destination !== undefined) queue.push({ path: destination, id: "*", exported: true });
    return;
  }
  if (value.type === "TSImportType") {
    const destination = target(path, name(value.source) ?? "");
    let qualifier = value.qualifier;
    while (node(qualifier) && qualifier.type === "TSQualifiedName") qualifier = qualifier.left;
    const id = name(qualifier);
    if (destination !== undefined) {
      queue.push({ path: destination, id: id ?? "*", exported: true });
    }
    collect(value.typeArguments, references, path);
    return;
  }
  for (const [key, child] of Object.entries(value)) {
    if (key === "type" || key === "start" || key === "end") continue;
    if (key === "key" && value.computed !== true) continue;
    collect(child, references, path);
  }
};

const follow = (path: string, binding: Binding): void => {
  const destination = target(path, binding.source);
  if (destination !== undefined) {
    queue.push({ path: destination, id: binding.imported, exported: true });
  }
};

for (const augmentation of ambient) keep(augmentation.path, augmentation.statement);

while (queue.length > 0) {
  const item = queue.pop();
  if (item === undefined) break;
  const key = `${item.exported ? "export" : "local"}\0${item.path}\0${item.id}`;
  if (seen.has(key)) continue;
  seen.add(key);
  const module = modules.get(item.path);
  if (module === undefined) continue;
  if (item.exported) {
    for (const augmentation of augmenting.get(item.path) ?? []) {
      keep(augmentation.path, augmentation.statement);
    }
    const names = item.id === "*" ? [...module.exports.keys()] : [item.id];
    for (const id of names) {
      const entry = module.exports.get(id);
      if (entry === undefined) continue;
      keep(item.path, entry.statement);
      if (entry.local !== undefined) {
        queue.push({ path: item.path, id: entry.local, exported: false });
      }
      if (entry.binding !== undefined) follow(item.path, entry.binding);
    }
    for (const star of module.stars) {
      if (item.id === "default" || (item.id !== "*" && module.exports.has(item.id))) break;
      keep(item.path, star.statement);
      follow(item.path, { source: star.source, imported: item.id });
    }
    continue;
  }
  const statements = module.locals.get(item.id);
  if (statements !== undefined) {
    for (const statement of statements) keep(item.path, statement);
    continue;
  }
  const binding = module.imports.get(item.id);
  if (binding === undefined) continue;
  const set = bindings.get(item.path) ?? new Set();
  set.add(
    `import { ${binding.imported === item.id ? item.id : `${binding.imported} as ${item.id}`} } from ${JSON.stringify(binding.source)};`,
  );
  bindings.set(item.path, set);
  follow(item.path, binding);
}

const result: Record<string, string> = {};
for (const path of [...new Set([...kept.keys(), ...bindings.keys()])].toSorted()) {
  const module = modules.get(path);
  if (module === undefined) continue;
  const imports = [...(bindings.get(path) ?? [])].toSorted();
  const statements = [...(kept.get(path) ?? [])]
    .toSorted((a, b) => a - b)
    .map((index) => module.text.slice(module.body[index].start, module.body[index].end));
  result[relative(directory, path).split("\\").join("/")] =
    `${[...imports, ...statements].join("\n")}\n`;
}
process.stdout.write(JSON.stringify(result));
