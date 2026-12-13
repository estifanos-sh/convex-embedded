import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";
import type { Value } from "convex/values";

import type { Viewed } from "../component/chunked/hosted";
import { Lineage } from "../component/sequenced/lineage";
import type { Kind } from "../sequence/schema";
import { HeldKind } from "./held";
import { Veiled } from "./veiled";
import type { Installation } from "./installation";
import { valueOf } from "./settles";
import type { Hosted } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hosted} */
export class Views {
  readonly #viewed = new Map<string, Viewed>();

  constructor(
    private readonly ctx: Pick<GenericMutationCtx<GenericDataModel>, "runQuery">,
    private readonly installation: Pick<Installation, "component" | "kinds">,
  ) {}

  async read(
    table: string,
    rows: readonly GenericDocument[],
  ): Promise<Map<string, Map<string, Value>>> {
    const held = [...(this.installation.kinds.get(table) ?? [])].flatMap(([name, declared]) => {
      const kind = HeldKind.decode(declared);
      return kind === undefined ? [] : [{ name, kind }];
    });
    const asked: { field: string; kind: Kind; value: Value }[] = [];
    for (const row of rows) {
      const rowId = typeof row._id === "string" ? row._id : "";
      for (const { name, kind } of held) {
        if (Veiled.decode(row[name]) !== undefined) continue;
        const field = Lineage.ref(table, rowId, name);
        if (!this.#viewed.has(field)) asked.push({ field, kind, value: valueOf(row, name, kind) });
      }
    }
    if (asked.length > 0) {
      const answers = await this.ctx.runQuery(
        this.installation.component.chunks.hostedView,
        { fields: asked.map(({ field, kind, value }) => ({ field, kind, value })) },
        { useStaleSnapshot: true },
      );
      for (const [at, { field }] of asked.entries()) {
        const answer = answers[at];
        if (answer !== undefined) this.#viewed.set(field, answer);
      }
    }
    const out = new Map<string, Map<string, Value>>();
    for (const row of rows) {
      const rowId = typeof row._id === "string" ? row._id : "";
      for (const { name } of held) {
        if (Veiled.decode(row[name]) !== undefined) continue;
        const viewed = this.#viewed.get(Lineage.ref(table, rowId, name));
        if (viewed?.value === undefined) continue;
        const fields = out.get(rowId) ?? new Map<string, Value>();
        fields.set(name, viewed.value);
        out.set(rowId, fields);
      }
    }
    return out;
  }

  seen(field: string): number | undefined {
    return this.#viewed.get(field)?.counter;
  }
}
