import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { readFile } from "node:fs/promises";

import { Lexical } from "./lexical";
import type { Project } from "./project";
import type { Resolver } from "./resolver";

/** Placement at which an application function is available. */
export type FunctionPlacement = "replicated" | "remote";

/** Where a project file runs: a function placement, a device-only module, or Node only. */
export type Placement = FunctionPlacement | "local" | "node";

/**
 * The project sources a device entrypoint reaches: every file it imports, transitively, read
 * once and rejected when it leads to a remote or Node-only module.
 */
export class ModuleGraph {
  /** Every file a visited entrypoint reaches, itself included. */
  readonly files = new Set<string>();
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

  /** Adds every file the device entrypoint `entry` reaches. */
  visit(entry: string): Promise<void> {
    return this.walk(entry, entry);
  }

  private async walk(file: string, entry: string): Promise<void> {
    if (this.files.has(file)) return;
    this.files.add(file);
    for (const { specifier, type } of (await this.read(file)).imports) {
      if (type || this.project.generated(file, specifier)) continue;
      const target = this.resolver.resolve(file, specifier);
      if (target === undefined || target === this.project.generatedPath) continue;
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
      await this.walk(target, entry);
    }
  }
}
