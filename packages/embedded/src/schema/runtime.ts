import componentSchema from "../component/schema";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { canonicalText } from "../lib/hash";
import type { StoreSchema } from "../storage/types";
import { EmbeddedSchema, ensurePhysicalIdentifiers, type StoreTables } from "./define";
import type { Derived } from "../../../../docs/spec/runtime/schema.yaml";

/** {@link Derived} */
export class RuntimeSchema implements StoreSchema {
  readonly hash: string;
  readonly tables: StoreSchema["tables"];

  constructor(application: StoreTables) {
    const { tables: component } = new EmbeddedSchema(
      componentSchema.tables,
      undefined,
      "replicated",
    ).analysis.storeSchema;
    const physical = component.map((table) => {
      const indexed = new Set(table.indexes.flatMap((index) => index.columns ?? index.fields));
      const renamed = {
        ...table,
        columns: table.columns.filter((column) => indexed.has(column.name)),
        name: `__e_${table.name}`,
      };
      ensurePhysicalIdentifiers(renamed);
      return renamed;
    });
    const tables = [...application.tables, ...physical];
    this.hash = Hex.encode(new Hasher(Domain.SCHEMA).text(canonicalText({ tables })).finish());
    this.tables = tables;
  }
}
