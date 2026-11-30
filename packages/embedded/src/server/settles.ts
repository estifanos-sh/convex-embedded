import { type GenericDocument, makeFunctionReference, type Scheduler } from "convex/server";
import type { GenericId, Value } from "convex/values";

import type { Version } from "../component/chunked/version";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import type { Wake } from "./folds";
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

  /** {@link Woken}: one wake of a row's held fields, scheduled by the call that logged their rows. */
  async row(wake: Wake): Promise<GenericId<"_scheduled_functions">> {
    return await this.scheduler.runAfter(
      0,
      makeFunctionReference<"mutation", Wake, null>(`${MODULE}:settle`),
      wake,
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
