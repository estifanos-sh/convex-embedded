import { readFile } from "node:fs/promises";
import path from "node:path";

import { parseSync } from "oxc-parser";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Mounted } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Mounted} */
export class Mount {
  private constructor(
    /** {@link Mounted} */
    private readonly from: string,
    readonly name: string,
    /** {@link Mounted} */
    readonly exports: ReadonlySet<string>,
  ) {}

  /** {@link Mounted} */
  static async open(file: string): Promise<Mount> {
    const mount = Mount.decode(await readFile(file, "utf8"), file);
    if (mount === undefined)
      throw new EmbeddedDefinitionError(
        `${file} passes no component as \`component: components.<name>\`, with \`components\` imported from Convex's generated api; each module's generated builders install on the component it names`,
      );
    return mount;
  }

  static decode(source: string, file: string): Mount | undefined {
    const { errors, module, program } = parseSync(file, source);
    if (errors.length > 0) return undefined;
    const imported = new Map<string, string>();
    for (const { entries, moduleRequest } of module.staticImports)
      for (const { importName, isType, localName } of entries)
        if (!isType && importName.name === "components")
          imported.set(
            localName.value,
            moduleRequest.value.startsWith(".")
              ? path.resolve(path.dirname(file), moduleRequest.value)
              : moduleRequest.value,
          );
    let found: Mount | undefined;
    const visit = (node: unknown): void => {
      if (found !== undefined || typeof node !== "object" || node === null) return;
      if (Array.isArray(node)) {
        for (const child of node) visit(child);
        return;
      }
      if (
        Reflect.get(node, "type") === "Property" &&
        name(Reflect.get(node, "key")) === "component"
      ) {
        const value: unknown = Reflect.get(node, "value");
        const object = field(value, "object");
        const from = imported.get(name(object) ?? "");
        const mount = name(field(value, "property"));
        if (
          field(value, "type") === "MemberExpression" &&
          from !== undefined &&
          mount !== undefined
        ) {
          found = new Mount(
            from,
            mount,
            new Set(
              module.staticExports.flatMap(({ entries }) =>
                entries.flatMap(({ exportName }) =>
                  exportName.name === null ? [] : [exportName.name],
                ),
              ),
            ),
          );
          return;
        }
      }
      for (const child of Object.values(node)) visit(child);
    };
    visit(program);
    return found;
  }

  /** {@link Mounted} */
  get reference(): string {
    return /^[$A-Z_a-z][$\w]*$/.test(this.name)
      ? `components.${this.name}`
      : `components[${JSON.stringify(this.name)}]`;
  }

  /** {@link Mounted} */
  specifier(file: string): string {
    if (!path.isAbsolute(this.from)) return this.from;
    const relative = path.relative(path.dirname(file), this.from).split(path.sep).join("/");
    return relative.startsWith(".") ? relative : `./${relative}`;
  }
}

/** {@link Mounted} */
function name(node: unknown): string | undefined {
  const type = field(node, "type");
  const value =
    type === "Identifier"
      ? field(node, "name")
      : type === "Literal"
        ? field(node, "value")
        : undefined;
  return typeof value === "string" ? value : undefined;
}

function field(node: unknown, key: string): unknown {
  return typeof node === "object" && node !== null ? Reflect.get(node, key) : undefined;
}
