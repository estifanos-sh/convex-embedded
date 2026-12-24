import { loadedValidator } from "./batch";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import { Loaded } from "../component/loaded";
import {
  getFunctionName,
  type FunctionReference,
  type TransactionLimits,
  type TransactionMetrics,
} from "convex/server";
import { ConvexError, v, type Value as ConvexValue } from "convex/values";

import {
  ApplicationError,
  answerable,
  builtData,
  hostedError,
  inadmissible,
  extracted,
  serialized,
  thrownText,
  vouched,
} from "../lib/error";
import { Hex } from "../lib/digest";
import { record } from "../lib/record";
import { Value } from "../client/value";
import type { Capture } from "./capture";
import { Crossed } from "./crossed";
import { Watched, cellValidator } from "./watched";
import { Cells } from "../lib/cells";
import { chunkValidator } from "./chunks";
import {
  sampleValidator,
  tapeCrossing,
  tapeValidator,
  type Sample,
  type Readings,
  type Tape,
} from "./readings";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Transport } from "./transport";
import { Meter } from "../component/meter";
import { Tally } from "./tally";
import { Limit, type Usage } from "../lib/limit";
import { askedValidator } from "./asked";
import { drawValidator, type Draw } from "./evaluation";
import { transportValidator, type QueryTransport } from "./queried";
import { mintedValidator, paginatedValidator, trackedRowValidator } from "./query";
import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Convex } from "../../../../docs/spec/errors/names.yaml";
import type { Forged } from "../../../../docs/spec/errors/codes.yaml";
import type { Nested } from "../../../../docs/spec/sync/pages.yaml";
import type { Nested as NestedLimits, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";

/** {@link SupersededLaw} */
export const nestedQueryValidator = () =>
  v.object({
    token: v.string(),
    drawn: v.optional(drawValidator()),
    watched: v.optional(v.literal(true)),
    transport: v.optional(transportValidator()),
    budget: v.optional(budgetValidator()),
    framed: framedValidator(),
    /** docs/spec/runtime/limits/transactions.yaml, Guarded */
    loaded: loadedValidator(),
    /** docs/spec/runtime/meta.yaml, Uncharged */
    stale: v.optional(v.literal(true)),
  });
export const nestedQueryCrossing = new Crossed(nestedQueryValidator);

/** {@link Nested}, {@link Uncharged} */
export const framedValidator = () =>
  v.object({
    chunk: v.number(),
    spare: v.number(),
    stale: v.optional(v.literal(true)),
    seen: sampleValidator(),
    tape: v.optional(tapeValidator()),
  });

/** {@link Nested} */
export const openedValidator = () =>
  v.object({
    ...chunkValidator().fields,
    tape: v.optional(tapeValidator()),
    past: v.optional(v.number()),
    /** {@link NestedLimits} */
    asked: v.optional(v.number()),
  });
const openedCrossing = new Crossed(openedValidator);
const chunkCrossing = new Crossed(chunkValidator);
const cellsCrossing = new Crossed(() => v.array(cellValidator()));

/** {@link Nested} */
export const nestedAnswerValidator = () =>
  v.object({
    read: v.optional(v.array(cellValidator())),
    rows: v.optional(v.array(trackedRowValidator())),
    value: v.any(),
    paging: v.optional(paginatedValidator()),
    minted: v.optional(v.array(mintedValidator())),
    /** docs/spec/files/hosted.yaml, Rows */
    asked: v.optional(v.array(askedValidator())),
    /** docs/spec/sync/pages.yaml, Caller */
    caller: v.optional(v.literal(true)),
    /** docs/spec/runtime/limits/transactions.yaml, Guarded */
    loaded: loadedValidator(),
  });
export const nestedAnswerCrossing = new Crossed(nestedAnswerValidator);

/** {@link NestedLimits} */
export const budgetValidator = () => v.record(v.string(), v.number());

type Called = {
  transactionLimits?: TransactionLimits | undefined;
  useStaleSnapshot?: boolean;
};

/** {@link Nested} */
type Asked = {
  runQuery(
    reference: FunctionReference<"query", "public" | "internal">,
    args: Record<string, unknown>,
    options?: Called,
  ): Promise<unknown>;
  meta: { getTransactionMetrics(): Promise<TransactionMetrics> };
};

/** {@link Forged} */
interface Spelled {
  readonly name: string;
  readonly message: string;
  readonly stack?: string;
  readonly frames?: unknown;
  readonly data?: ConvexValue;
}

/** {@link Forged}, {@link Convex} */
interface Built {
  readonly built: unknown;
  readonly convex?: true;
}

/** {@link Forged}, {@link SupersededLaw} */
export class Nest {
  constructor(
    private readonly ctx: Asked,
    private readonly capture: Capture,
  ) {}

  static readonly #draw = crypto.getRandomValues.bind(crypto);
  /** {@link Forged} */
  static readonly TOKEN = "embeddedToken";
  /** {@link Forged} */
  static readonly #FRAMES = "__frameData";
  /** {@link Nested} */
  static readonly #PATH = new RegExp(
    `^((?:Uncaught Error: )?ArgumentValidationError: [^\\n]*[\\n.])Path: \\.${Transport.ARGS}((?:[.[][^\\n]*)?)(?=\\n|$)`,
  );

  /** {@link Forged} */
  static token(this: void): string {
    return Hex.encode(Nest.#draw(new Uint8Array(16)));
  }

  /** {@link SupersededLaw}, {@link Nested}, {@link NestedLimits} */
  async query(
    reference: FunctionReference<"query", "public" | "internal">,
    args: Record<string, unknown>,
    options: Called,
    drawn: Draw | undefined,
    transport?: QueryTransport,
  ): Promise<unknown> {
    const token = Nest.token();
    const name = getFunctionName(reference);
    const target = new Transport(name).reference<"query">();
    const stale = options.useStaleSnapshot === true;
    const { tally } = this.capture;
    await tally?.load(Loaded.decode(this.ctx), name);
    const named = Tally.within(tally, options.transactionLimits, stale);
    const { loads } = this.capture.installation;
    const handed = stale ? loads.past(Meter.module(name), named) : named;
    const limits = { ...options, transactionLimits: Tally.convex(handed) };
    const standing = await this.ctx.meta.getTransactionMetrics();
    const metrics = stale ? Meter.uncharged(standing) : standing;
    const seen = {
      used: Nest.listed(Meter.usage(metrics)),
      remaining: Nest.listed(Nest.#room(metrics)),
    };
    const place = this.capture.readings?.nested();
    const loaded = stale ? undefined : Loaded.decode(this.ctx);
    const modules = (await loaded?.mask()) ?? "";
    const given = place?.tape;
    let taken: Tape | undefined = given;
    const carry = (chunk: number, tape: Tape | undefined, spare: number) => ({
      [Transport.ARGS]: args,
      [Transport.FIELD]: nestedQueryCrossing.encode({
        token,
        ...(drawn === undefined ? {} : { drawn }),
        framed: {
          chunk,
          spare,
          seen,
          ...(stale ? { stale } : {}),
          ...(tape === undefined ? {} : { tape }),
        },
        ...(this.capture.watching ? { watched: true as const } : {}),
        ...(transport === undefined ? {} : { transport }),
        ...(handed === undefined ? {} : { budget: handed }),
        loaded: modules,
        ...(stale ? { stale: true as const } : {}),
      }),
    });
    const spare = LIMITS.functionArgumentBytes - DocumentSize.value([carry(0, given, 0)]);
    const take = (tape: Tape, past: number | undefined): void => {
      if (place === undefined || given !== undefined) return;
      this.capture.readings?.took(tape, place.at);
      const bytes = Math.max(past ?? 0, DocumentSize.value([carry(0, tape, spare)]));
      if (bytes > LIMITS.functionArgumentBytes) this.capture.readings?.passed(bytes);
    };
    const call = async (chunk: number): Promise<unknown> => {
      const carried = carry(chunk, chunk === 0 ? given : taken, spare);
      const size = DocumentSize.value([carried]);
      if (size > LIMITS.functionArgumentBytes)
        throw inadmissible("limitExceeded", Limit.arguments(name, size));
      return await this.ctx.runQuery(target, carried, limits);
    };
    const asked = async (chunk: number): Promise<unknown> => {
      try {
        return await call(chunk);
      } catch (error) {
        const data = error instanceof ConvexError ? record(error.data) : undefined;
        const part = chunk > 0 ? Nest.parted(error, token) : undefined;
        if (part !== undefined) return part;
        if (chunk === 0) {
          const own = data?.[Nest.TOKEN] === token;
          take(
            own ? tapeCrossing.decode(data.tape ?? []) : [],
            own && typeof data.past === "number" ? data.past : undefined,
          );
          if (!stale) tally?.add(Nest.asked(error, token));
        }
        await loaded?.learned(Nest.loads(error, token));
        throw Nest.answered(error, token, this.capture);
      }
    };
    const first = openedCrossing.decode(await asked(0));
    taken ??= first.tape ?? [];
    take(first.tape ?? [], first.past);
    if (!stale) tally?.add(first.asked);
    let text = first.text;
    for (let at = 1; at < (first.part?.chunks ?? 1); at += 1) {
      const next = chunkCrossing.decode(await asked(at));
      if (next.part?.digest !== first.part?.digest || next.part?.chunks !== first.part?.chunks)
        throw hostedError("EMBEDDED_INVARIANT", `${name}'s chunk ${at} named another answer.`);
      text += next.text;
    }
    const {
      value,
      read,
      rows,
      paging,
      minted,
      asked: files,
      caller,
      ...learned
    } = nestedAnswerCrossing.decode(Value.convex(Value.parse(text)));
    await loaded?.learned(learned.loaded);
    this.capture.bounds.absorb(caller === true);
    this.capture.watched(read ?? []);
    if (paging !== undefined) this.capture.carry(paging);
    this.capture.add(rows ?? []);
    this.capture.minted.push(...(minted ?? []));
    this.capture.asked.absorb(files ?? []);
    return value;
  }

  /** {@link Nested} */
  static listed(this: void, usage: Usage): number[] {
    return Limit.METRICS.map((metric) => usage[metric]);
  }

  /** {@link Nested} */
  static usage(this: void, listed: readonly number[]): Usage {
    const usage = { ...Limit.OF };
    for (const [at, metric] of Limit.METRICS.entries()) usage[metric] = listed[at] ?? 0;
    return usage;
  }

  /** {@link Nested} */
  static #room(this: void, metrics: TransactionMetrics): Usage {
    const room = { ...Limit.OF };
    for (const metric of Limit.METRICS) room[metric] = metrics[metric].remaining;
    return room;
  }

  /** {@link Nested} */
  static fits(this: void, before: Usage, room: Usage, now: Usage, runs: number): void {
    for (const metric of Limit.METRICS)
      if ((now[metric] - before[metric]) * runs > room[metric])
        throw inadmissible("limitExceeded", Limit.text(metric, before[metric] + room[metric]));
  }

  /** {@link Nested} */
  static anchored<Ctx extends { meta: { getTransactionMetrics(): Promise<TransactionMetrics> } }>(
    this: void,
    ctx: Ctx,
    seen: Sample | undefined,
    start: TransactionMetrics,
    readings: Readings,
  ): Ctx {
    const { meta } = ctx;
    const getTransactionMetrics = async (): Promise<TransactionMetrics> =>
      await readings.read(async () => Nest.anchor(seen, start, await meta.getTransactionMetrics()));
    return { ...ctx, meta: { ...meta, getTransactionMetrics } };
  }

  /** {@link Nested} */
  static anchor(
    this: void,
    seen: Sample | undefined,
    start: TransactionMetrics,
    metrics: TransactionMetrics,
  ): TransactionMetrics {
    if (seen === undefined) return metrics;
    const used = Nest.usage(seen.used);
    const remaining = Nest.usage(seen.remaining);
    const out = { ...metrics };
    for (const metric of Limit.METRICS)
      out[metric] = {
        used: used[metric] + metrics[metric].used - start[metric].used,
        remaining: remaining[metric] + metrics[metric].remaining - start[metric].remaining,
      };
    return out;
  }

  /** {@link NestedLimits} */
  static async metered<
    Ctx extends { meta: { getTransactionMetrics(): Promise<TransactionMetrics> } },
  >(
    this: void,
    ctx: Ctx,
    budget: TransactionLimits | undefined,
    counted: Pick<Ctx, "meta"> = ctx,
  ): Promise<Ctx> {
    if (budget === undefined) return ctx;
    const { meta } = ctx;
    const from = Meter.usage(await meta.getTransactionMetrics());
    const held = Tally.convex(budget);
    const getTransactionMetrics = async () =>
      Meter.handed(await meta.getTransactionMetrics(), held, from);
    const metered = { ...ctx, meta: { ...meta, getTransactionMetrics } };
    return (await Tally.open(counted, budget))?.on(metered) ?? metered;
  }

  /** {@link Nested} */
  static part(this: void, token: string, chunk: unknown): ConvexError<Record<string, ConvexValue>> {
    return new ConvexError({ [Nest.TOKEN]: token, chunk: Value.check(chunk) });
  }

  /** {@link Forged} */
  static parted(this: void, error: unknown, token: string): unknown {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    return data?.[Nest.TOKEN] === token ? data.chunk : undefined;
  }

  /** {@link Forged}, {@link SupersededLaw} */
  static thrown(
    this: void,
    error: unknown,
    token: string,
    capture: Capture | undefined,
    loaded: string,
  ): unknown {
    const spelled = Nest.#spelled(error);
    const tape = capture?.readings?.recorded;
    const past = capture?.readings?.past;
    const asked = capture?.tally?.asked;
    const carried = {
      [Nest.TOKEN]: token,
      read: cellsCrossing.encode(Watched.listed(capture?.fields ?? new Cells())),
      ...(tape === undefined || tape.length === 0 ? {} : { tape: tapeCrossing.encode(tape) }),
      ...(past === undefined ? {} : { past }),
      ...(asked === undefined ? {} : { asked }),
      ...(capture?.bounds.observed === true ? { caller: true } : {}),
      ...(loaded === "" ? {} : { loaded }),
    };
    if ("built" in spelled) return new ConvexError(Value.check({ ...carried, ...spelled }));
    const { data } = spelled;
    const crossing = Value.check({ ...carried, ...(data === undefined ? {} : { data }) });
    return Nest.#respelled(new ConvexError(crossing), spelled);
  }

  /** docs/spec/runtime/globals.yaml, Drawn */
  static spelled(this: void, error: unknown): unknown {
    const spelled = Nest.#spelled(error);
    if ("built" in spelled) return error;
    const { message, data } = spelled;
    const thrown = data === undefined ? new ApplicationError(message) : new ConvexError(data);
    return Nest.#respelled(thrown, spelled);
  }

  /** {@link Forged} */
  static #respelled(this: void, thrown: Error, { name, message, stack, frames }: Spelled): Error {
    thrown.name = name;
    thrown.message = message;
    if (frames !== undefined) {
      thrown.stack = stack;
      Reflect.set(thrown, Nest.#FRAMES, frames);
    }
    return thrown;
  }

  /** {@link NestedLimits} */
  static asked(this: void, error: unknown, token: string): number | undefined {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    const asked = data?.[Nest.TOKEN] === token ? data.asked : undefined;
    return typeof asked === "number" ? asked : undefined;
  }

  /** {@link Forged}, {@link SupersededLaw} */
  /** {@link Guarded} */
  static loads(this: void, error: unknown, token: string): string {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    const loaded = data?.[Nest.TOKEN] === token ? data.loaded : undefined;
    return typeof loaded === "string" ? loaded : "";
  }

  static answered(this: void, error: unknown, token: string, capture: Capture): unknown {
    if (!(error instanceof ConvexError)) return Nest.#refused(error);
    const data = record(error.data);
    if (data?.[Nest.TOKEN] !== token) return error;
    capture.bounds.absorb(data.caller === true);
    capture.watched(cellsCrossing.decode(data.read ?? []));
    if (data.built !== undefined) {
      const refused = vouched(new ConvexError(Value.check(data.built)));
      if (data.convex === true) refused.name = "Error";
      return refused;
    }
    if (data.data === undefined) return new ApplicationError(error.message);
    const rethrown = new ConvexError(Value.check(data.data));
    rethrown.message = error.message;
    return rethrown;
  }

  /** {@link Nested} */
  static #refused(this: void, error: unknown): unknown {
    if (!(error instanceof Error)) return error;
    const words = error.message.replace(
      Nest.#PATH,
      (_, before: string, within: string) => `${before}${within === "" ? "" : `Path: ${within}`}`,
    );
    return words === error.message ? error : new ApplicationError(words, error.name);
  }

  /** {@link Forged} */
  static #built(this: void, error: unknown): Built | undefined {
    try {
      const refused = answerable(error);
      const built = builtData(refused);
      if (built === undefined) return undefined;
      return { built, ...(Object(refused).name === "Error" ? { convex: true } : {}) };
    } catch {
      return undefined;
    }
  }

  /** {@link Forged} */
  static #spelled(this: void, error: unknown): Built | Spelled {
    const built = Nest.#built(error);
    if (built !== undefined) return built;
    let thrown: unknown;
    try {
      thrown = serialized(error);
    } catch (inner) {
      thrown = inner;
    }
    const read = extracted(thrown);
    if (read !== undefined) {
      const { name, message, stack, frames, data } = read;
      return {
        name,
        message,
        ...(frames === undefined ? {} : { stack, frames }),
        ...(data === undefined ? {} : { data: Value.check(data) }),
      };
    }
    const message = thrownText(thrown);
    return { name: "", message, stack: message, frames: "[]" };
  }
}
