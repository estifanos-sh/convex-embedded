import {
  createFunctionHandle,
  type GenericDataModel,
  type GenericDocument,
  type GenericMutationCtx,
  makeFunctionReference,
} from "convex/server";
import type { Value } from "convex/values";

import { digest, type Version } from "../component/chunked/version";
import type { Handles } from "../component/handles";
import { LIMITS } from "../lib/limits";
import { Embedded } from "../schema/embedded";
import { type Kind, emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Transport } from "./transport";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Folded, Minted } from "../../../../docs/spec/sync/reset.md";
import type { Deployment } from "../../../../docs/engineering/size.yaml";
import type { Uncharged } from "../../../../docs/spec/runtime/meta.yaml";
import type { Versioned } from "../../../../docs/spec/runtime/schema.yaml";

const MODULE = `${Transport.MODULE}/_settle`;

/** {@link Deployment} */
export class Settles {
  static readonly MODULE = MODULE;
  static readonly ROWS = makeFunctionReference<
    "query",
    { rows: { table: string; id: string }[]; standing?: true },
    { rows: (GenericDocument | null)[]; at: bigint }
  >(`${MODULE}:rows`);

  static readonly LOADS = makeFunctionReference<"mutation", { target: string }, number>(
    `${MODULE}:loads`,
  );

  constructor(private readonly ctx: Pick<GenericMutationCtx<GenericDataModel>, "runQuery">) {}

  /** {@link Uncharged} */
  async read(
    rows: readonly { table: string; id: string }[],
    standing?: true,
  ): Promise<{ rows: (GenericDocument | null)[]; at: bigint }> {
    const page = async (from: number) =>
      await this.ctx.runQuery(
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
  async handles(): Promise<Handles> {
    const handle = async (name: keyof Handles): Promise<string> =>
      await createFunctionHandle(makeFunctionReference<"mutation">(`${MODULE}:${name}`));
    return { remint: await handle("remint") };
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
