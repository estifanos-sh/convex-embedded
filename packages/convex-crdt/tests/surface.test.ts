import { describe, expect, expectTypeOf, it } from "vitest";

import {
  createTestField,
  setTestRecoveryState,
  TEST_MAX_PAGE_ITEMS,
  type AnyContainerRef,
  type ContainerId,
  type ContainerRef,
  type ElementId,
  type GroupAuthor,
  type GroupId,
  type TestScope,
} from "./support/surface.js";

describe("candidate low-level field surface", () => {
  it("keeps one schema-typed root and rejects cross-field group authors", async () => {
    const left = createTestField({ scope: "left", rootKind: "register" });
    const right = createTestField({ scope: "right", rootKind: "register" });
    expect(left.epoch).not.toBe(right.epoch);

    await expect(
      left.group.create({
        operations: (group) =>
          right.root.assign({
            group: group as never,
            value: "foreign",
          }),
      }),
    ).rejects.toThrow("another field, epoch, or callback");

    const accepted = await left.group.create({
      operations: (group) => left.root.assign({ group, value: "accepted" }),
    });
    await expect(right.group.visibility.get({ id: accepted.id as never })).rejects.toThrow(
      "group id belongs to another field",
    );
    const nextEpoch = createTestField({ scope: "left", rootKind: "register" });
    await expect(nextEpoch.group.visibility.get({ id: accepted.id })).rejects.toThrow(
      "another field, epoch",
    );
  });

  it("rejects async, thenable, nested, and visibility-reentrant author views", async () => {
    const field = createTestField({ scope: "sync", rootKind: "register" });
    let lateError: unknown;
    let invalidations = 0;
    field.subscribe({ listener: () => (invalidations += 1) });

    await expect(
      field.group.create({
        operations: (async (group: GroupAuthor<TestScope<"sync">>) => {
          await Promise.resolve();
          try {
            field.root.assign({ group, value: "too late" });
          } catch (error) {
            lateError = error;
          }
        }) as never,
      }),
    ).rejects.toThrow("must be synchronous");

    await expect(
      field.group.create({
        operations: (group) => {
          void field.group
            .create({ operations: () => field.root.assign({ group, value: "nested" }) })
            .catch(() => undefined);
          return field.root.assign({ group, value: "must not publish" });
        },
      }),
    ).rejects.toThrow("nested groups");
    await Promise.resolve();
    await Promise.resolve();
    expect(lateError).toBeInstanceOf(TypeError);
    expect(invalidations).toBe(0);

    await expect(
      field.group.create({
        operations: ((group: never) =>
          field.group.create({
            operations: () => field.root.assign({ group, value: "nested" }),
          })) as never,
      }),
    ).rejects.toThrow("must be synchronous");
    const accepted = await field.group.create({
      operations: (group) => field.root.assign({ group, value: "accepted" }),
    });
    await expect(
      field.group.create({
        operations: (group) => {
          void field.group.visibility
            .assign({ targetGroupId: accepted.id, visible: false })
            .catch(() => undefined);
          return field.root.assign({ group, value: "must not publish" });
        },
      }),
    ).rejects.toThrow("visibility assignment");

    const foreign = createTestField({ scope: "sync-foreign", rootKind: "register" });
    const foreignCreated = await foreign.group.create({
      operations: (group) => {
        const created = foreign.container.create({ group, kind: "count" });
        foreign.root.assign({ group, value: created.ref });
        return created;
      },
    });
    await expect(
      field.group.create({
        operations: (group) => {
          try {
            field.root.assign({
              group,
              value: foreignCreated.result.ref as never,
            });
          } catch {
            // A caught validation failure still poisons the complete group.
          }
          return field.root.assign({ group, value: "must not publish" });
        },
      }),
    ).rejects.toThrow("container ref");

    await expect(
      field.group.create({
        operations: (() =>
          field.group.visibility.assign({ targetGroupId: accepted.id, visible: false })) as never,
      }),
    ).rejects.toThrow("must be synchronous");
  });

  it("derives one dynamic owner publication and rolls failed creation back", async () => {
    const field = createTestField({ scope: "dynamic", rootKind: "register" });
    let unpublished: ContainerRef<TestScope<"dynamic">, "count"> | undefined;

    await expect(
      field.group.create({
        operations: (group) => {
          const created = field.container.create({ group, kind: "count" });
          unpublished = created.ref;
          created.handle.add({ group, delta: 1n });
        },
      }),
    ).rejects.toThrow("published exactly once");

    await expect(
      field.group.create({
        operations: (group) => {
          const created = field.container.create({ group, kind: "count" });
          const set = field.container.create({ group, kind: "set" });
          field.root.assign({ group, value: set.ref });
          set.handle.retract({ group, value: created.ref });
        },
      }),
    ).rejects.toThrow("published exactly once");
    expect(await field.container.get({ ref: unpublished! })).toBeNull();

    await expect(
      field.group.create({
        operations: (group) => {
          const created = field.container.create({ group, kind: "count" });
          field.root.assign({ group, value: [created.ref, created.ref] });
        },
      }),
    ).rejects.toThrow("published exactly once");

    const accepted = await field.group.create({
      operations: (group) => {
        const created = field.container.create({ group, kind: "count" });
        field.root.assign({ group, value: { counter: created.ref } });
        created.handle.add({ group, delta: 2n });
        return created;
      },
    });
    expect(Object.keys(accepted.result.ref).sort()).toEqual(["id", "kind"]);
    expect(accepted.result).toMatchObject({
      id: accepted.result.ref.id,
      operationId: expect.any(String),
    });
    expect(accepted.result.id as unknown).toBe(accepted.result.operationId);
    const found = await field.container.get({ ref: accepted.result.ref });
    expect(found?.state).toBe("active");
    if (found?.state === "active") {
      expectTypeOf(found.handle).toHaveProperty("add");
    }

    await expect(
      field.container.get({
        ref: { id: accepted.result.ref.id, kind: "count" } as never,
      }),
    ).rejects.toThrow("forged, wrong-kind, or wrong-field");
    const copiedBrand = Object.create(
      Object.getPrototypeOf(accepted.result.ref),
      Object.getOwnPropertyDescriptors(accepted.result.ref),
    ) as typeof accepted.result.ref;
    await expect(field.container.get({ ref: copiedBrand })).rejects.toThrow(
      "forged, wrong-kind, or wrong-field",
    );

    const selector = createTestField({ scope: "selector", rootKind: "set" });
    await expect(selector.root.read.has({ value: accepted.result.ref as never })).rejects.toThrow(
      "another field, epoch, or kind",
    );

    await expect(
      field.group.create({
        operations: (group) => {
          try {
            field.container.create({ group, kind: "unknown" as never });
          } catch {
            // A caught invalid container kind still poisons the complete group.
          }
          return field.root.assign({ group, value: "must not publish" });
        },
      }),
    ).rejects.toThrow("container kind is unknown");
  });

  it("uses primary id names and bigint exact integers", async () => {
    const sequence = createTestField({ scope: "sequence", rootKind: "sequence" });
    const authored = await sequence.group.create({
      operations: (group) => {
        const inserted = sequence.root.insert({
          group,
          position: { afterPositionId: null },
          value: 7n,
        });
        const moved = sequence.root.move({
          group,
          elementId: inserted.id,
          position: { afterPositionId: inserted.positionId },
        });
        return { inserted, moved };
      },
    });
    expect(Object.keys(authored.result.inserted).sort()).toEqual([
      "id",
      "operationId",
      "positionId",
    ]);
    expect(Object.keys(authored.result.moved).sort()).toEqual(["id", "operationId"]);
    expect(authored.result.inserted.id as unknown).toBe(authored.result.inserted.operationId);
    expect(authored.result.inserted.positionId as unknown).toBe(
      authored.result.inserted.operationId,
    );
    expect(authored.result.moved.id as unknown).toBe(authored.result.moved.operationId);

    const count = createTestField({ scope: "count", rootKind: "count" });
    await count.group.create({
      operations: (group) => count.root.add({ group, delta: 2n ** 80n }),
    });
    await expect(
      count.group.create({
        operations: (group) => {
          try {
            count.root.add({ group, delta: 1 as never });
          } catch {
            // Runtime type refusal cannot be caught into a partial publication.
          }
          return count.root.add({ group, delta: 1n });
        },
      }),
    ).rejects.toThrow("count delta must be a bigint");

    const text = createTestField({ scope: "text", rootKind: "text" });
    const insertedText = await text.group.create({
      operations: (group) =>
        text.root.insert({ group, position: { afterScalarId: null }, text: "A😀" }),
    });
    expect(insertedText.result.scalarCount).toBe(2);
    expect(Object.keys(insertedText.result).sort()).toEqual(["id", "scalarCount"]);
  });

  it("rejects same-kind identities from another container at runtime", async () => {
    const field = createTestField({ scope: "container-provenance", rootKind: "register" });
    const built = await field.group.create({
      operations: (group) => {
        const left = field.container.create({ group, kind: "sequence" });
        const right = field.container.create({ group, kind: "sequence" });
        const leftText = field.container.create({ group, kind: "text" });
        const rightText = field.container.create({ group, kind: "text" });
        field.root.assign({ group, value: [left.ref, right.ref, leftText.ref, rightText.ref] });
        const leftItem = left.handle.insert({
          group,
          position: { afterPositionId: null },
          value: "left",
        });
        right.handle.insert({
          group,
          position: { afterPositionId: null },
          value: "right",
        });
        const leftTextInsert = leftText.handle.insert({
          group,
          position: { afterScalarId: null },
          text: "x",
        });
        rightText.handle.insert({
          group,
          position: { afterScalarId: null },
          text: "y",
        });
        return { left, right, leftItem, leftTextInsert, rightText };
      },
    });

    await expect(
      built.result.right.handle.read.get({ id: built.result.leftItem.id }),
    ).rejects.toThrow("another container");
    await expect(
      built.result.right.handle.position.locate({
        position: { afterPositionId: built.result.leftItem.positionId },
      }),
    ).rejects.toThrow("another container");
    await expect(
      built.result.rightText.handle.read.get({
        id: { operationId: built.result.leftTextInsert.id, scalarOffset: 0 },
      }),
    ).rejects.toThrow("another container");
    await expect(
      field.group.create({
        operations: (group) =>
          built.result.right.handle.move({
            group,
            elementId: built.result.leftItem.id,
            position: { afterPositionId: null },
          }),
      }),
    ).rejects.toThrow("another container");
  });

  it("exposes only bounded asynchronous reads and local subscriptions", async () => {
    const text = createTestField({ scope: "reads", rootKind: "text" });
    const pagePromise = text.root.read.list({
      paginationOpts: { numItems: 8, cursor: null },
    });
    expect(pagePromise).toBeInstanceOf(Promise);
    expect(await pagePromise).toEqual({ page: [], isDone: true, continueCursor: "" });
    expect(await text.refusal.list({ paginationOpts: { numItems: 8, cursor: null } })).toEqual({
      page: [],
      isDone: true,
      continueCursor: "",
    });
    expect(await text.root.position.capture({ index: 0 })).toEqual({ afterScalarId: null });
    await expect(text.root.position.capture({ index: 1 })).rejects.toThrow("empty view");

    const invalidations: string[] = [];
    const stop = text.subscribe({ listener: () => invalidations.push("changed") });
    const authored = await text.group.create({
      operations: (group) =>
        text.root.insert({ group, position: { afterScalarId: null }, text: "x" }),
    });
    expect(await text.refusal.get({ id: authored.id })).toBeNull();
    await expect(text.refusal.remove({ id: authored.id })).resolves.toBeUndefined();
    expect(invalidations).toEqual(["changed"]);
    stop();

    const statuses: string[] = [];
    text.status.subscribe({ listener: (status) => statuses.push(status.lifecycle) });
    await text.flush();
    await text.close();
    expect(statuses).toEqual(["ready", "closed"]);
  });

  it("hard-bounds pages and scopes cursors to one read snapshot", async () => {
    const field = createTestField({ scope: "pages", rootKind: "set" });
    const groups = [];
    for (const value of ["one", "two", "three"] as const) {
      groups.push(
        await field.group.create({
          operations: (group) => field.root.add({ group, value }),
        }),
      );
    }
    setTestRecoveryState(field, {
      dirty: true,
      error: { message: "offline" },
      refusals: [
        { id: groups[0]!.id, cause: { message: "first" }, dependsOn: [] },
        { id: groups[1]!.id, cause: { message: "second" }, dependsOn: [groups[0]!.id] },
        { id: groups[2]!.id, cause: { message: "third" }, dependsOn: [groups[1]!.id] },
      ],
    });

    await expect(
      field.refusal.list({
        paginationOpts: { numItems: TEST_MAX_PAGE_ITEMS + 1, cursor: null },
      }),
    ).rejects.toThrow(`at most ${TEST_MAX_PAGE_ITEMS}`);
    await expect(
      field.refusal.list({
        paginationOpts: { numItems: 1, cursor: "x".repeat(257) },
      }),
    ).rejects.toThrow("at most 256 UTF-8 bytes");
    const first = await field.refusal.list({ paginationOpts: { numItems: 1, cursor: null } });
    expect(first.page.map(({ id }) => id)).toEqual([groups[2]!.id]);
    expect(first.isDone).toBe(false);
    await expect(
      field.root.read.list({
        paginationOpts: { numItems: 1, cursor: first.continueCursor },
      }),
    ).rejects.toThrow("another field, container, read, or selector");
    const other = createTestField({ scope: "other-pages", rootKind: "register" });
    await expect(
      other.refusal.list({
        paginationOpts: { numItems: 1, cursor: first.continueCursor },
      }),
    ).rejects.toThrow("another field");

    setTestRecoveryState(field, {
      dirty: true,
      error: null,
      refusals: [
        { id: groups[0]!.id, cause: { message: "first" }, dependsOn: [] },
        { id: groups[1]!.id, cause: { message: "second" }, dependsOn: [groups[0]!.id] },
      ],
    });
    await expect(
      field.refusal.list({
        paginationOpts: { numItems: 1, cursor: first.continueCursor },
      }),
    ).rejects.toThrow("snapshot is stale");
  });

  it("keeps recovery facts orthogonal and lists refusals in removable order", async () => {
    const field = createTestField({ scope: "recovery", rootKind: "register" });
    const first = await field.group.create({
      operations: (group) => field.root.assign({ group, value: "first" }),
    });
    const second = await field.group.create({
      operations: (group) => field.root.assign({ group, value: "second" }),
    });
    const independent = await field.group.create({
      operations: (group) => field.root.assign({ group, value: "independent" }),
    });
    setTestRecoveryState(field, {
      dirty: true,
      error: { code: "EMBEDDED_REPLICATION", message: "offline" },
      refusals: [
        { id: first.id, cause: { message: "ancestor refused" }, dependsOn: [] },
        { id: second.id, cause: { message: "descendant refused" }, dependsOn: [first.id] },
        { id: independent.id, cause: { message: "x".repeat(513) }, dependsOn: [] },
      ],
    });
    expect(field.status.get()).toEqual({
      lifecycle: "ready",
      dirty: true,
      error: { code: "EMBEDDED_REPLICATION", message: "offline" },
      refused: 3,
    });
    await expect(
      field.group.create({
        operations: (group) => field.root.assign({ group, value: "blocked" }),
      }),
    ).rejects.toThrow("remove them before authoring");
    expect(await field.refusal.get({ id: second.id })).toEqual({
      id: second.id,
      cause: { message: "descendant refused" },
    });
    expect((await field.refusal.get({ id: independent.id }))?.cause.message).toHaveLength(512);
    const refusals = (await field.refusal.list({ paginationOpts: { numItems: 8, cursor: null } }))
      .page;
    expect(refusals.map(({ id }) => id)).toEqual([independent.id, second.id, first.id]);
    expect(refusals.every((refusal) => Object.keys(refusal).sort().join(",") === "cause,id")).toBe(
      true,
    );
    await expect(field.refusal.remove({ id: first.id })).rejects.toThrow("causally depends");
    await field.refusal.remove({ id: independent.id });
    await field.refusal.remove({ id: second.id });
    await field.refusal.remove({ id: first.id });
    expect(field.status.get()).toMatchObject({
      dirty: true,
      error: { message: "offline" },
      refused: 0,
    });
    await field.close();
    expect(field.status.get()).toEqual({
      lifecycle: "closed",
      dirty: true,
      error: { code: "EMBEDDED_REPLICATION", message: "offline" },
      refused: 0,
    });
  });

  it("isolates listener failures and rejects use after close", async () => {
    const field = createTestField({ scope: "lifecycle", rootKind: "register" });
    const frozenStatuses: boolean[] = [];
    field.subscribe({
      listener: () => {
        throw new Error("observer failure");
      },
    });
    field.status.subscribe({
      listener: (status) => {
        frozenStatuses.push(Object.isFrozen(status));
        (status as { lifecycle: string }).lifecycle = "corrupted";
      },
    });
    const accepted = await field.group.create({
      operations: (group) => field.root.assign({ group, value: "accepted" }),
    });
    expect(accepted).toHaveProperty("id");
    expect(field.status.get().lifecycle).toBe("ready");
    await field.close();
    await expect(field.close()).resolves.toBeUndefined();
    await expect(field.flush()).rejects.toThrow("closed");
    await expect(field.root.read.get()).rejects.toThrow("closed");
    await expect(field.group.visibility.get({ id: accepted.id })).rejects.toThrow("closed");
    await expect(field.refusal.get({ id: accepted.id })).rejects.toThrow("closed");
    await expect(
      field.group.create({
        operations: (group) => field.root.assign({ group, value: "late" }),
      }),
    ).rejects.toThrow("closed");
    expect(() => field.subscribe({ listener: () => undefined })).toThrow("closed");
    expect(field.status.get().lifecycle).toBe("closed");
    const closedStatuses: string[] = [];
    const stop = field.status.subscribe({
      listener: (status) => closedStatuses.push(status.lifecycle),
    });
    stop();
    expect(closedStatuses).toEqual(["closed"]);
    expect(frozenStatuses).toEqual([true, true, true]);
  });

  it("does not expose high-level, raw, or transaction escape hatches", () => {
    const field = createTestField({ scope: "names", rootKind: "tree" });
    const rawOrTransactionNames = [
      "open",
      "apply",
      "reapply",
      "export",
      "import",
      "undo",
      "redo",
      "transact",
      "commit",
      "abort",
    ];
    for (const surface of [field, field.group, field.container, field.root]) {
      for (const name of rawOrTransactionNames) expect(surface).not.toHaveProperty(name);
    }

    const highLevelMutationNames = [
      "undo",
      "redo",
      "write",
      "update",
      "upsert",
      "set",
      "delete",
      "remove",
      "clear",
      "toggle",
      "append",
      "prepend",
      "splice",
      "replace",
      "increment",
      "decrement",
      "moveBefore",
      "moveAfter",
      "reparent",
    ];
    for (const surface of [field.group, field.container, field.root]) {
      for (const name of highLevelMutationNames) expect(surface).not.toHaveProperty(name);
    }
  });
});

function compileOnlySurfaceContracts(): void {
  const left = createTestField({ scope: "left", rootKind: "register" });
  const right = createTestField({ scope: "right", rootKind: "register" });
  void left.group.create({
    operations: (group) => {
      // @ts-expect-error a GroupAuthor is branded to one field and epoch
      right.root.assign({ group, value: "foreign" });
    },
  });

  const leftId = "left" as GroupId<TestScope<"left">>;
  // @ts-expect-error visibility targets are scoped to the same field
  void right.group.visibility.get({ id: leftId });

  const leftElement = "left-element" as ElementId<TestScope<"left">>;
  const rightSequence = createTestField({ scope: "right", rootKind: "sequence" });
  // @ts-expect-error causal identities cannot cross a field even when the kind matches
  void rightSequence.root.read.get({ id: leftElement });

  const sync = createTestField({ scope: "sync", rootKind: "register" });
  void sync.group.create({
    // @ts-expect-error the captured author view cannot cross an await
    operations: async (group) => sync.root.assign({ group, value: "later" }),
  });

  const countRef = null as unknown as ContainerRef<TestScope<"dynamic">, "count">;
  // @ts-expect-error a count ref is not a text ref
  const wrongKind: ContainerRef<TestScope<"dynamic">, "text"> = countRef;
  void wrongKind;
  const anyRef = null as unknown as AnyContainerRef<TestScope<"dynamic">>;
  if (anyRef.kind === "count") {
    expectTypeOf(anyRef.id).toEqualTypeOf<ContainerId<TestScope<"dynamic">, "count">>();
  }
  const dynamic = createTestField({ scope: "dynamic", rootKind: "register" });
  // @ts-expect-error container.get derives kind and has no kind assertion
  void dynamic.container.get({ ref: countRef, kind: "text" });

  const count = createTestField({ scope: "count", rootKind: "count" });
  void count.group.create({
    operations: (group) => {
      // @ts-expect-error count deltas are exact bigint, not number
      count.root.add({ group, delta: 1 });
    },
  });

  const field = createTestField({ scope: "names", rootKind: "tree" });
  // @ts-expect-error no high-level undo primitive
  field.undo();
  // @ts-expect-error no raw/reapply escape hatch
  field.apply(new Uint8Array());
  // @ts-expect-error callback settlement replaces public commit
  field.group.commit();
}

void compileOnlySurfaceContracts;
