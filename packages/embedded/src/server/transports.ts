import {
  internalMutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import { steppedValidator, stepValidator } from "./batch";
import { Crossed } from "./crossed";
import { Mutation } from "./mutation";
import { Queried } from "./queried";
import { QueryRun } from "./query";
import { Replays } from "./replays";
import { Runs } from "./runs";
import { Transport } from "./transport";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type {
  Transport as ReplayTransport,
  Stale,
} from "../../../../docs/spec/mutations/replay.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

type Carried<Function> = Function extends { isQuery: true }
  ? RegisteredQuery<"internal", Record<string, unknown>, unknown>
  : Function extends { isMutation: true }
    ? RegisteredMutation<"internal", Record<string, unknown>, unknown>
    : never;

/** {@link TransportLaw}, {@link ReplayTransport} */
export class Transports<App extends Readonly<Record<string, unknown>>> {
  constructor(
    private readonly app: App,
    private readonly module: string,
  ) {}

  /** {@link Stale} */
  register<const Names extends readonly (keyof App & string)[]>(
    names: Names,
  ): { readonly [Name in Names[number]]: Carried<App[Name]> };
  register(names: readonly string[]): Readonly<Record<string, unknown>> {
    const generated = new Set(names);
    const carried = new Map(
      Object.entries(this.app).flatMap(([name, value]) => {
        const transport = Transports.#registered(value);
        return transport === undefined ? [] : [[name, transport]];
      }),
    );
    const stale = [...new Set([...carried.keys(), ...names])].filter(
      (name) => carried.has(name) !== generated.has(name),
    );
    if (stale.length > 0)
      throw new EmbeddedDefinitionError(
        `${Transport.MODULE}/${this.module} was generated for another version of ${this.module} (${stale.map((name) => `${this.module}:${name}`).join(", ")}): run the Convex Embedded bundler (\`vite build\`, or the Metro or unplugin build) before deploying.`,
      );
    return Object.fromEntries(carried);
  }

  /** {@link ReplayTransport} */
  runs(): RegisteredMutation<"internal", Record<string, unknown>, unknown> {
    if (Object.hasOwn(this.app, Transport.RUN))
      throw new EmbeddedDefinitionError(`${this.module}:${Transport.RUN} is reserved.`);
    const replaying = new Map(
      Object.entries(this.app).flatMap(([name, value]) => {
        const held =
          (typeof value === "function" || (typeof value === "object" && value !== null)) &&
          Transport.KEY in value
            ? value[Transport.KEY]
            : undefined;
        return held instanceof Mutation && Transport.visibility(value) === "public"
          ? [
              [
                name === "default" ? this.module : `${this.module}:${name}`,
                new Replays(held, true),
              ] as const,
            ]
          : [];
      }),
    );
    return internalMutationGeneric({
      get args() {
        return { [Transport.FIELD]: v.any() };
      },
      handler: async (ctx: Ctx, { [Transport.FIELD]: step }: Record<string, unknown>) =>
        Crossed.encode(
          steppedValidator(),
          await new Runs(ctx, replaying).run(Crossed.decode(stepValidator(), step)),
        ),
    });
  }

  static #registered(
    this: void,
    value: unknown,
  ):
    | RegisteredQuery<"internal", Record<string, unknown>, unknown>
    | RegisteredMutation<"internal", Record<string, unknown>, unknown>
    | undefined {
    if (typeof value !== "function" && (typeof value !== "object" || value === null))
      return undefined;
    const held = Transport.KEY in value ? value[Transport.KEY] : undefined;
    const visibility = Transport.visibility(value);
    if (held instanceof QueryRun && "isQuery" in value && value.isQuery === true)
      return new Queried(held, visibility).registered();
    if (held instanceof Mutation && "isMutation" in value && value.isMutation === true)
      return new Replays(held, visibility === "public").registered();
    return undefined;
  }
}
