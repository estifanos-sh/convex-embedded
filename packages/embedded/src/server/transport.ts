import {
  makeFunctionReference,
  type FunctionMetadata,
  type FunctionReference,
  type FunctionVisibility,
} from "convex/server";

import { EmbeddedDefinitionError } from "../lib/error";

/**
 * Where a replicated function's transport lives (docs/laws/pages.md, docs/laws/settlement.md): the
 * internal function the bundler generates for it, which runs the same handler and answers what the
 * device's protocol needs beside its result. A query's carries a page's run and a nested query
 * inside one; a mutation's carries a device's record and a nested call inside another replicated
 * mutation's run. So the application's own function registers exactly the arguments and return
 * value it declared.
 */
export class Transport {
  /**
   * The directory, beside the application's schema, holding one generated module a module of
   * replicated functions: `embeddedTransport/<module>` exports the transport of each under its name.
   */
  static readonly MODULE = "embeddedTransport";
  /** The property of a deployment's replicated function holding its transport's registration. */
  static readonly KEY = "__embeddedTransport";
  /** The argument a transport takes beside the function's own; reserved from applications. */
  static readonly FIELD = "embeddedTransport";

  /** The transport of the replicated function `name` (`module:export`, or a bare module's default). */
  static reference<Kind extends "query" | "mutation">(
    this: void,
    name: string,
  ): FunctionReference<Kind> {
    const at = name.indexOf(":");
    const target = at < 0 ? `${name}:default` : name;
    return makeFunctionReference<Kind>(`${Transport.MODULE}/${target}`);
  }

  /** The replicated function the transport named `name` (its function metadata's) runs. */
  static target(this: void, name: string): string {
    return name.slice(Transport.MODULE.length + 1);
  }

  /**
   * `ctx` as the replicated function its transport runs sees it: its `ctx.meta` answers that
   * function's name and visibility, as Convex answers them for the function an application or a
   * device calls, never the internal transport's.
   */
  static ctx<Ctx extends { meta: { getFunctionMetadata(): Promise<FunctionMetadata> } }>(
    this: void,
    ctx: Ctx,
    visibility: FunctionVisibility,
  ): Ctx {
    const { meta } = ctx;
    const getFunctionMetadata = async (): Promise<FunctionMetadata> => {
      const transport = await meta.getFunctionMetadata();
      return { ...transport, name: Transport.target(transport.name), visibility };
    };
    return { ...ctx, meta: { ...meta, getFunctionMetadata } };
  }

  /**
   * Refuses the generated transport module of `module` when the bundler generated it from another
   * version of `app`: each of `names`, and no other export, must be a replicated function carrying
   * its transport. Convex evaluates the module as it analyzes a deploy, so a deploy made before
   * the bundler regenerated the module fails there, naming the functions, instead of leaving a
   * replicated function no device's record or page reaches.
   */
  static complete(
    this: void,
    app: Readonly<Record<string, unknown>>,
    module: string,
    names: readonly string[],
  ): void {
    const generated = new Set(names);
    const stale = [...new Set([...Object.keys(app), ...names])].filter((name) => {
      const value: unknown = app[name];
      const carried =
        (typeof value === "function" || (typeof value === "object" && value !== null)) &&
        Reflect.get(value, Transport.KEY) !== undefined;
      return carried !== generated.has(name);
    });
    if (stale.length > 0)
      throw new EmbeddedDefinitionError(
        `${Transport.MODULE}/${module} was generated for another version of ${module} (${stale.map((name) => `${module}:${name}`).join(", ")}): run the Convex Embedded bundler (\`vite build\`, or the Metro or unplugin build) before deploying.`,
      );
  }
}
