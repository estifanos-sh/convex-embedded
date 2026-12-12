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
import type { Members } from "../../../../docs/spec/runtime/meta.yaml";

/** {@link TransportLaw}, {@link ReplayTransport} */
export class Transport {
  static readonly MODULE = WIRE_SURFACE.transport;
  static readonly KEY = "__embeddedTransport";
  static readonly FIELD = "embeddedTransport";
  /** {@link Runs} */
  static readonly RUN = "embeddedRun";
  /** {@link Refused} */
  static readonly REFUSED = "embeddedRefused";
  /** {@link Rekeyed} */
  static readonly REKEY = "embeddedRekey";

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

  static target(this: void, name: string): string {
    return name.slice(Transport.MODULE.length + 1);
  }

  /** {@link Members} */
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

  static visibility(this: void, value: unknown): FunctionVisibility {
    return typeof value === "function" || (typeof value === "object" && value !== null)
      ? "isPublic" in value && value.isPublic === true
        ? "public"
        : "internal"
      : "internal";
  }
}
