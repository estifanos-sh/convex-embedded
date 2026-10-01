import type { JSONValue } from "convex/values";

import { Pointer } from "../lib/pointer";
import { validatorIdValues } from "../schema/id";
import type { RuntimeStorageReader, StoredDoc, TableDef } from "../storage/types";
import { owner } from "./doc";
import { Value } from "./value";

/**
 * What a device read names as the deployment holds it: each id its table's validator types bound
 * to the hosted id the store maps it to. A push's witnesses hash and bound reads through it, since
 * the deployment compares them with its own rows (AGENTS.md, "References"). An id with no hosted
 * mapping yet stays the device's.
 */
export class Hosting {
  private readonly ids = new Map<string, Promise<string | undefined>>();

  constructor(
    private readonly store: Pick<RuntimeStorageReader, "id">,
    private readonly schema: ReadonlyMap<string, TableDef>,
  ) {}

  async row(table: string, row: StoredDoc | null): Promise<StoredDoc | null> {
    const document = this.schema.get(table)?.document;
    if (document === undefined || row === null) return row;
    let image: StoredDoc | undefined;
    for (const { path, table: target, id } of validatorIdValues(document, row)) {
      const hosted = await this.id(target, id);
      if (hosted === undefined) continue;
      image ??= Value.clone(row);
      Pointer.write(image, path, hosted);
    }
    return image ?? row;
  }

  /** An index bound on `field` (a dotted path) of `table`, as the deployment's index reads it. */
  async value(table: string, field: string, value: JSONValue): Promise<JSONValue> {
    const document = this.schema.get(table)?.document;
    if (document === undefined || typeof value !== "string") return value;
    const nested = field
      .split(".")
      .reduceRight<unknown>((child, segment) => ({ [segment]: child }), value);
    const [reference] = validatorIdValues(document, nested);
    if (reference === undefined) return value;
    return (await this.id(reference.table, value)) ?? value;
  }

  private id(table: string, id: string): Promise<string | undefined> {
    if (owner(id) === undefined) return Promise.resolve(undefined);
    const key = `${table}\0${id}`;
    let loading = this.ids.get(key);
    if (loading === undefined) {
      loading = this.store.id
        .read(table, id)
        .then((mapping) =>
          mapping === undefined || mapping.mapping === "local" ? undefined : mapping.convexId,
        );
      this.ids.set(key, loading);
    }
    return loading;
  }
}
