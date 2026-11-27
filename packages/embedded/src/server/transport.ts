import {
  makeFunctionReference,
  type FunctionMetadata,
  type FunctionReference,
  type FunctionVisibility,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";

import { WIRE_SURFACE } from "../contract/generated";
import { EmbeddedDefinitionError } from "../lib/error";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type {
  Transport as ReplayTransport,
  Runs,
} from "../../../../docs/spec/mutations/replay.yaml";

/**
 * Where a replicated function's transport lives ({@link TransportLaw}, {@link ReplayTransport}):
 * the internal function the bundler generates for it, which runs the same handler and answers what
 * the device's protocol needs beside its result. A query's carries a page's run and a nested query
 * inside one; a mutation's carries a device's record and a nested call inside another replicated
 * mutation's run. So the application's own function registers exactly the arguments and return
 * value it declared.
 */
export class Transport {
  /**
   * The directory, under the application's generated `_embedded` builders, holding one generated
   * module a module of replicated functions: `_embedded/transport/<module>` exports the transport
   * of each under its name, so a reference reads `internal._embedded.transport.<module>.<name>`.
   */
  static readonly MODULE = WIRE_SURFACE.transport;
  /** The property of a deployment's replicated function holding its transport's registration. */
  static readonly KEY = "__embeddedTransport";
  /** The argument a transport takes beside the function's own; reserved from applications. */
  static readonly FIELD = "embeddedTransport";
  static readonly REPLAY = "__embeddedReplay";
  /** {@link Runs} */
  static readonly RUN = "embeddedRun";

  /** Read once as the module loads: `process.env` is a host call in Convex's isolate. */
  static readonly BENCH_WHY = Transport.flag("EMBEDDED_BENCH_WHY");

  static why(this: void, ...parts: readonly (string | number)[]): void {
    if (Transport.BENCH_WHY) console.log("embedded-bench-why", ...parts);
  }

  static flag(this: void, name: string): boolean {
    const host: unknown = Reflect.get(globalThis, "process");
    const env: unknown =
      typeof host === "object" && host !== null ? Reflect.get(host, "env") : undefined;
    return typeof env === "object" && env !== null && Reflect.get(env, name) === "1";
  }

  /** The transport of the replicated function `name` (`module:export`, or a bare module's default). */
  static reference<Kind extends "query" | "mutation">(
    this: void,
    name: string,
  ): FunctionReference<Kind> {
    const at = name.indexOf(":");
    const target = at < 0 ? `${name}:default` : name;
    return makeFunctionReference<Kind>(`${Transport.MODULE}/${target}`);
  }

  static module(this: void, name: string): string {
    const at = name.indexOf(":");
    return at < 0 ? name : name.slice(0, at);
  }

  static run(this: void, module: string): FunctionReference<"mutation"> {
    return makeFunctionReference<"mutation">(`${Transport.MODULE}/${module}:${Transport.RUN}`);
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
    name?: string,
  ): Ctx {
    const { meta } = ctx;
    const getFunctionMetadata = async (): Promise<FunctionMetadata> => {
      const transport = await meta.getFunctionMetadata();
      return { ...transport, name: name ?? Transport.target(transport.name), visibility };
    };
    return { ...ctx, meta: { ...meta, getFunctionMetadata } };
  }

  /** What a registered function or transport declares itself: a query, a mutation, or neither. */
  private static kind(this: void, value: unknown): "query" | "mutation" | undefined {
    if (typeof value !== "function" && (typeof value !== "object" || value === null))
      return undefined;
    if ("isQuery" in value && value.isQuery === true) return "query";
    if ("isMutation" in value && value.isMutation === true) return "mutation";
    return undefined;
  }

  /**
   * The transport of each of `names`, the replicated functions of `module` (`app`) its generated
   * transport module exports. Convex evaluates that module as it analyzes a deploy, so a module
   * the bundler generated from another version of `app`, where `names` are not exactly the
   * exports carrying a transport, refuses the deploy there, naming the functions, instead of
   * leaving a replicated function no device's record or page reaches. A transport counts only
   * when it is of its function's kind, which is what the returned type names it by.
   *
   * @throws `EMBEDDED_DEFINITION` when `names` are not `app`'s replicated functions.
   */
  static of<
    App extends Readonly<Record<string, unknown>>,
    const Names extends readonly (keyof App & string)[],
  >(
    this: void,
    app: App,
    module: string,
    names: Names,
  ): { readonly [Name in Names[number]]: Carried<App[Name]> };
  static of(
    this: void,
    app: Readonly<Record<string, unknown>>,
    module: string,
    names: readonly string[],
  ): Readonly<Record<string, unknown>> {
    const generated = new Set(names);
    const carried = new Map(
      Object.entries(app).flatMap(([name, value]) => {
        const transport =
          (typeof value === "function" || (typeof value === "object" && value !== null)) &&
          Transport.KEY in value
            ? value[Transport.KEY]
            : undefined;
        return transport !== undefined && Transport.kind(transport) === Transport.kind(value)
          ? [[name, transport]]
          : [];
      }),
    );
    const stale = [...new Set([...carried.keys(), ...names])].filter(
      (name) => carried.has(name) !== generated.has(name),
    );
    if (stale.length > 0)
      throw new EmbeddedDefinitionError(
        `${Transport.MODULE}/${module} was generated for another version of ${module} (${stale.map((name) => `${module}:${name}`).join(", ")}): run the Convex Embedded bundler (\`vite build\`, or the Metro or unplugin build) before deploying.`,
      );
    return Object.fromEntries(carried);
  }
}

/**
 * A replicated function's transport as its generated module types it, so Convex's generated api
 * names it an internal function of the function's own kind.
 */
type Carried<Function> = Function extends { isQuery: true }
  ? RegisteredQuery<"internal", Record<string, unknown>, unknown>
  : Function extends { isMutation: true }
    ? RegisteredMutation<"internal", Record<string, unknown>, unknown>
    : never;
