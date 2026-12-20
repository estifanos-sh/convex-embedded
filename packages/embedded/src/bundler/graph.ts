import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { readFile } from "node:fs/promises";

import { Lexical } from "./lexical";
import { Project } from "./project";
import type { Resolver } from "./resolver";
import type { Evaluated, Reached, Spelled } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Bundled } from "../../../../docs/spec/errors/unsupported.yaml";

/** {@link Evaluated} */
export type FunctionPlacement = "replicated" | "remote";

/** {@link Reached} */
export type Placement = FunctionPlacement | "local" | "node";

/** {@link Reached} */
export class ModuleGraph {
  /** {@link Reached} */
  readonly files = new Set<string>();
  /** {@link Spelled} */
  readonly reach = new Map<string, ReadonlyArray<readonly string[]>>();
  private readonly placements = new Map<string, Placement>();
  private readonly sources = new Map<string, Lexical>();

  constructor(
    private readonly project: Project,
    private readonly resolver: Resolver,
  ) {}

  place(file: string, placement: Placement): void {
    this.placements.set(file, placement);
  }

  placement(file: string): Placement | undefined {
    return this.placements.get(file);
  }

  /** {@link Reached} */
  source(file: string): Lexical {
    const source = this.sources.get(file);
    if (source === undefined)
      throw new EmbeddedInvariantError(`Convex source ${file} was never read`);
    return source;
  }

  /** {@link Reached} */
  async read(file: string): Promise<Lexical> {
    const existing = this.sources.get(file);
    if (existing !== undefined) return existing;
    const source = Lexical.decode(await readFile(file, "utf8"), file);
    if (source === undefined)
      throw new EmbeddedDefinitionError(`Convex source ${file} does not parse`);
    this.sources.set(file, source);
    return source;
  }

  /** {@link Reached} {@link Spelled} {@link Bundled} */
  async visit(entry: string): Promise<void> {
    const closure = new Map<string, boolean>();
    await this.walk(entry, entry, closure, true);
    const local = this.placements.get(entry) === "local";
    for (const [file, own] of closure) {
      const source = own && !Project.codegen(file) ? this.source(file) : undefined;
      const refused =
        source === undefined ? [] : [...source.refused, ...(local ? source.mutating : [])];
      if (refused.length > 0)
        throw new EmbeddedDefinitionError(
          `device function ${this.project.relative(entry)} reaches ${this.project.relative(file)}, which uses ${refused.join(", ")} outside a replicated mutation: only the deployment answers a function handle, its audit log or a component but the embedded one and Convex Auth's getSession, so call it from a replicated mutation, which the deployment decides, or from a function the deployment runs`,
        );
    }
    this.reach.set(
      entry,
      [...closure].flatMap(([file, own]) =>
        own && !Project.codegen(file) ? this.source(file).references : [],
      ),
    );
  }

  private async walk(
    file: string,
    entry: string,
    closure: Map<string, boolean>,
    own: boolean,
  ): Promise<void> {
    if (closure.get(file) === true || (closure.has(file) && !own)) return;
    closure.set(file, own);
    this.files.add(file);
    for (const { specifier, type } of (await this.read(file)).imports) {
      if (type || this.project.generated(file, specifier)) continue;
      const builders = this.project.builders(file, specifier);
      if (builders !== undefined) {
        if (builders !== this.project.convexModuleId(entry))
          throw new EmbeddedDefinitionError(
            `device function ${this.project.relative(entry)} imports the generated builders of Convex module ${builders}; ${this.own(entry)}`,
          );
        continue;
      }
      const target = this.resolver.resolve(file, specifier);
      if (target === undefined || target === this.project.generatedPath) continue;
      if (target === this.project.embeddedPath)
        throw new EmbeddedDefinitionError(
          `device function ${this.project.relative(entry)} imports ${this.project.relative(target)}, which builds the deployment's endpoints over every module's functions; ${this.own(entry)}`,
        );
      let placement = this.placements.get(target);
      if (placement === undefined && (await this.read(target)).node) {
        placement = "node";
        this.placements.set(target, placement);
      }
      if (placement === "remote" || placement === "node") {
        throw new EmbeddedDefinitionError(
          `device function ${this.project.relative(entry)} imports ${
            placement === "node" ? "a Node-only" : "a remote"
          } module: ${target}`,
        );
      }
      await this.walk(target, entry, closure, own && !this.resolver.linked(file, specifier));
    }
  }

  /** {@link Spelled} */
  private own(entry: string): string {
    const moduleId = this.project.convexModuleId(entry);
    return moduleId === undefined
      ? "a device-only module builds with `local` from the generated contract"
      : `a module imports replicated and revisions from its own generated builders, ${this.project.relative(this.project.buildersPath(moduleId))}`;
  }
}
