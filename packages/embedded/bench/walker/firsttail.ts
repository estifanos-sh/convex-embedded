import type { Value } from "convex/values";

import { type Cut } from "../../src/component/sequenced/cut";
import { Handed } from "../../src/component/sequenced/handed";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import type { Kind } from "../../src/sequence/schema";
import { Bases, type RecordField } from "../../src/server/bases";
import { DEVICE, REF } from "./walked";
import type { Runs } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Runs}: the tail a run's first record, which does not render, carries into its push. */
export class FirstTail {
  static async sent(
    kind: Kind,
    stored: Value | undefined,
    walked: { readonly rendered?: Cut[]; readonly tail?: Tailed },
  ): Promise<Tailed | undefined> {
    const named: RecordField = {
      table: "notes",
      rowId: "notes:1",
      field: "text",
      ref: REF,
      after: new ArrayBuffer(0),
      ranged: false,
    };
    const ctx = { meta: { getSnapshotTs: () => 1n } };
    const installation = {
      component: { fields: { view: "view" } },
      kinds: new Map([["notes", new Map([["text", kind]])]]),
    };
    const stubs: object = { ctx, installation };
    const row = { _id: "notes:1", _creationTime: 0, text: stored ?? null };
    const bases = new Bases(
      Reflect.get(stubs, "ctx"),
      Reflect.get(stubs, "installation"),
      [named],
      [],
      new Set(),
      async (_table, _field, value) => value,
      (_table, _field, value) => ({ value, ids: [] }),
      () => undefined,
      async () => row,
      [],
      [],
      {
        rows: [],
        seen: [
          {
            field: REF,
            view: {
              tail: walked.tail ?? new Handed().wire,
              started: true,
              cuts: [],
              through: [],
              ...(walked.rendered === undefined ? {} : { rendered: walked.rendered }),
              full: false,
              unstated: false,
              lagged: false,
              below: false,
            },
          },
        ],
        behind: false,
      },
    );
    await bases.based("notes", "notes:1", "text", row);
    const [held] = bases.tails(() => "notes:1");
    return held === undefined ? undefined : Tail.slim(held.tail, DEVICE.hex);
  }
}
