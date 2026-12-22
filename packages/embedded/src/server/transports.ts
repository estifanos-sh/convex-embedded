import { Loaded } from "../component/loaded";
import {
  internalMutationGeneric,
  internalQueryGeneric,
  queryGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import { v, type Infer } from "convex/values";

import { EmbeddedDefinitionError, hostedError, inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { carriedRunCrossing, crossAnswerCrossing, steppedCrossing } from "./batch";
import { Unfiled } from "../component/unfiled";
import { Evaluation } from "./evaluation";
import { Meter } from "../component/meter";
import { validateJson } from "../client/validate";
import { Value } from "../client/value";
import { Mutation } from "./mutation";
import { Chunks, chunkValidator, type Chunk } from "./chunks";
import { Readings, tapeCrossing } from "./readings";
import { Watched } from "./watched";
import { Nest, nestedAnswerCrossing, nestedQueryCrossing } from "./nest";
import { Page, readRequestValidator } from "./page";
import { Queries } from "./queries";
import { componentIdentity, QueryRun } from "./query";
import { Replays } from "./replays";
import { Runs } from "./runs";
import { Transport } from "./transport";
import type { Nested, Transport as TransportLaw } from "../../../../docs/spec/sync/pages.yaml";
import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Bounded } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Arguments } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Transport as ReplayTransport,
  Stale,
} from "../../../../docs/spec/mutations/replay.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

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

  /** {@link TransportLaw}, {@link Nested} */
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
        return run.within(Transport.READ, readRequestValidator());
      },
      get returns() {
        return chunkValidator();
      },
      handler: async (
        ctx,
        {
          [Transport.READ]: request,
          [Transport.ARGS]: authored,
        }: {
          [Transport.READ]: Infer<ReturnType<typeof readRequestValidator>>;
          [Transport.ARGS]: Record<string, unknown>;
        },
      ) => await page.serve(ctx, name, authored, request),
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
      handler: async (ctx: Ctx, { [Transport.FIELD]: carried }: Record<string, unknown>) => {
        const { crossing, prepared } = carriedRunCrossing.decode(carried);
        const step = Runs.step(crossing, prepared);
        const target = replaying.get(step.functionName);
        if (target === undefined)
          throw hostedError("EMBEDDED_INVARIANT", `a push's step names ${step.functionName} unrun`);
        // docs/spec/fields/sealed.yaml, Rooted
        if (step.prepared === undefined && target.invalid(ctx, step.args))
          throw Unfiled.encode({ kind: "prepare" });
        let ran;
        // docs/spec/mutations/replay.yaml, Budget
        try {
          ran = await new Runs(ctx, replaying).run(step);
        } catch (error) {
          if (Unfiled.decode(error) !== undefined || Runs.passes(error)) throw error;
          const limit = await Runs.limit(new Meter(ctx), error);
          throw Unfiled.encode({ kind: "refused", error: await Runs.refusal(ctx, error, limit) });
        }
        const request = {
          ...crossing,
          run: { kind: "ran" as const, ran: steppedCrossing.encode(ran) },
        };
        const size = DocumentSize.value([{ request }]);
        if (size > LIMITS.functionArgumentBytes)
          throw Unfiled.encode({
            kind: "refused",
            error: Runs.limited(Limit.arguments(step.functionName, size)),
          });
        return crossAnswerCrossing.encode(
          await ctx.runMutation(target.installation.component.fields.push, { request }),
        );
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
    if (typeof value !== "function" && (typeof value !== "object" || value === null))
      return undefined;
    const held = Transport.KEY in value ? value[Transport.KEY] : undefined;
    const visibility = Transport.visibility(value);
    if (held instanceof Mutation && "isMutation" in value && value.isMutation === true)
      return new Replays(held, visibility === "public").registered();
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
        return run.within(Transport.FIELD, v.any());
      },
      handler: async (
        ctx,
        {
          [Transport.FIELD]: crossed,
          [Transport.ARGS]: authored,
        }: { [Transport.FIELD]: unknown; [Transport.ARGS]: Record<string, unknown> },
      ): Promise<unknown> => {
        const start = await ctx.meta.getTransactionMetrics();
        const {
          token,
          watched,
          transport,
          budget,
          drawn,
          framed,
          loaded,
          stale: snapshot,
        } = nestedQueryCrossing.decode(crossed);
        const { chunk, seen, tape, spare, stale } = framed;
        const evaluation = Evaluation.decode(drawn);
        const readings = new Readings(seen, tape);
        const base = Nest.anchored(ctx, seen, start, readings);
        const guarded = await Nest.metered(
          Transport.ctx(
            Meter.guard(
              base,
              new Loaded(
                base.meta,
                run.installation.loads,
                snapshot === true ? { kind: "unstarted" } : { kind: "handed", mask: loaded },
              ),
            ),
            visibility,
          ),
          budget,
        );
        const { name } = await guarded.meta.getFunctionMetadata();
        if (
          transport !== undefined &&
          (transport.stack.includes(name) ||
            componentIdentity(run.installation.component) !== transport.installation)
        )
          throw hostedError("EMBEDDED_DEFINITION", "nested query is not local-capable.");
        const ran =
          transport === undefined
            ? await run.hosted(guarded, authored, watched === true, evaluation, readings)
            : await run.carried(
                guarded,
                authored,
                transport,
                [...transport.stack, name],
                evaluation,
                readings,
              );
        const modules = snapshot === true ? "" : ((await Loaded.decode(guarded)?.delta()) ?? "");
        try {
          await Nest.within(guarded, budget);
        } catch (error) {
          throw Nest.thrown(error, token, ran.capture, modules);
        }
        if (ran.kind === "thrown") {
          const { error, capture } = ran;
          const spelled = () => Nest.thrown(error, token, capture, modules);
          throw await (evaluation?.run(spelled) ?? spelled());
        }
        const paging = transport === undefined ? undefined : ran.capture.paging;
        let part: Chunk;
        try {
          const value = ran.value === undefined ? null : ran.value;
          /** {@link Bounded} */
          const crossed = Limit.crossed(value);
          if (crossed !== undefined)
            throw inadmissible("limitExceeded", Limit.returned(name, crossed));
          const json = Value.json(value);
          const { returns } = run.declared;
          if (returns !== undefined) validateJson(value, returns, "return value", ran.capture);
          const rows = transport === undefined ? [] : ran.capture.read(value);
          const read = Watched.listed(ran.capture.fields);
          const minted = transport === undefined ? [] : ran.capture.minted;
          const answer = nestedAnswerCrossing.encode({
            value: Value.convex(json),
            ...(read.length === 0 ? {} : { read }),
            ...(rows.length === 0 ? {} : { rows }),
            ...(paging === undefined ? {} : { paging }),
            ...(minted.length === 0 ? {} : { minted }),
            ...(ran.capture.bounds.observed ? { caller: true as const } : {}),
            loaded: modules,
          });
          const reserve =
            DocumentSize.value({ tape: tapeCrossing.encode(readings.tape), past: 0 }) -
            DocumentSize.value({});
          part = Chunks.encode(answer, chunk, reserve);
          const crossing =
            DocumentSize.value({ tape: tapeCrossing.encode(readings.tape) }) -
            DocumentSize.value({});
          if (readings.replayed === undefined && part.chunks > 1 && crossing > spare)
            throw inadmissible(
              "limitExceeded",
              Limit.arguments(name, LIMITS.functionArgumentBytes - spare + crossing),
            );
          const { past } = readings;
          if (past !== undefined && part.chunks > 1)
            throw inadmissible("limitExceeded", Limit.arguments(name, past));
          if (readings.replayed === undefined && part.chunks > 1)
            Nest.fits(
              Nest.usage(seen.used),
              Nest.usage(seen.remaining),
              Meter.usage(Nest.anchor(seen, start, await ctx.meta.getTransactionMetrics())),
              stale === true ? 1 : part.chunks,
            );
        } catch (error) {
          throw Nest.thrown(error, token, ran.capture, modules);
        }
        const { recorded, past } = readings;
        if (chunk === 0)
          return {
            ...part,
            ...(recorded === undefined ? {} : { tape: tapeCrossing.encode(recorded) }),
            ...(past === undefined ? {} : { past }),
          };
        throw Nest.part(token, part);
      },
    });
  }
}
