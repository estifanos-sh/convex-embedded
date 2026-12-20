import type { GenericDocument } from "convex/server";
import type { Value } from "convex/values";

import { Host } from "../component/chunked/hosted";
import { Lineage } from "../component/sequenced/lineage";
import { HeldKind } from "./held";
import { Veiled } from "./veiled";
import type { Installation } from "./installation";
import { entryOf, valueOf } from "./settles";
import type { Hosted } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hosted} */
export class Views {
  readonly #viewed = new Map<string, Value>();

  constructor(private readonly installation: Pick<Installation, "kinds">) {}

  async read(
    table: string,
    rows: readonly GenericDocument[],
  ): Promise<Map<string, Map<string, Value>>> {
    const held = [...(this.installation.kinds.get(table) ?? [])].flatMap(([name, declared]) => {
      const kind = HeldKind.decode(declared);
      return kind === undefined || kind.kind === "text" ? [] : [{ name, kind }];
    });
    const out = new Map<string, Map<string, Value>>();
    for (const row of rows) {
      const rowId = typeof row._id === "string" ? row._id : "";
      for (const { name, kind } of held) {
        if (Veiled.decode(row[name]) !== undefined || entryOf(row, name) !== undefined) continue;
        const field = Lineage.ref(table, rowId, name);
        const viewed =
          this.#viewed.get(field) ?? (await Host.fresh(field, kind, valueOf(row, name, kind)));
        this.#viewed.set(field, viewed);
        const fields = out.get(rowId) ?? new Map<string, Value>();
        fields.set(name, viewed);
        out.set(rowId, fields);
      }
    }
    return out;
  }
}
