/**
 * Own runs expire at the floor (`docs/spec/fields/conflicts.yaml`, Expiry): a writer places two
 * items in a sibling list and stops, another writes there every round after, and once the floor
 * passes the first writer's records the head's version, read whole, holds none of its own runs
 * (`Order.own`). A sweep that expired only the writers holding overrides or marks kept them for
 * good, one entry a writer and sibling list it last wrote.
 */
import type { Value } from "convex/values";

import { Kinds } from "../../src/component/sequenced/kinds";
import type { MutationCtx } from "../../src/component/server";
import { Values } from "../../src/sequence/values";
import { Kinds3 } from "./composite";
import { named } from "./kinds";
import { PagedParity } from "./paged";

const FIELD = "kinds|k1|value";

export class OwnExpiry {
  /** The first writer's own runs at the head after each of `rounds` rounds of the second's. */
  static async run(this: void, name: string, rounds: number): Promise<Record<string, unknown>> {
    const kind = named(name);
    if (kind === undefined) throw new Error(`no kind ${name}`);
    const simulation = new Kinds3(name, kind, 2);
    const add = (value: Value): Value => [
      ...Values.items(value),
      name === "tree" ? { children: [] } : { n: 0 },
    ];
    const round = async (w: number): Promise<void> => {
      simulation.write(w, add);
      await simulation.push(w, 0);
      await simulation.sequence();
      for (const at of simulation.devices.keys()) simulation.learn(at);
      await simulation.pins();
    };
    await simulation.start();
    await round(0);
    await round(0);
    const first = simulation.devices[0]?.writer;
    if (first === undefined) throw new Error("no first writer");
    const own: number[] = [];
    for (let at = 0; at < rounds; at++) {
      await round(1);
      const { result } = await simulation.deployment.run("own", async (ctx: MutationCtx) => {
        const doc = await ctx.db
          .query("heads")
          .withIndex("by_field", (q) => q.eq("field", FIELD))
          .unique();
        if (doc === null) throw new Error("no head");
        const { field } = await PagedParity.whole(ctx.db, FIELD, kind, Kinds.head(doc));
        return field
          .list([])
          .siblings()
          .reduce((sum, sibling) => sum + sibling.order.own.of(first).length, 0);
      });
      own.push(result);
    }
    return { kind: name, rounds, own, agreed: own.at(-1) === 0 };
  }
}
