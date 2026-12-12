import type { RegisteredMutation, RegisteredQuery } from "convex/server";

import { EmbeddedDefinitionError } from "../lib/error";
import { Mutation } from "./mutation";
import { Queried } from "./queried";
import { QueryRun } from "./query";
import { Replays } from "./replays";
import { Transport } from "./transport";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type {
  Transport as ReplayTransport,
  Stale,
} from "../../../../docs/spec/mutations/replay.yaml";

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
