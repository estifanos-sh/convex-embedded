import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { commit } from "../../src/component/protocol";
import { create as revisionCreate, restore as revisionRestore } from "../../src/component/rev";
import { bytesHash } from "../../src/lib/hash";
import { Update } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Staged } from "../../src/runtime/transaction";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { commitContext, commitRequest } from "../testkit/commit";
import { database } from "../testkit/database";
import { branded } from "../testkit/id";
import { history, settings, type Kind } from "../testkit/merge/history";
import { finalLineage } from "../testkit/merge/lineage";
import { carried, code } from "../testkit/merge/verdict";
import { nativeModule, openNativeStore } from "../testkit/native";
import * as fn from "../testkit/registered";
import { temporaryPath as tmp } from "../testkit/runtime";
import { at, text } from "../testkit/value";

/**
 * A revision restore reinstates only a consistent cut of history its field admitted: every group
 * of the snapshot byte-identical to one the field holds at the snapshot's one epoch, and every
 * group any of its contexts names present. The hosted component judges against the groups it
 * admitted, a device against the groups it holds, and both give any carried snapshot one verdict.
 */

const SNAPSHOTS = ["prefix", "unheld", "forged", "epoch", "mixed", "omitted"] as const;
type Snapshot = (typeof SNAPSHOTS)[number];

/** What each snapshot's law decides, where it decides one; `omitted` is closed or it is not. */
const LAW: Record<Snapshot, string | undefined> = {
  prefix: "admitted",
  unheld: "unadmitted",
  forged: "duplicateIdentity",
  epoch: "unadmitted",
  mixed: "foreignEpoch",
  omitted: undefined,
};

/** The prelude offset of a frame's context root: `declaredBytes 4 || groupId 24 || epoch 8`. */
const ROOT_AT = 36;

const container = (frames: readonly Uint8Array[]): Uint8Array<ArrayBuffer> => {
  const out = new Uint8Array(frames.reduce((total, frame) => total + 4 + frame.length, 0));
  let offset = 0;
  for (const frame of frames) {
    new DataView(out.buffer).setUint32(offset, frame.length, false);
    out.set(frame, offset + 4);
    offset += 4 + frame.length;
  }
  return out;
};

const rekeyed = (frame: Uint8Array, epoch: bigint): Uint8Array => Update.decode(frame).rekey(epoch);

/** The snapshot `shape` makes of `held`, the frames the field holds, and `next`, one it does not. */
function snapshot(
  shape: Snapshot,
  held: readonly Uint8Array[],
  next: Uint8Array | undefined,
  pick: number,
): Uint8Array[] | undefined {
  const at = pick % held.length;
  switch (shape) {
    case "prefix":
      return held.slice(0, at + 1);
    case "unheld":
      return next === undefined ? undefined : [...held, next];
    case "forged": {
      const forged = held.map((frame) => frame.slice());
      forged[at]![ROOT_AT] ^= 0xff;
      return forged;
    }
    case "epoch":
      return held.map((frame) => rekeyed(frame, 3n));
    case "mixed":
      return held.length < 2 ? undefined : [...held.slice(0, -1), rekeyed(held.at(-1)!, 3n)];
    case "omitted":
      return held.length < 2 ? undefined : held.filter((_, index) => index !== at);
  }
}

type Verdict = string;

/** The hosted component holding `held` restores `shape`'s snapshot of it. */
async function hosted(
  kind: Kind,
  frames: { accepted: readonly string[]; next?: string },
  shape: Snapshot,
  pick: number,
): Promise<Verdict | undefined> {
  const lineage = await finalLineage("documents", "documents:1", "body");
  const shifted = carried(
    { field: kind, accepted: frames.accepted, attempt: frames.next ? [frames.next] : [] },
    lineage,
  );
  const store = database({});
  const ctx = commitContext(store);
  let sequence = 0;
  for (const frame of shifted.accepted) {
    sequence += 1;
    const payload = frame.slice().buffer;
    const hash = await bytesHash(payload);
    const effect = {
      effectId: `effect:${sequence}`,
      actorId: hex(frame.subarray(4, 20)),
      table: "documents",
      rowId: "documents:1",
      field: "body",
      kind,
      paged: false,
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
    try {
      await store.transaction(() =>
        fn.invoke(commit, ctx, { request: commitRequest([effect], [], sequence) }),
      );
    } catch {
      return undefined;
    }
  }
  const carriedSnapshot = snapshot(shape, shifted.accepted, shifted.attempt[0], pick);
  if (carriedSnapshot === undefined) return undefined;
  const bytes = container(carriedSnapshot);
  const revision = await fn.invoke(
    revisionCreate,
    { db: store.db },
    {
      table: "documents",
      rowId: "documents:1",
      deleted: false,
      snapshots: [{ field: "body", kind, bytes: bytes.buffer, hash: await bytesHash(bytes) }],
    },
  );
  return await store
    .transaction(() =>
      fn.invoke(
        revisionRestore,
        { db: store.db, scheduler: { runAfter: async () => undefined } },
        { table: "documents", rowId: "documents:1", revId: text(at(revision, "revId")) },
      ),
    )
    .then(
      () => "admitted",
      (error: unknown) => code(error) ?? `untyped: ${String(error)}`,
    );
}

const schema: StoreSchema = {
  hash: "4".repeat(64),
  tables: [
    {
      name: "roots",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "doc", kind: "doc", projection: { type: "object", value: {} } },
        { field: "text", kind: "text" },
        { field: "count", kind: "count" },
        { field: "set", kind: "set", member: { type: "any" } },
      ],
    },
  ],
};

/** A device holding `held` on a row the deployment knows as `roots:name` restores the snapshot. */
async function device(
  kind: Kind,
  frames: { accepted: readonly string[]; next?: string },
  shape: Snapshot,
  pick: number,
): Promise<Verdict | undefined> {
  const name = `restore_${Math.random().toString(36).slice(2)}`;
  const lineage = await finalLineage("roots", `roots:${name}`, kind);
  const shifted = carried(
    { field: kind, accepted: frames.accepted, attempt: frames.next ? [frames.next] : [] },
    lineage,
  );
  const store: Store<NativeStore> = await openNativeStore(
    nativeModule().Store,
    tmp(`native_${name}.db`),
  );
  try {
    await store.setup(schema);
    const rowId = "roots|000000000000400080000000000000a1";
    await store.commit({
      deletes: [],
      docWrites: [{ table: "roots", id: rowId, data: {}, cols: {}, creationTime: 1 }],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: `roots:${name}`,
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    for (const frame of shifted.accepted) {
      const staged = new Staged();
      const writer = new Writer(store, tables(schema), new Ids(), staged);
      try {
        await writer.field.merge("roots", branded("roots", rowId), kind, {
          update: frame.slice().buffer,
        });
        await store.commit(staged.batch());
      } catch {
        return undefined;
      }
    }
    const carriedSnapshot = snapshot(shape, shifted.accepted, shifted.attempt[0], pick);
    if (carriedSnapshot === undefined) return undefined;
    const bytes = container(carriedSnapshot);
    return await store
      .commit({
        deletes: [],
        docWrites: [],
        mergeRestores: [
          {
            table: "roots",
            id: rowId,
            field: kind,
            kind,
            bytes: bytes.buffer,
            hash: await bytesHash(bytes),
          },
        ],
      })
      .then(
        () => "admitted",
        (error: unknown) =>
          code(error) ?? /refused (\w+)$/.exec(String(error))?.[1] ?? `untyped: ${String(error)}`,
      );
  } finally {
    await store.close();
  }
}

describe("restore authority", () => {
  test("the device and the component give any drawn snapshot the verdict its law decides", async () => {
    const seen = new Map<string, number>();
    await hegel.testAsync(async (tc) => {
      const { kind, frames } = history(tc);
      if (frames.length === 0) return;
      const split = tc.draw(gs.integers({ minValue: 1, maxValue: frames.length }));
      const shape = tc.draw(gs.sampledFrom(SNAPSHOTS));
      const pick = tc.draw(gs.integers({ minValue: 0, maxValue: 64 }));
      const next = frames[split];
      const drawn = {
        accepted: frames.slice(0, split).map((frame) => hex(frame)),
        ...(next === undefined ? {} : { next: hex(next) }),
      };
      const component = await hosted(kind, drawn, shape, pick);
      const replica = await device(kind, drawn, shape, pick);
      if (component === undefined || replica === undefined) return;
      seen.set(`${shape}:${component}`, (seen.get(`${shape}:${component}`) ?? 0) + 1);
      expect({ shape, device: replica }).toEqual({ shape, device: component });
      const decided = LAW[shape];
      expect({ shape, verdict: component }).toEqual({
        shape,
        verdict: decided ?? (component === "admitted" ? "admitted" : "unknownDependency"),
      });
    }, settings(48));
    expect([...seen.keys()].map((key) => key.split(":")[0])).toEqual(
      expect.arrayContaining(["prefix", "unheld", "forged", "epoch", "mixed"]),
    );
  }, 600_000);
});
