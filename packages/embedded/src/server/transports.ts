import { Loaded } from "../component/loaded";
import {
  internalQueryGeneric,
  queryGeneric,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v } from "convex/values";

import { EmbeddedDefinitionError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Evaluation } from "./evaluation";
import { Meter } from "../component/meter";
import { worded, validateJson } from "../client/validate";
import { Value } from "../client/value";
import { Write } from "./write";
import { Watched } from "./watched";
import { Nest, nestedAnswerCrossing, nestedQueryCrossing } from "./nest";
import { readAnswerValidator, readValidator, type Read as ReadRequest } from "../lib/read";
import { Read } from "./read";
import { QueryRun } from "./query";
import { Transport } from "./transport";
import type { Nested, Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Bounded } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Arguments } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Transport as ReplayTransport,
  Stale,
} from "../../../../docs/spec/mutations/replay.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Carried<Function> = Function extends { isMutation: true }
  ? RegisteredMutation<"internal", Record<string, unknown>, unknown>
  : Function extends { isQuery: true }
    ? RegisteredQuery<"internal", Record<string, unknown>, unknown>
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
    const carried = Object.entries(this.app).flatMap(([name, value]) => {
      const transport = Transports.#registered(value);
      return transport === undefined ? [] : [[name, transport] as const];
    });
    return this.#current(Transport.MODULE, carried, names);
  }

  /** {@link TransportLaw}, {@link Nested} */
  reads<const Names extends readonly (keyof App & string)[]>(
    names: Names,
  ): {
    readonly [Name in Names[number]]: RegisteredQuery<"public", Record<string, unknown>, unknown>;
  };
  reads(names: readonly string[]): Readonly<Record<string, unknown>> {
    const read = this.#public(QueryRun).map(
      ([name, run, spelled]) => [name, Transports.#read(run, spelled)] as const,
    );
    return this.#current(Transport.READS, read, names);
  }

  /** {@link ReplayTransport} */
  writes<const Names extends readonly (keyof App & string)[]>(
    names: Names,
  ): {
    readonly [Name in Names[number]]: RegisteredMutation<
      "public",
      Record<string, unknown>,
      unknown
    >;
  };
  writes(names: readonly string[]): Readonly<Record<string, unknown>> {
    const pushed = this.#public(Write).map(
      ([name, write, spelled]) => [name, write.push(spelled)] as const,
    );
    return this.#current(Transport.WRITES, pushed, names);
  }

  #public<Held>(
    kind: abstract new (...args: never) => Held,
  ): (readonly [name: string, held: Held, spelled: string])[] {
    return Object.entries(this.app).flatMap(([name, value]) => {
      const held = Transports.#held(value);
      if (!(held instanceof kind) || Transport.visibility(value) !== "public") return [];
      /** docs/spec/sync/pages.yaml, Transport */
      const spelled = new Transport(`${this.module}:${name}`).spelled;
      return [[name, held, spelled] as const];
    });
  }

  static #held(this: void, value: unknown): unknown {
    if (typeof value !== "function" && (typeof value !== "object" || value === null))
      return undefined;
    return Transport.KEY in value ? value[Transport.KEY] : undefined;
  }

  /** {@link Stale} */
  #current(
    dir: string,
    entries: readonly (readonly [string, unknown])[],
    names: readonly string[],
  ): Readonly<Record<string, unknown>> {
    const held = new Map(entries);
    const generated = new Set(names);
    const stale = [...new Set([...held.keys(), ...generated])].filter(
      (name) => held.has(name) !== generated.has(name),
    );
    if (stale.length > 0)
      throw new EmbeddedDefinitionError(
        `${dir}/${this.module} was generated for another version of ${this.module} (${stale.map((name) => `${this.module}:${name}`).join(", ")}): run the Convex Embedded bundler (\`vite build\`, or the Metro or unplugin build) before deploying.`,
      );
    return Object.fromEntries(held);
  }

  /** {@link TransportLaw} {@link Arguments} */
  static #read(
    this: void,
    run: QueryRun,
    name: string,
  ): RegisteredQuery<"public", Record<string, unknown>, unknown> {
    return queryGeneric({
      get args() {
        return { [Transport.READ]: readValidator(), [Transport.ARGS]: v.any() };
      },
      get returns() {
        return readAnswerValidator();
      },
      handler: async (
        ctx,
        {
          [Transport.READ]: request,
          [Transport.ARGS]: authored,
        }: { [Transport.READ]: ReadRequest; [Transport.ARGS]: unknown },
      ) => {
        const guarded = Transport.ctx(
          Meter.guard(ctx, new Loaded(ctx.meta, run.installation.loads, { kind: "unstarted" })),
          "public",
          name,
        );
        return await new Read(guarded, run, request, name).run(authored);
      },
    });
  }

  static #registered(
    this: void,
    value: unknown,
  ):
    | RegisteredMutation<"internal", Record<string, unknown>, unknown>
    | RegisteredQuery<"internal", Record<string, unknown>, unknown>
    | undefined {
    const held = Transports.#held(value);
    const visibility = Transport.visibility(value);
    if (
      held instanceof Write &&
      (typeof value === "function" || typeof value === "object") &&
      value !== null &&
      "isMutation" in value &&
      value.isMutation === true
    )
      return held.transport(visibility);
    if (held instanceof QueryRun) return Transports.#query(held, visibility);
    return undefined;
  }

  /** {@link SupersededLaw} */
  static #query(
    this: void,
    run: QueryRun,
    visibility: "public" | "internal",
  ): RegisteredQuery<"internal", Record<string, unknown>, unknown> {
    return internalQueryGeneric({
      get args() {
        return run.transport;
      },
      handler: async (
        ctx,
        {
          [Transport.FIELD]: crossed,
          [Transport.ARGS]: authored,
        }: { [Transport.FIELD]: unknown; [Transport.ARGS]: Record<string, unknown> },
      ): Promise<unknown> => {
        const { token, drawn, every, loaded } = nestedQueryCrossing.decode(crossed);
        const evaluation = Evaluation.decode(drawn);
        const watched = new Watched(every === true);
        /** {@link Guarded} */
        const modules = new Loaded(
          ctx.meta,
          run.installation.loads,
          loaded === undefined ? { kind: "unstarted" } : { kind: "handed", mask: loaded },
        );
        const answer = async () => {
          const guarded = Transport.ctx(Meter.guard(ctx, modules), visibility);
          /** docs/spec/fields/disclosure.yaml, Returned */
          const value = Value.clone((await run.called(guarded, authored, watched)) ?? null);
          const { name } = await guarded.meta.getFunctionMetadata();
          /** {@link Bounded} */
          const crossed = Limit.crossed(value);
          if (crossed !== undefined)
            throw inadmissible("limitExceeded", Limit.returned(name, crossed));
          const json = Value.json(value);
          const { returns } = run.declared;
          if (returns !== undefined)
            validateJson(value, returns, worded.returned, run.lineages(guarded));
          const read = Watched.listed(watched.fields);
          const delta = await modules.delta();
          const spelled = nestedAnswerCrossing.encode({
            value: Value.convex(json),
            ...(delta === "" ? {} : { loaded: delta }),
            ...(read.length === 0 ? {} : { read }),
          });
          const answered = { text: JSON.stringify(Value.convexJson(spelled)) };
          const size = DocumentSize.value(answered);
          if (size > LIMITS.functionResultBytes)
            throw inadmissible("limitExceeded", Limit.result(name, size));
          return answered;
        };
        try {
          return await (evaluation?.run(answer) ?? answer());
        } catch (error) {
          const delta = await modules.delta();
          const thrown = () => Nest.thrown(error, token, watched, delta);
          throw await (evaluation?.run(thrown) ?? thrown());
        }
      },
    });
  }
}
