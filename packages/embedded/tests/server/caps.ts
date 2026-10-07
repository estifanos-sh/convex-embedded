import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { concat, hex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { ACTOR, OTHER, frame, operationId } from "../testkit/merge/group";
import { settings } from "../testkit/merge/history";
import { FIELDS, Wide } from "../testkit/wide";

vi.setConfig({ testTimeout: 600_000 });

// Scheduled folds and images run only when a case runs them.
beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

/**
 * The bounds a write meets are Convex's own, where they apply, and nothing else (AGENTS.md,
 * "One clean path"): no limit stands in for work a bounded algorithm already bounds.
 */

const encoder = new TextEncoder();

/** One effect inserting `scalars` characters into a text, in insertions of at most `CHUNK`. */
async function typed(at: Address, actor: Uint8Array, scalars: number): Promise<MergeEffect> {
  const CHUNK = 60_000;
  const operations: AuthoredOperation[] = [];
  for (let start = 0; start < scalars; start += CHUNK) {
    const length = Math.min(CHUNK, scalars - start);
    const previous = operations.at(-1);
    const after =
      previous?.type === "textInsert"
        ? concat(
            operationId(actor, 0n, operations.length - 1),
            Uint8Array.of(...u16(previous.text.length - 1)),
          )
        : null;
    operations.push({
      type: "textInsert",
      address: null,
      after,
      text: encoder.encode("a".repeat(length)),
    });
  }
  const payload = frame(actor, 0n, [], operations).bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `${at.field}:${hex(actor)}`,
    actorId: hex(actor),
    ...at,
    kind: "text",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

function u16(value: number): [number, number] {
  return [value >> 8, value & 0xff];
}

/**
 * An effect is one Convex document, so it holds at most 1 MiB; a commit is bounded by Convex's
 * transaction, not by the sum of its effects. One mutation writing two collaborative fields of
 * more than half a MiB each applies, as a mutation writing two such plain rows would.
 */
test("a commit's merge effects are bounded one at a time, never by their sum", async () => {
  await hegel.testAsync(async (tc) => {
    const host = new Host();
    const sizes = [0, 1].map(() => tc.draw(gs.integers({ minValue: 530_000, maxValue: 600_000 })));
    const effects = [
      await typed(
        { table: "documents", rowId: "documents:caps", field: "title" },
        ACTOR,
        sizes[0] ?? 0,
      ),
      await typed(
        { table: "documents", rowId: "documents:caps", field: "body" },
        OTHER,
        sizes[1] ?? 0,
      ),
    ];
    expect(effects.reduce((total, effect) => total + effect.payload.byteLength, 0)).toBeGreaterThan(
      1_048_576,
    );
    const pushed = await host.push(effects);
    expect(pushed.result.outcome).toBe("applied");
  }, settings(2));
});

/** `writers` actors, each adding one to the same count in one commit. */
async function counted(writers: number): Promise<MergeEffect[]> {
  const at = { table: "documents", rowId: "documents:caps", field: "votes" };
  return await Promise.all(
    Array.from({ length: writers }, async (_, index) => {
      const actor = new Uint8Array(16).fill(0x44);
      new DataView(actor.buffer).setUint32(12, index + 1);
      const payload = frame(
        actor,
        0n,
        [],
        [{ type: "countAdd", address: null, delta: 1n }],
      ).bytes.slice().buffer;
      const hash = await bytesHash(payload);
      return {
        effectId: `votes:${index}`,
        actorId: hex(actor),
        ...at,
        kind: "count" as const,
        payload,
        hash,
        intent: { op: "merge" as const, updateHash: hash },
      };
    }),
  );
}

/**
 * One commit names at most 128 writers, as many as one materialization reads fields: a commit
 * of 128 concurrent writers of one field applies, and one of 129 is refused typed.
 */
test("a commit names at most 128 writers", async () => {
  await hegel.testAsync(async (tc) => {
    const writers = tc.draw(gs.integers({ minValue: 127, maxValue: 129 }));
    const pushed = new Host().push(await counted(writers));
    if (writers <= 128) expect((await pushed).result.outcome).toBe("applied");
    else
      await expect(pushed).rejects.toSatisfy(
        (error: unknown) =>
          error instanceof ConvexError &&
          (error.data as { code?: unknown }).code === "EMBEDDED_INVALID_ARGUMENT",
      );
  }, settings(6));
});

/**
 * A row holds as many collaborative fields as Convex lets a document hold (1,024): one written
 * past a materialization's 128 fields renders each into its row's copy, reads back, and deletes,
 * detaching every field.
 */
test("a row of more collaborative fields than a read takes writes, renders and deletes whole", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 65, maxValue: FIELDS }));
    const wide = new Wide();
    const id = await wide.mutation<string>("create", {});
    await wide.mutation("bump", { id, count });
    const row = await wide.row(id);
    // A field no group reached keeps no copy: it reads as its kind's empty value.
    for (let at = 0; at < FIELDS; at += 1) expect(row?.[`f${at}`] ?? 0).toBe(at < count ? 1 : 0);
    expect(await wide.rendered(id, `f${count - 1}`)).toBe(1);
    await wide.mutation("remove", { id });
    expect(await wide.row(id)).toBeNull();
  }, settings(4));
});
