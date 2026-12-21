import { readFile } from "node:fs/promises";
import path from "node:path";

import { parseSync } from "oxc-parser";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Resolver } from "./resolver";
import type { Sandboxed } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Sandboxed} */
const SCHEMA = "@estifanos-sh/convex-embedded/schema";
/** {@link Sandboxed} */
const DEVICE = new Set(["defineEmbeddedSchema", "localTable", "replicatedTable"]);
/** {@link Sandboxed} */
const SCHEMAS = ["schema.ts", "schema.js", "schema.mjs"];

/** {@link Sandboxed} */
export class Installed {
  constructor(private readonly resolver: Resolver) {}

  /** {@link Sandboxed} */
  async refuse(config: string, seen: Set<string> = new Set([config])): Promise<void> {
    const source = await Installed.read(config);
    if (source === undefined) return;
    for (const specifier of Installed.used(source, config)) {
      const installed = this.resolver.file(config, specifier);
      if (installed === undefined || seen.has(installed)) continue;
      seen.add(installed);
      for (const name of SCHEMAS) {
        const schema = path.join(path.dirname(installed), name);
        const text = await Installed.read(schema);
        const declared = text === undefined ? [] : Installed.declared(text, schema);
        if (declared.length > 0)
          throw new EmbeddedDefinitionError(
            `component ${specifier} that ${path.basename(config)} installs declares ${declared.join(", ")} in ${schema}: a row a device holds lives in the application's schema, so a package built for Embedded hands its replicatedTable and localTable set to the application's defineEmbeddedSchema and mounts its functions on the application's replicated builders`,
          );
      }
      await this.refuse(installed, seen);
    }
  }

  private static async read(file: string): Promise<string | undefined> {
    try {
      return await readFile(file, "utf8");
    } catch {
      return undefined;
    }
  }

  /** {@link Sandboxed} */
  private static used(source: string, file: string): string[] {
    const { errors, module, program } = parseSync(file, source);
    if (errors.length > 0) return [];
    const imported = new Map<string, string>();
    for (const { entries, moduleRequest } of module.staticImports)
      for (const { importName, isType, localName } of entries)
        if (!isType && importName.kind === "Default")
          imported.set(localName.value, moduleRequest.value);
    const used: string[] = [];
    const visit = (node: unknown): void => {
      if (Array.isArray(node)) {
        for (const child of node) visit(child);
        return;
      }
      if (typeof node !== "object" || node === null) return;
      const callee: unknown = Reflect.get(node, "callee");
      const args: unknown = Reflect.get(node, "arguments");
      if (
        Reflect.get(node, "type") === "CallExpression" &&
        Reflect.get(Object(callee), "type") === "MemberExpression" &&
        Reflect.get(Object(Reflect.get(Object(callee), "property")), "name") === "use" &&
        Array.isArray(args)
      ) {
        const specifier = imported.get(String(Reflect.get(Object(args[0]), "name")));
        if (specifier !== undefined) used.push(specifier);
      }
      for (const child of Object.values(node)) visit(child);
    };
    visit(program);
    return used;
  }

  /** {@link Sandboxed} */
  private static declared(source: string, file: string): string[] {
    const { errors, module } = parseSync(file, source);
    if (errors.length > 0) return [];
    return module.staticImports.flatMap(({ entries, moduleRequest }) =>
      moduleRequest.value === SCHEMA
        ? entries.flatMap(({ importName, isType }) =>
            !isType && importName.name !== null && DEVICE.has(importName.name)
              ? [importName.name]
              : [],
          )
        : [],
    );
  }
}
