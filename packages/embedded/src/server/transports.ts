import type { RegisteredMutation, RegisteredQuery } from "convex/server";

import { EmbeddedDefinitionError } from "../lib/error";
import { Mutation } from "./mutation";
import { Queried } from "./queried";
import { QueryRun } from "./query";
import { Replays } from "./replays";
import { Transport } from "./transport";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type { Transport as ReplayTransport } from "../../../../docs/spec/mutations/replay.yaml";

/**
 * A replicated function's transport as its generated module types it, so Convex's generated api
 * names it an internal function of the function's own kind.
 */
type Carried<Function> = Function extends { isQuery: true }
  ? RegisteredQuery<"internal", Record<string, unknown>, unknown>
  : Function extends { isMutation: true }
    ? RegisteredMutation<"internal", Record<string, unknown>, unknown>
    : never;

/**
 * The transports ({@link TransportLaw}, {@link ReplayTransport}) of an application module's
 * replicated functions, registered where only the generated transport module reaches them, so an
 * application module never loads what a page's run or a device's record needs beside its own.
 */
export class Transports<App extends Readonly<Record<string, unknown>>> {
  constructor(
    private readonly app: App,
    private readonly module: string,
  ) {}

  /**
   * The transport of each of `names`, the replicated functions of the module its generated
   * transport module exports. Convex evaluates that module as it analyzes a deploy, so a module
   * the bundler generated from another version of the application's, where `names` are not
   * exactly the exports carrying a transport, refuses the deploy there, naming the functions,
   * instead of leaving a replicated function no device's record or page reaches. A transport
   * counts only when it is of its function's kind, which is what the returned type names it by.
   *
   * @throws `EMBEDDED_DEFINITION` when `names` are not the module's replicated functions.
   */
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
