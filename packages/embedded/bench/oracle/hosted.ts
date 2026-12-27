import type { GenericValidator, Value } from "convex/values";

import { Lineage } from "../../src/component/sequenced/lineage";
import { emptyValue, type Kind } from "../../src/sequence/schema";
import { equalValues } from "../../src/sequence/values";
import { App, Sheet } from "./app";
import { Registry } from "./registry";
import { Versions } from "./store";

const NAME = "body";

/** docs/spec/fields/log.yaml, Hosted: one row's collaborative field as hosted mutations and plain
 * writes reach it. */
export class Hosted {
  private constructor(
    readonly store: Versions,
    readonly kind: Kind,
    private readonly registry: Registry,
    private readonly id: string,
  ) {}

  static async open(this: void, body: GenericValidator): Promise<Hosted> {
    const store = new Versions(undefined, new Map([[App.TABLE, App.NUMBER]]));
    const registry = new Registry(store);
    const sheet = new Sheet({ [NAME]: body });
    sheet.register(registry);
    const kind = sheet.kind(NAME);
    const id = await store.write(
      async (ctx) => await ctx.app.insert(App.TABLE, { [NAME]: emptyValue(kind) ?? null }),
    );
    return new Hosted(store, kind, registry, id);
  }

  /** The row's field as a device names it. */
  get field(): string {
    return Lineage.ref(App.TABLE, this.id, NAME);
  }

  get value(): Value {
    const doc = this.store.docs(this.store.scoped(App.TABLE)).find(({ _id }) => _id === this.id);
    return Registry.value(doc?.[NAME]);
  }

  /** `written` over the row by a hosted mutation; what the row holds where it is not that. */
  async write(written: Value): Promise<Value | undefined> {
    await this.registry.mutation(`${App.TABLE}:write`, { id: this.id, value: written, how: "as" });
    const shown = this.value;
    return equalValues(shown, written) ? undefined : shown;
  }

  /** `value` written outside the replicated functions. */
  async plain(value: Value): Promise<void> {
    await this.store.write(
      async (ctx) => await ctx.app.patch(App.TABLE, this.id, { [NAME]: value }),
    );
  }
}
