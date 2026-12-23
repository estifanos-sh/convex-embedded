import type { PaginationOptions } from "convex/server";
import {
  CommitTsPlaceholder,
  convexToJson,
  jsonToConvex,
  type JSONValue,
  type Value,
} from "convex/values";
import { fieldRefusal, Value as Values } from "../../client/value";
import { compare } from "../../lib/compare";
import { hostedError, inadmissible } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { data, record } from "../../lib/record";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Document } from "../../../../../docs/spec/runtime/limits/documents.yaml";
import type { Stale } from "../../../../../docs/spec/runtime/meta.yaml";
import type { Checked, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";
import type { Encoded } from "../../../../../docs/spec/runtime/engine.yaml";

/** {@link Serial} */
interface Answer {
  readonly steps: readonly (string | number)[];
  readonly answer: unknown;
}

/** {@link Checked} */
interface Walk {
  check(value: unknown): unknown;
}

const VALUES: Walk = { check: convexToJson };
/** {@link Encoded}: the builtin `Array`, its `map` and its `Symbol.species` getter, read before any
 * application runs. */
const ARRAY = Array;
const MAP = ARRAY.prototype.map;
const SPECIES = Reflect.getOwnPropertyDescriptor(ARRAY, Symbol.species)?.get;

/** {@link Encoded}: `list` as convex-js converts it at `steps` (innermost first) under `root`, so
 * its errors name the whole value. */
export function mapped(list: unknown, root: unknown, steps: readonly (string | number)[]): unknown {
  const placed = steps.reduce<unknown>((held, step) => {
    if (typeof step === "string") return { [step]: held };
    const map = (each: (item: unknown, at: number) => unknown) => [each(held, step)];
    return Object.defineProperty([], "map", { value: map });
  }, list);
  if (steps.length > 0) Object.setPrototypeOf(placed, { toJSON: () => root });
  return steps.reduceRight<unknown>(
    (held, step) => Reflect.get(Object(held), typeof step === "string" ? step : 0),
    VALUES.check(placed),
  );
}

/** {@link Checked} */
export function refusal(value: unknown): Error | undefined {
  try {
    VALUES.check(value);
    return undefined;
  } catch (error) {
    return error instanceof Error ? error : undefined;
  }
}

/** {@link Surfaced} */
export function argsOf(args: unknown): Record<string, unknown> {
  if (args === undefined) return {};
  const fields = record(args);
  if (
    fields === undefined ||
    (Object.getPrototypeOf(args) !== Object.prototype && Object.getPrototypeOf(args) !== null)
  ) {
    throw new Error(
      `The arguments to a Convex function must be an object. Received: ${String(args)}`,
    );
  }
  return fields;
}

/** {@link Serial} {@link Checked} */
class Capture {
  readonly #trail: string[] = [];
  readonly #steps: (string | number)[] = [];
  readonly #answers: Answer[] = [];

  constructor(
    private readonly original: unknown,
    private readonly refused: "plain" | "hosted",
  ) {}

  /** {@link Serial} */
  whole(value: unknown, absent: "dropped" | "kept"): unknown {
    const taken = this.take(value, absent);
    if (this.#answers.length === 0) return taken;
    const sent: JSONValue = JSON.parse(
      JSON.stringify(this.#embedded(taken, this.#answers.splice(0))),
    );
    const read = jsonToConvex(sent);
    const fields = record(taken);
    const out = record(read);
    if (fields !== undefined && out !== undefined)
      for (const [key, entry] of Object.entries(fields))
        if (entry === undefined) Values.put(out, key, undefined);
    return read;
  }

  take(value: unknown, absent: "dropped" | "kept"): unknown {
    if (value === null) return value;
    switch (typeof value) {
      case "boolean":
      case "number":
      case "string":
        return value;
      case "bigint":
        if (BigInt.asIntN(64, value) !== value)
          throw new Error(`BigInt ${value} does not fit into a 64-bit signed integer.`);
        return value;
      case "undefined":
        throw new Error(
          `undefined is not a valid Convex value${this.#present()}. To learn about Convex's supported types, see https://docs.convex.dev/using/types.`,
        );
    }
    if (value instanceof ArrayBuffer) return value.slice(0);
    if (value instanceof CommitTsPlaceholder) return value;
    if (Array.isArray(value)) return this.#listed(value);
    const fields = Values.plain(value);
    if (fields === undefined) this.#unsupported(value);
    const entries = Object.entries(fields);
    const out: Record<string, unknown> = {};
    for (const [key, entry] of entries)
      if (entry !== undefined || absent === "kept") Values.put(out, key, entry);
    entries.sort(([left], [right]) => compare(left, right));
    for (const [key, entry] of entries) {
      if (entry === undefined && absent === "dropped") continue;
      this.#named(key);
      if (entry !== undefined) Values.put(out, key, this.#under(`.${key}`, key, entry));
    }
    return out;
  }

  /** {@link Serial}, {@link Encoded} */
  #listed(list: unknown[]): unknown {
    if (
      data(list, "map") === MAP &&
      data(list, "constructor") === ARRAY &&
      Reflect.getOwnPropertyDescriptor(ARRAY, Symbol.species)?.get === SPECIES &&
      Reflect.get(list, "map") === MAP
    ) {
      const out: unknown[] = [];
      const { length } = list;
      for (let at = 0; at < length; at += 1)
        out.push(at in list ? this.#under(`[${at}]`, at, list[at]) : null);
      return out;
    }
    const steps = [...this.#steps];
    this.#answers.push({ steps, answer: mapped(list, this.original, [...steps].reverse()) });
    return null;
  }

  /** {@link Serial} */
  #embedded(value: unknown, answers: readonly Answer[]): unknown {
    const whole: { json: unknown } = { json: VALUES.check(value) };
    for (const { steps, answer } of answers) {
      const path = ["json", ...steps];
      const last = path.pop() ?? "json";
      const held = path.reduce<unknown>((at, step) => Reflect.get(Object(at), step), whole);
      Reflect.set(Object(held), last, answer);
    }
    return whole.json;
  }

  #under(step: string, key: string | number, value: unknown): unknown {
    this.#trail.push(step);
    this.#steps.push(key);
    try {
      return this.take(value, "dropped");
    } finally {
      this.#steps.pop();
      this.#trail.pop();
    }
  }

  /** {@link Serial} {@link Document} */
  #named(key: string): void {
    if (key.length > LIMITS.fieldNameLength) {
      const message = `Field name ${key} exceeds maximum field name length ${LIMITS.fieldNameLength}.`;
      throw this.refused === "hosted" ? inadmissible("limitExceeded", message) : new Error(message);
    }
    const refused = fieldRefusal(key);
    if (refused !== undefined)
      throw this.refused === "hosted"
        ? hostedError("EMBEDDED_INVALID_ARGUMENT", refused)
        : new Error(refused);
  }

  #present(): string {
    return this.#trail.length === 0
      ? ""
      : ` (present at path ${this.#trail.join("")} in original object ${Values.shown(this.original)})`;
  }

  #unsupported(value: unknown): never {
    const listed = value instanceof Set || value instanceof Map;
    const type: unknown = Reflect.get(Object(value), "constructor")?.name;
    const name = value instanceof Set ? "Set" : listed ? "Map" : type ? `${String(type)} ` : "";
    const shown = Values.shown(listed ? [...value] : value);
    const present = this.#present();
    throw new Error(
      `${name}${shown} is not a supported Convex type${present}.${present === "" ? "" : " To learn about Convex's supported types, see https://docs.convex.dev/using/types."}`,
    );
  }
}

/** {@link Serial} */
export function captured<T>(value: T, absent?: "dropped" | "kept", refused?: "plain" | "hosted"): T;
export function captured(
  value: unknown,
  absent: "dropped" | "kept" = "dropped",
  refused: "plain" | "hosted" = "plain",
): unknown {
  return new Capture(value, refused).whole(value, absent);
}

/** {@link Serial} */
export function called(args: unknown): Record<string, unknown> {
  return captured(argsOf(args));
}

/** {@link Stale} */
export function staled(
  kind: "query" | "mutation",
  options: { readonly useStaleSnapshot?: boolean } | undefined,
): boolean {
  const stale = Boolean(options?.useStaleSnapshot);
  if (stale && kind === "query")
    throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
  return stale;
}

/** {@link Serial} */
export function limited<Limits extends object>(
  limits: Limits | undefined,
): { transactionLimits?: Limits } {
  return limits ? { transactionLimits: { ...limits } } : {};
}

/** {@link Serial} */
export function paged(options: PaginationOptions): PaginationOptions;
export function paged(options: unknown): unknown;
export function paged(options: unknown): unknown {
  const fields = record(options);
  if (fields === undefined) return options;
  const { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead } = fields;
  return { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead };
}

/** {@link Checked} */
export function decodeValue(input: unknown): Value | undefined {
  if (
    input === null ||
    typeof input === "bigint" ||
    typeof input === "number" ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    input instanceof ArrayBuffer
  )
    return input;
  if (Array.isArray(input)) {
    const out: Value[] = [];
    for (const entry of input) {
      const value = decodeValue(entry);
      if (value === undefined) return undefined;
      out.push(value);
    }
    return out;
  }
  if (typeof input !== "object") return undefined;
  const out: Record<string, Value> = {};
  for (const [key, entry] of Object.entries(input)) {
    const value = decodeValue(entry);
    if (value === undefined) return undefined;
    Object.defineProperty(out, key, {
      value,
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  return out;
}
