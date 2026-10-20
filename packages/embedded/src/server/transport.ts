import { makeFunctionReference, type FunctionReference } from "convex/server";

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
}
