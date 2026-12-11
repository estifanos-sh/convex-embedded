import {
  makeFunctionReference,
  type FunctionMetadata,
  type FunctionReference,
  type FunctionVisibility,
} from "convex/server";

import { WIRE_SURFACE } from "../contract/generated";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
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
  /** {@link Runs} */
  static readonly RUN = "embeddedRun";
  /** {@link Refused} */
  static readonly REFUSED = "embeddedRefused";
  /** {@link Rekeyed} */
  static readonly REKEY = "embeddedRekey";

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

  /** The visibility Convex registered `value` with. */
  static visibility(this: void, value: unknown): FunctionVisibility {
    return typeof value === "function" || (typeof value === "object" && value !== null)
      ? "isPublic" in value && value.isPublic === true
        ? "public"
        : "internal"
      : "internal";
  }
}
