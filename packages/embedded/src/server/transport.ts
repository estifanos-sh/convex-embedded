import {
  makeFunctionReference,
  type FunctionMetadata,
  type FunctionReference,
  type FunctionVisibility,
} from "convex/server";

import { WIRE_SURFACE } from "../contract/generated";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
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
  /** {@link TransportLaw} */
  static readonly ARGS = WIRE_SURFACE.read.args;
  /** {@link TransportLaw} */
  static readonly READS = WIRE_SURFACE.read.module;
  /** {@link TransportLaw} */
  static readonly READ = WIRE_SURFACE.read.argument;
  /** {@link Runs} */
  static readonly RUN = WIRE_SURFACE.run;
  /** {@link Rekeyed} */
  static readonly REKEY = "embeddedRekey";

  constructor(readonly name: string) {}

  static why(this: void, ...parts: readonly (string | number)[]): void {
    if (Transport.flag("EMBEDDED_BENCH_WHY")) console.log("embedded-bench-why", ...parts);
  }

  static flag(this: void, name: string): boolean {
    const host: unknown = Reflect.get(globalThis, "process");
    const env: unknown =
      typeof host === "object" && host !== null ? Reflect.get(host, "env") : undefined;
    return typeof env === "object" && env !== null && Reflect.get(env, name) === "1";
  }

  reference<Kind extends "query" | "mutation">(): FunctionReference<Kind> {
    return makeFunctionReference<Kind>(`${Transport.MODULE}/${this.spelled}`);
  }

  /** `name` as Convex's function metadata spells it: a bare module's default is `module:default`. */
  get spelled(): string {
    return this.name.includes(":") ? this.name : `${this.name}:default`;
  }

  get module(): string {
    const at = this.name.indexOf(":");
    return at < 0 ? this.name : this.name.slice(0, at);
  }

  get run(): FunctionReference<"mutation"> {
    return makeFunctionReference<"mutation">(`${Transport.MODULE}/${this.module}:${Transport.RUN}`);
  }

  get target(): string {
    return this.name.slice(Transport.MODULE.length + 1);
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
      return { ...transport, name: name ?? new Transport(transport.name).target, visibility };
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
