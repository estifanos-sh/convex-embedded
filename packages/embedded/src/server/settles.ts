import {
  createFunctionHandle,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  makeFunctionReference,
  type Scheduler,
} from "convex/server";
import type { GenericId, Value } from "convex/values";

import { digest, type Version } from "../component/chunked/version";
import type { Handles } from "../component/handles";
import { LIMITS } from "../lib/limits";
import { Embedded } from "../schema/embedded";
import { type Kind, emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Transport } from "./transport";
import type { Removed, Settled } from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Folded, Minted } from "../../../../docs/spec/sync/reset.md";
import type { Deployment } from "../../../../docs/engineering/size.yaml";
import type { Nested, Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";

const MODULE = `${Transport.MODULE}/_settle`;

export type Wake = { readonly table: string; readonly rowId: string };

/** {@link Settled} */
export type Woke = Wake & { readonly job: string };

/** {@link Deployment} */
export class Settles {
  static readonly ROWS = makeFunctionReference<
    "query",
    { rows: { table: string; id: string }[]; standing?: true },
    { rows: (GenericDocument | null)[]; at: bigint }
  >(`${MODULE}:rows`);

  static readonly LOADS = makeFunctionReference<"mutation", { target: string }, number>(
    `${MODULE}:loads`,
  );

  /** {@link Nested} */
  static async loads(
    this: void,
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runMutation">,
    target: string,
  ): Promise<number> {
    return await ctx.runMutation(
      Settles.LOADS,
      { target },
      { transactionLimits: { functionsScheduled: 0 } },
    );
  }

  /** {@link Uncharged} */
  static async read(
    this: void,
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runQuery">,
    rows: readonly { table: string; id: string }[],
    standing?: true,
  ): Promise<{ rows: (GenericDocument | null)[]; at: bigint }> {
    const page = async (from: number) =>
      await ctx.runQuery(
        Settles.ROWS,
        {
          rows: rows.slice(from, from + LIMITS.indexRanges),
          ...(standing === undefined ? {} : { standing }),
        },
        { useStaleSnapshot: true },
      );
    const first = await page(0);
    const read = [...first.rows];
    let { at } = first;
    while (read.length < rows.length) {
      const next = await page(read.length);
      read.push(...next.rows);
      if (next.at < at) at = next.at;
    }
    return { rows: read, at };
  }

  /** {@link Minted}, {@link Folded} */
  static async handles(this: void): Promise<Handles> {
    const handle = async (name: keyof Handles): Promise<string> =>
      await createFunctionHandle(makeFunctionReference<"mutation">(`${MODULE}:${name}`));
    return { remint: await handle("remint"), run: await handle("run") };
  }

  constructor(private readonly scheduler: Scheduler) {}

  /** {@link Settled} */
  async logged(table: string, rowId: string): Promise<GenericId<"_scheduled_functions">> {
    return await this.#job({ table, rowId });
  }

  /** {@link Settled} */
  async rows(wakes: readonly Wake[]): Promise<GenericId<"_scheduled_functions"> | undefined> {
    const [first, ...rest] = wakes;
    if (first === undefined) return undefined;
    const { table, rowId } = first;
    return await this.#job({
      table,
      rowId,
      ...(rest.length === 0
        ? {}
        : { rest: rest.map((each) => ({ table: each.table, rowId: each.rowId })) }),
    });
  }

  /** {@link Settled} */
  async hand(rest: readonly Wake[]): Promise<void> {
    const half = Math.ceil(rest.length / 2);
    await this.rows(rest.slice(0, half));
    await this.rows(rest.slice(half));
  }

  async #job(job: Wake & { rest?: Wake[] }): Promise<GenericId<"_scheduled_functions">> {
    return await this.scheduler.runAfter(
      0,
      makeFunctionReference<"mutation", Wake & { rest?: Wake[] }, null>(`${MODULE}:run`),
      job,
    );
  }
}

/** {@link Versioned} */
export function entryOf(row: GenericDocument | null, name: string): Version | undefined {
  return Embedded.decode(row).version(name);
}

export function valueOf(row: GenericDocument | null, name: string, kind: Kind): Value {
  const value: Value | undefined = row?.[name];
  return value ?? emptyValue(kind) ?? null;
}

/** {@link Capability} */
export function disclosedOf(row: GenericDocument | null, name: string, kind?: Kind): string {
  return digest(kind === undefined ? (row?.[name] ?? null) : valueOf(row, name, kind));
}

/** {@link Removed} */
export function shows(
  row: GenericDocument | null,
  name: string,
  kind: Kind,
  value: Value,
): boolean {
  return row?.[name] !== undefined || !equalValues(value, emptyValue(kind) ?? null);
}
