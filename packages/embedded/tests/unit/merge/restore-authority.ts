import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { commit, materialize } from "../../../src/component/protocol";
import { create as revisionCreate, restore as revisionRestore } from "../../../src/component/rev";
import { bytesHash } from "../../../src/lib/hash";
import { Context } from "../../../src/merge/clock";
import { unhex } from "../../../src/merge/identity";
import { commitContext, commitRequest, type CommitEffect } from "../../testkit/commit";
import { database } from "../../testkit/database";
import { GroupAuthor } from "../../testkit/merge/author";
import { finalLineage } from "../../testkit/merge/lineage";
import * as fn from "../../testkit/registered";
import { at, text } from "../../testkit/value";

/**
 * A restore publishes a new epoch from a revision's snapshot. Its groups must be exactly groups this
 * field already admitted, byte for byte, with every causal predecessor present: a snapshot is
 * carried by whoever created the revision, so it proves nothing by itself.
 */

const ALICE = "000000000000000000000000000000a1";
const BOB = "000000000000000000000000000000b2";
type Leaf = { actorId: string; counter: bigint; height: bigint };

const LINEAGE: Record<string, Uint8Array> = {
  "documents:1": await finalLineage("documents", "documents:1", "body"),
  "documents:2": await finalLineage("documents", "documents:2", "body"),
};

const frame = (input: {
  rowId?: string;
  actorId: string;
  counter: bigint;
  context?: readonly Leaf[];
  key?: string;
  value?: string;
  epoch?: bigint;
}): Uint8Array => {
  const epoch = input.epoch ?? 0n;
  const context = (input.context ?? []).map((leaf) => ({
    actor: unhex(leaf.actorId),
    counter: leaf.counter,
    height: leaf.height,
  }));
  const lineage = LINEAGE[input.rowId ?? "documents:1"];
  const groupId = new Uint8Array(24);
  groupId.set(unhex(input.actorId));
  new DataView(groupId.buffer).setBigUint64(16, input.counter, false);
  const author = new GroupAuthor(
    {
      groupId,
      epoch,
      authorContextRoot: unhex(new Context(context).root(epoch, lineage)),
      lineage,
      authorContext: context,
    },
    "map",
  );
  author.mapAssign(null, input.key ?? `k${input.counter}`, {
    kind: "string",
    value: input.value ?? "v",
  });
  return new Uint8Array(author.finish().bytes);
};

const effect = async (
  bytes: Uint8Array,
  index: number,
  rowId = "documents:1",
): Promise<CommitEffect> => {
  const payload = bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `effect:${rowId}:${index}`,
    actorId: Array.from(bytes.subarray(4, 20), (byte) => byte.toString(16).padStart(2, "0")).join(
      "",
    ),
    table: "documents",
    rowId,
    field: "body",
    kind: "doc",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
};

const checkpoint = (frames: readonly Uint8Array[]): Uint8Array<ArrayBuffer> => {
  const out = new Uint8Array(frames.reduce((total, one) => total + 4 + one.length, 0));
  let offset = 0;
  for (const one of frames) {
    new DataView(out.buffer).setUint32(offset, one.length, false);
    out.set(one, offset + 4);
    offset += 4 + one.length;
  }
  return out;
};

class Host {
  readonly store = database({});
  readonly ctx = commitContext(this.store);
  #sequence = 0;

  async push(bytes: Uint8Array, rowId = "documents:1"): Promise<void> {
    this.#sequence += 1;
    const sent = await effect(bytes, this.#sequence, rowId);
    await this.store.transaction(() =>
      fn.invoke(commit, this.ctx, { request: commitRequest([sent], [], this.#sequence) }),
    );
  }

  /** A savepoint the component folds from the row's live field. */
  async savepoint(): Promise<string> {
    const revision = await fn.invoke(
      revisionCreate,
      { db: this.store.db, scheduler: { runAfter: async () => undefined } },
      { table: "documents", rowId: "documents:1", deleted: false },
    );
    return text(at(revision, "revId"));
  }

  /** A savepoint whose snapshot the caller carries. */
  async carried(frames: readonly Uint8Array[]): Promise<string> {
    const snapshot = checkpoint(frames);
    const revision = await fn.invoke(
      revisionCreate,
      { db: this.store.db, scheduler: { runAfter: async () => undefined } },
      {
        table: "documents",
        rowId: "documents:1",
        deleted: false,
        snapshots: [
          { field: "body", kind: "doc", bytes: snapshot.buffer, hash: await bytesHash(snapshot) },
        ],
      },
    );
    return text(at(revision, "revId"));
  }

  async restore(revId: string): Promise<{ refusal?: string }> {
    return await this.store
      .transaction(() =>
        fn.invoke(
          revisionRestore,
          { db: this.store.db, scheduler: { runAfter: async () => undefined } },
          { table: "documents", rowId: "documents:1", revId },
        ),
      )
      .then(
        () => ({}),
        (error: unknown) => {
          if (error instanceof ConvexError && at(error.data, "code") === "EMBEDDED_INADMISSIBLE") {
            const refusal = at(error.data, "refusal");
            return { refusal: typeof refusal === "string" ? refusal : "untyped" };
          }
          return { refusal: `untyped: ${String(error)}` };
        },
      );
  }

  async value(): Promise<unknown> {
    return await fn.invoke(
      materialize,
      { db: this.store.db },
      { rows: [{ table: "documents", rowId: "documents:1", fields: ["body"] }] },
    );
  }

  epoch(): unknown {
    return this.store.table("fields").find((row) => row.rowId === "documents:1")?.epoch;
  }

  groups(): readonly Record<string, unknown>[] {
    return this.store.table("groups");
  }
}

const a0 = () => frame({ actorId: ALICE, counter: 0n, key: "a", value: "one" });
const a1 = () =>
  frame({
    actorId: ALICE,
    counter: 1n,
    context: [{ actorId: ALICE, counter: 0n, height: 1n }],
    key: "b",
    value: "two",
  });

/** The field and its indexed history are exactly as they were before a refused restore. */
async function unchanged(host: Host, attempt: () => Promise<{ refusal?: string }>) {
  const before = { value: await host.value(), epoch: host.epoch(), groups: host.groups().length };
  const outcome = await attempt();
  expect({ value: await host.value(), epoch: host.epoch(), groups: host.groups().length }).toEqual(
    before,
  );
  return outcome;
}

describe("restore proves its snapshot against admitted history", () => {
  test("a savepoint of admitted history restores its value, and its heights are the admitted ones", async () => {
    const host = new Host();
    await host.push(a0());
    await host.push(a1());
    const saved = await host.value();
    const revId = await host.savepoint();
    await host.push(
      frame({
        actorId: ALICE,
        counter: 2n,
        context: [{ actorId: ALICE, counter: 1n, height: 2n }],
        key: "c",
      }),
    );
    expect(await host.restore(revId)).toEqual({});
    expect(await host.value()).toEqual(saved);
    const restored = host.groups().filter((row) => row.epoch === 1);
    const admitted = new Map(
      host
        .groups()
        .filter((row) => row.epoch === 0)
        .map((row) => [row.groupId, row.height]),
    );
    expect(restored.map((row) => [row.groupId, row.height])).toEqual(
      restored.map((row) => [row.groupId, admitted.get(String(row.groupId))]),
    );
  });

  test("a carried snapshot of groups this field never admitted is refused atomically", async () => {
    const host = new Host();
    await host.push(frame({ actorId: BOB, counter: 0n, key: "z" }));
    const revId = await host.carried([a0(), a1()]);
    expect(await unchanged(host, () => host.restore(revId))).toEqual({ refusal: "unadmitted" });
  });

  test("an admitted identity carried with different bytes is refused", async () => {
    const host = new Host();
    await host.push(a0());
    const revId = await host.carried([
      frame({ actorId: ALICE, counter: 0n, key: "a", value: "forged" }),
    ]);
    expect(await unchanged(host, () => host.restore(revId))).toEqual({
      refusal: "duplicateIdentity",
    });
  });

  test("a snapshot omitting an admitted ancestor is refused", async () => {
    const host = new Host();
    await host.push(a0());
    await host.push(a1());
    const revId = await host.carried([a1()]);
    const outcome = await unchanged(host, () => host.restore(revId));
    expect(outcome.refusal).toBeDefined();
    expect(outcome.refusal).not.toMatch(/^untyped/);
  });

  test("a snapshot of another row's admitted history is refused", async () => {
    const host = new Host();
    await host.push(frame({ actorId: BOB, counter: 0n, key: "mine" }));
    const foreign = frame({ actorId: ALICE, counter: 0n, key: "theirs", rowId: "documents:2" });
    await host.push(foreign, "documents:2");
    const revId = await host.carried([foreign]);
    expect(await unchanged(host, () => host.restore(revId))).toEqual({ refusal: "unadmitted" });
  });

  test("actor forks and gaps carried in a snapshot are refused", async () => {
    const host = new Host();
    await host.push(a0());
    const revId = await host.carried([
      frame({ actorId: ALICE, counter: 5n, key: "fork" }),
      frame({ actorId: ALICE, counter: 99n, key: "gap" }),
    ]);
    const outcome = await unchanged(host, () => host.restore(revId));
    expect(outcome.refusal).toBeDefined();
    expect(outcome.refusal).not.toMatch(/^untyped/);
  });

  test("a snapshot mixing epochs is refused", async () => {
    const host = new Host();
    await host.push(a0());
    const revId = await host.carried([a0(), frame({ actorId: BOB, counter: 0n, epoch: 3n })]);
    const outcome = await unchanged(host, () => host.restore(revId));
    expect(outcome.refusal).toBeDefined();
    expect(outcome.refusal).not.toMatch(/^untyped/);
  });

  test("a restored epoch accepts new work standing on it and replays it idempotently", async () => {
    const host = new Host();
    await host.push(a0());
    const revId = await host.savepoint();
    expect(await host.restore(revId)).toEqual({});
    const next = frame({
      actorId: ALICE,
      counter: 1n,
      epoch: 1n,
      context: [{ actorId: ALICE, counter: 0n, height: 1n }],
      key: "after",
    });
    await host.push(next);
    await host.push(next);
    expect(
      host
        .groups()
        .filter((row) => row.epoch === 1)
        .map((row) => row.groupId),
    ).toHaveLength(2);
  });
});
