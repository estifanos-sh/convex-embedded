import {
  internalMutationGeneric,
  queryGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v, type Infer } from "convex/values";

import { type HostedIds, validateJson } from "../client/validate";
import { encodeValidator } from "../schema/meta";
import { EmbeddedDefinitionError } from "../lib/error";
import { steppedValidator, stepValidator } from "./batch";
import { Crossed } from "./crossed";
import { Mutation } from "./mutation";
import { Page, readAnsweredValidator, readRequestValidator } from "./page";
import { Queried } from "./queried";
import { Queries } from "./queries";
import { QueryRun } from "./query";
import { Replays } from "./replays";
import { Runs } from "./runs";
import { Transport } from "./transport";
import type { Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type { Arguments } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Transport as ReplayTransport,
  Stale,
} from "../../../../docs/spec/mutations/replay.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

const UNIDENTIFIED: HostedIds = { holds: () => false };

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
    this.#current(Transport.MODULE, carried, generated);
    return Object.fromEntries(carried);
  }

  /** {@link TransportLaw} */
  reads<const Names extends readonly (keyof App & string)[]>(
    names: Names,
  ): {
    readonly [Name in Names[number]]: RegisteredQuery<"public", Record<string, unknown>, unknown>;
  };
  reads(names: readonly string[]): Readonly<Record<string, unknown>> {
    const generated = new Set(names);
    const queries = new Queries({ modules: { [this.module]: this.app } });
    const read = new Map(
      Object.entries(this.app).flatMap(([name, value]) => {
        if (typeof value !== "function" && (typeof value !== "object" || value === null)) return [];
        const held = Transport.KEY in value ? value[Transport.KEY] : undefined;
        if (!(held instanceof QueryRun) || Transport.visibility(value) !== "public") return [];
        const page = new Page(held.installation, queries);
        const spelled = name === "default" ? this.module : `${this.module}:${name}`;
        return [[name, Transports.#read(held, page, spelled)] as const];
      }),
    );
    this.#current(Transport.READS, read, generated);
    return Object.fromEntries(read);
  }

  /** {@link Stale} */
  #current(dir: string, held: ReadonlyMap<string, unknown>, generated: ReadonlySet<string>): void {
    const stale = [...new Set([...held.keys(), ...generated])].filter(
      (name) => held.has(name) !== generated.has(name),
    );
    if (stale.length > 0)
      throw new EmbeddedDefinitionError(
        `${dir}/${this.module} was generated for another version of ${this.module} (${stale.map((name) => `${this.module}:${name}`).join(", ")}): run the Convex Embedded bundler (\`vite build\`, or the Metro or unplugin build) before deploying.`,
      );
  }

  /** {@link TransportLaw} {@link Arguments} */
  static #read(
    this: void,
    run: QueryRun,
    page: Page,
    name: string,
  ): RegisteredQuery<"public", Record<string, unknown>, unknown> {
    return queryGeneric({
      get args() {
        return run.beside(Transport.READ, readRequestValidator());
      },
      get returns() {
        return readAnsweredValidator();
      },
      handler: async (
        ctx,
        {
          [Transport.READ]: request,
          ...authored
        }: Record<string, unknown> & {
          [Transport.READ]: Infer<ReturnType<typeof readRequestValidator>>;
        },
      ) => {
        if (run.args === undefined)
          validateJson(
            request,
            encodeValidator(readRequestValidator()),
            Transport.READ,
            UNIDENTIFIED,
          );
        return await page.serve(ctx, name, authored, request);
      },
    });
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
