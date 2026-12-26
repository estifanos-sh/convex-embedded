import componentSchema from "../component/schema";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { canonicalText } from "../lib/hash";
import type { StoreSchema } from "../storage/types";
import { EmbeddedSchema, type StoreTables } from "./define";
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
    const physical = component.map((table) => ({ ...table, name: `__e_${table.name}` }));
    const tables = [...application.tables, ...physical];
    this.hash = Hex.encode(new Hasher(Domain.SCHEMA).text(canonicalText({ tables })).finish());
    this.tables = tables;
  }
}
