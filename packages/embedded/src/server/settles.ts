import { type GenericDocument, makeFunctionReference, type Scheduler } from "convex/server";
import type { GenericId, Value } from "convex/values";

import type { Version } from "../component/chunked/version";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { Job, Wake } from "./folds";
import { Transport } from "./transport";
import type { Removed, Woken } from "../../../../docs/spec/fields/log.yaml";
import type { Deployment } from "../../../../docs/engineering/size.yaml";

const MODULE = `${Transport.MODULE}/_settle`;

/**
 * The generated `_settle` transport's functions as a call outside it reaches them, by reference,
 * so a mutation that wakes a fold, or a run that reads a record's rows, loads none of a fold's
 * code ({@link Deployment}).
 */
export class Settles {
  /** The rows a record named, in one read; under `standing`, only each row's `_id`. */
  static readonly ROWS = makeFunctionReference<
    "query",
    { rows: { table: string; id: string }[]; standing?: true },
    { rows: (GenericDocument | null)[]; at: bigint }
  >(`${MODULE}:rows`);

  constructor(private readonly scheduler: Scheduler) {}

  /** {@link Woken}: one wake of the fold of the field `ref`. */
  async field(ref: string): Promise<GenericId<"_scheduled_functions">> {
    return await this.scheduler.runAfter(0, makeFunctionReference<"mutation">(`${MODULE}:run`), {
      ref,
    });
  }

  /** {@link Woken}: one wake of a row's held fields. */
  async row(wake: Wake): Promise<GenericId<"_scheduled_functions">> {
    return await this.#job({ ...wake, rest: [] });
  }

  /** {@link Woken}: one wake of every row of `wakes`, none for none, whose job settles its one
   * row or {@link hand}s its many on. */
  async rows(wakes: readonly Wake[]): Promise<GenericId<"_scheduled_functions"> | undefined> {
    const [first, ...rest] = wakes;
    return first === undefined ? undefined : await this.#job({ ...first, rest });
  }

  /** {@link Woken}: the rows a job of many hands on, in two wakes of half each, so a job
   * schedules at most two, a row's arguments travel once a level of a tree as deep as the
   * logarithm of the call's rows, and a settle that fails fails its own row alone. */
  async hand(rest: readonly Wake[]): Promise<void> {
    const half = Math.ceil(rest.length / 2);
    await this.rows(rest.slice(0, half));
    await this.rows(rest.slice(half));
  }

  async #job(job: Job): Promise<GenericId<"_scheduled_functions">> {
    return await this.scheduler.runAfter(
      0,
      makeFunctionReference<"mutation", Job, null>(`${MODULE}:settle`),
      job,
    );
  }
}

/** A row's version entry for `name`, as the fold wrote it beside the field. */
export function entryOf(row: GenericDocument | null, name: string): Version | undefined {
  const entries: unknown = row?.embedded;
  if (typeof entries !== "object" || entries === null) return undefined;
  const entry: unknown = Reflect.get(entries, name);
  if (typeof entry !== "object" || entry === null) return undefined;
  const counter: unknown = Reflect.get(entry, "counter");
  const nonce: unknown = Reflect.get(entry, "nonce");
  return typeof counter === "number" && typeof nonce === "string" ? { counter, nonce } : undefined;
}

/** A row's value of a field of `kind`, a missing one its kind's empty value. */
export function valueOf(row: GenericDocument | null, name: string, kind: Kind): Value {
  const value: Value | undefined = row?.[name];
  return value ?? Schema.empty(kind) ?? null;
}

/**
 * Whether a render of `value` writes `row`'s key of the held field `name`: its presence is the
 * row's key, so a render of the kind's empty value leaves a row holding none without it
 * ({@link Removed}).
 */
export function shows(
  row: GenericDocument | null,
  name: string,
  kind: Kind,
  value: Value,
): boolean {
  return row?.[name] !== undefined || !Values.equal(value, Schema.empty(kind) ?? null);
}
