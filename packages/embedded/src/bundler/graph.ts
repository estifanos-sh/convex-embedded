import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { readFile } from "node:fs/promises";

import { Lexical } from "./lexical";
import { Project } from "./project";
import type { Resolver } from "./resolver";

/** Placement at which an application function is available. */
export type FunctionPlacement = "replicated" | "remote";

/** Where a project file runs: a function placement, a device-only module, or Node only. */
export type Placement = FunctionPlacement | "local" | "node";

/**
 * The project sources a device entrypoint reaches: every file it imports, transitively, read
 * once and rejected when it leads to a remote or Node-only module, the deployment's endpoints
 * (`convex/embedded.ts`), or another module's generated builders.
 */
export class ModuleGraph {
  /** Every file a visited entrypoint reaches, itself included. */
  readonly files = new Set<string>();
  /**
   * The function references each visited entrypoint's import closure spells (`Lexical`), by the
   * entrypoint: what its generated builders' manifest places beside its own functions.
   */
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

  /** The already-read source of `file`. */
  source(file: string): Lexical {
    const source = this.sources.get(file);
    if (source === undefined)
      throw new EmbeddedInvariantError(`Convex source ${file} was never read`);
    return source;
  }

  /** The source of `file`, read from disk the first time it is asked for. */
  async read(file: string): Promise<Lexical> {
    const existing = this.sources.get(file);
    if (existing !== undefined) return existing;
    const source = Lexical.decode(await readFile(file, "utf8"), file);
    if (source === undefined)
      throw new EmbeddedDefinitionError(`Convex source ${file} does not parse`);
    this.sources.set(file, source);
    return source;
  }

  /**
   * Adds every file the device entrypoint `entry` reaches, and the function references they spell
   * as its reach: the application's own files'. A package linked into the workspace is walked as a
   * project file but spells no reference to the application's functions, and Convex's own
   * generated files spell none an application wrote.
   */
  async visit(entry: string): Promise<void> {
    const closure = new Map<string, boolean>();
    await this.walk(entry, entry, closure, true);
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

  /** Where the device entrypoint `entry` takes its builders from. */
  private own(entry: string): string {
    const moduleId = this.project.convexModuleId(entry);
    return moduleId === undefined
      ? "a device-only module builds with `local` from the generated contract"
      : `a module imports replicated and revisions from its own generated builders, ${this.project.relative(this.project.buildersPath(moduleId))}`;
  }
}
