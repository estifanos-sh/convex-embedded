import type { Value } from "convex/values";

import { Lineage } from "../../src/component/sequenced/lineage";
import { emptyValue, type Kind } from "../../src/sequence/schema";
import { Deployment } from "./deployment";
import { Versions } from "./store";

/** docs/spec/fields/log.yaml, Hosted: one row's collaborative field as plain writes reach it. */
export class Hosted {
  readonly store = new Versions();
  readonly #deployment: Deployment;
  #entry: unknown;
  value: Value;

  constructor(private readonly kind: Kind) {
    this.#deployment = new Deployment(this.store, "notes", ["body"], kind);
    this.value = emptyValue(kind) ?? null;
  }

  /** `written` over the row; what the field shows where it is not that. */
  async write(written: Value): Promise<Value | undefined> {
    const [table, name, rowId] = ["notes", "body", "notes:1"];
    const out: unknown = await this.store.write(
      async (ctx) =>
        await this.#deployment.hosted(ctx, this.store.now, {
          field: Lineage.ref(table, rowId, name),
          table,
          rowId,
          name,
          kind: this.kind,
          value: this.value,
          rest: 0,
          ...(this.#entry === undefined ? {} : { entry: this.#entry }),
          written,
          framed: { row: { table, id: rowId }, base: 0, versions: 0, stored: 0 },
        }),
    );
    const folded: unknown = Reflect.get(Object(out), "folded");
    const shown: unknown = Reflect.get(Object(folded), "value");
    this.value = (shown as Value | undefined) ?? written;
    if (Reflect.get(Object(folded), "entered") === true)
      this.#entry = Reflect.get(Object(folded), "version");
    return shown === undefined || shown === written ? undefined : (shown as Value);
  }
}
