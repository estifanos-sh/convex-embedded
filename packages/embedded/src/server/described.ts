import type { Asked } from "./asked";
import type { GenericDataModel, GenericDatabaseReader } from "convex/server";
import type { Rows } from "../../../../docs/spec/files/hosted.yaml";

type System = GenericDatabaseReader<GenericDataModel>["system"];

/** {@link Rows} */
export class Described implements System {
  constructor(
    private readonly system: System,
    private readonly asked: Asked,
  ) {}

  readonly query: System["query"] = (table) => this.system.query(table);

  readonly normalizeId: System["normalizeId"] = (table, id) => this.system.normalizeId(table, id);

  readonly get: System["get"] = async (...address: Parameters<System["get"]>) => {
    const document = await this.system.get(...address);
    const id = String(address.at(-1));
    const table = address.length === 1 ? undefined : address[0];
    if ((table ?? "_storage") === "_storage") {
      const storageId = this.normalizeId("_storage", id);
      if (storageId !== null) this.asked.document(storageId, document);
    }
    return document;
  };
}
