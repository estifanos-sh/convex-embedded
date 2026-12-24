import { Rows } from "../lib/rows";
import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { readFile } from "node:fs/promises";

import { EVALUATION, Lexical } from "./lexical";
import { Project } from "./project";
import type { Resolver } from "./resolver";
import type {
  Evaluated,
  Reached,
  Spelled,
  Stateless,
} from "../../../../docs/spec/runtime/bundler.yaml";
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
  async visit(entry: string, runs: readonly string[]): Promise<void> {
    const closure = new Map<string, boolean>();
    await this.walk(entry, entry, closure, true);
    this.refuse(entry, runs, closure);
    this.stateless(entry, closure);
    this.reach.set(
      entry,
      [...closure].flatMap(([file, own]) =>
        own && !Project.codegen(file) ? this.source(file).references : [],
      ),
    );
  }

  /** {@link Bundled} */
  private refuse(entry: string, runs: readonly string[], closure: Map<string, boolean>): void {
    const reached = new Rows<string>();
    const queue: Array<[string, string, string]> = [];
    const enter = (file: string, binding: string, run: string): void => {
      if (reached.has(file, binding)) return;
      reached.set(file, binding, run);
      queue.push([file, binding, run]);
    };
    const exported = (file: string, name: string, run: string, seen: Set<string>): void => {
      if (seen.has(file)) return;
      seen.add(file);
      const { calls, stars } = this.source(file);
      if (name === "*") {
        for (const binding of calls.exported.values()) enter(file, binding, run);
        return;
      }
      const binding = calls.exported.get(name);
      if (binding !== undefined) return enter(file, binding, run);
      for (const specifier of stars) {
        const target = this.imported(file, specifier, closure);
        if (target !== undefined) exported(target, name, run, seen);
      }
    };
    for (const run of runs) exported(entry, run, run, new Set());
    for (const file of closure.keys()) enter(file, EVALUATION, "");
    for (let next = queue.pop(); next !== undefined; next = queue.pop()) {
      const [file, binding, run] = next;
      const { calls } = this.source(file);
      const used = calls.uses.get(binding) ?? [];
      if (used.length > 0 && closure.get(file) === true && !Project.codegen(file))
        throw new EmbeddedDefinitionError(
          `device function ${this.project.relative(entry)}${run === "" ? "" : `:${run}`} reaches ${this.project.relative(file)}, which uses ${used.join(", ")}: only the deployment answers a function handle, its audit log or a component but the embedded one and Convex Auth's getSession, so call it from a replicated mutation, which the deployment decides, or from a function the deployment runs`,
        );
      for (const name of [binding, ...(calls.names.get(binding) ?? [])]) {
        const from = calls.imported.get(name);
        if (from === undefined) {
          if (name !== binding) enter(file, name, run);
          continue;
        }
        const target = this.imported(file, from.specifier, closure);
        if (target !== undefined) exported(target, from.name, run, new Set());
      }
    }
  }

  /** {@link Stateless} */
  private stateless(entry: string, closure: ReadonlyMap<string, boolean>): void {
    if (this.placement(entry) !== "replicated") return;
    for (const [file, own] of closure) {
      const [write] = own && !Project.codegen(file) ? this.source(file).writes : [];
      if (write !== undefined)
        throw new EmbeddedDefinitionError(
          `${this.project.relative(file)}:${write.line} changes \`${write.name}\` from inside a function, and \`${write.name}\` is declared outside every function, where what one person's request leaves can reach another person's: declare \`${write.name}\` inside the function that uses it, or keep what must last in a table`,
        );
    }
  }

  /** {@link Bundled} */
  private imported(
    file: string,
    specifier: string,
    closure: Map<string, boolean>,
  ): string | undefined {
    if (this.project.generated(file, specifier) || this.project.builders(file, specifier))
      return undefined;
    const target = this.resolver.resolve(file, specifier);
    return target !== undefined && closure.has(target) ? target : undefined;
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
