import { Loaded } from "../component/loaded";
import { getFunctionName, type FunctionReference, type TransactionLimits } from "convex/server";
import { ConvexError, v, type Value as ConvexValue } from "convex/values";

import {
  ApplicationError,
  answerable,
  builtData,
  inadmissible,
  extracted,
  serialized,
  thrownText,
  vouched,
} from "../lib/error";
import { Hex } from "../lib/digest";
import { record } from "../lib/record";
import { Value } from "../client/value";
import { Crossed } from "./crossed";
import { Watched, cellValidator } from "./watched";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { Transport } from "./transport";
import { Limit } from "../lib/limit";
import { drawValidator, type Draw } from "./evaluation";
import type { Superseded as SupersededLaw } from "../../../../docs/spec/sync/peers.yaml";
import type { Convex } from "../../../../docs/spec/errors/names.yaml";
import type { Forged } from "../../../../docs/spec/errors/codes.yaml";
import type { Nested } from "../../../../docs/spec/sync/pages.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link SupersededLaw} */
export const nestedQueryValidator = () =>
  v.object({
    token: v.string(),
    drawn: v.optional(drawValidator()),
    every: v.optional(v.literal(true)),
    /** {@link Guarded} */
    loaded: v.optional(v.string()),
  });
export const nestedQueryCrossing = new Crossed(nestedQueryValidator);

const openedCrossing = new Crossed(() => v.object({ text: v.string() }));
const cellsCrossing = new Crossed(() => v.array(cellValidator()));

/** {@link Nested} */
export const nestedAnswerValidator = () =>
  v.object({
    value: v.any(),
    read: v.optional(v.array(cellValidator())),
    /** {@link Guarded} */
    loaded: v.optional(v.string()),
  });
export const nestedAnswerCrossing = new Crossed(nestedAnswerValidator);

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

/** {@link SupersededLaw} */
type Watcher = Pick<Watched, "add" | "every">;

/** {@link Forged}, {@link SupersededLaw} */
export class Nest {
  constructor(
    private readonly ctx: Asked,
    private readonly into: Watcher,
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

  /** {@link SupersededLaw}, {@link Nested} */
  async query(
    reference: FunctionReference<"query", "public" | "internal">,
    args: Record<string, unknown>,
    options: Called,
    drawn: Draw | undefined,
  ): Promise<unknown> {
    const token = Nest.token();
    const name = getFunctionName(reference);
    const target = new Transport(name).reference<"query">();
    /** {@link Guarded} */
    const loaded = options?.useStaleSnapshot === true ? undefined : Loaded.decode(this.ctx);
    const mask = await loaded?.mask();
    const carried = {
      [Transport.ARGS]: args,
      [Transport.FIELD]: nestedQueryCrossing.encode({
        token,
        ...(drawn === undefined ? {} : { drawn }),
        ...(this.into.every ? { every: true as const } : {}),
        ...(mask === undefined ? {} : { loaded: mask }),
      }),
    };
    const size = DocumentSize.value([carried]);
    if (size > LIMITS.functionArgumentBytes)
      throw inadmissible("limitExceeded", Limit.arguments(name, size));
    let answered: unknown;
    try {
      answered = await this.ctx.runQuery(target, carried, options);
    } catch (error) {
      await loaded?.learned(Nest.#loaded(error, token));
      throw Nest.answered(error, token, this.into);
    }
    const { text } = openedCrossing.decode(answered);
    const answer = nestedAnswerCrossing.decode(Value.convex(Value.parse(text)));
    const { value, read } = answer;
    await loaded?.learned(answer.loaded ?? "");
    this.into.add(read ?? []);
    return value;
  }

  /** docs/spec/storage/outbox.md, Twice; a value thrown to unwind its run and read by its token */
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
    watched: Pick<Watched, "fields">,
    loaded: string,
  ): unknown {
    const spelled = Nest.#spelled(error);
    const carried = {
      [Nest.TOKEN]: token,
      loaded,
      read: cellsCrossing.encode(Watched.listed(watched.fields)),
    };
    if ("built" in spelled) return new ConvexError(Value.check({ ...carried, ...spelled }));
    const { data } = spelled;
    const crossing = Value.check({ ...carried, ...(data === undefined ? {} : { data }) });
    return Nest.#respelled(new ConvexError(crossing), spelled);
  }

  /** {@link Forged}, {@link Guarded} */
  static #loaded(this: void, error: unknown, token: string): string {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    return data?.[Nest.TOKEN] === token && typeof data.loaded === "string" ? data.loaded : "";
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

  /** {@link Forged}, {@link SupersededLaw} */
  static answered(this: void, error: unknown, token: string, into: Watcher): unknown {
    if (!(error instanceof ConvexError)) return Nest.#refused(error);
    const data = record(error.data);
    if (data?.[Nest.TOKEN] !== token) return error;
    into.add(cellsCrossing.decode(data.read ?? []));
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
