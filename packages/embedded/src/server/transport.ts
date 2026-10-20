import { makeFunctionReference, type FunctionReference } from "convex/server";

/**
 * Where a replicated query's transport lives (docs/laws/pages.md): the internal query the bundler
 * generates for it, which runs the same handler and answers what the run read beside its result.
 * A page's run, and a nested query inside one, calls it, so the application's own function
 * registers exactly the arguments and return value it declared.
 */
export class Transport {
  /**
   * The directory, beside the application's schema, holding one generated module a module of
   * replicated queries: `embeddedTransport/<module>` exports the transport of each under its name.
   */
  static readonly MODULE = "embeddedTransport";
  /** The property of a deployment's replicated query holding its transport's registration. */
  static readonly KEY = "__embeddedTransport";

  /** The transport of the replicated query `name` (`module:export`, or a bare module's default). */
  static reference(this: void, name: string): FunctionReference<"query"> {
    const at = name.indexOf(":");
    const target = at < 0 ? `${name}:default` : name;
    return makeFunctionReference<"query">(`${Transport.MODULE}/${target}`);
  }

  /** The replicated query the transport named `name` (its function metadata's) runs. */
  static target(this: void, name: string): string {
    return name.slice(Transport.MODULE.length + 1);
  }
}
