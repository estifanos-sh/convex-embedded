import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { settings } from "../testkit/merge/history";
import { Outline } from "../testkit/outline";
import { Span } from "../testkit/span";

vi.setConfig({ testTimeout: 600_000 });

/**
 * The deployment's side of an app's savepoint that spans a document's blocks: a revision of the
 * document and its blocks' values, taken by one hosted mutation and put back by another, whatever
 * was edited, added or reordered between them.
 */

type Held = { order: string[]; texts: Record<string, string> };

const word = gs.text({ alphabet: "abcdef ", minSize: 1, maxSize: 6 });

test("a hosted savepoint spanning a document's blocks puts back its order and every captured block's text, and drops blocks added since", async () => {
  await hegel.testAsync(async (tc) => {
    const span = new Span();
    const id = await span.mutation<string>("create", {});
    for (let count = tc.draw(gs.integers({ minValue: 0, maxValue: 4 })); count > 0; count -= 1)
      await span.mutation("add", { id, text: tc.draw(word) });
    const saved = await span.query<Held>("get", { id });
    const { revId } = await span.mutation<{ revId: string }>("save", { id });
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 5 })); step > 0; step -= 1) {
      const held = await span.query<Held>("get", { id });
      const action = tc.draw(gs.sampledFrom(["add", "edit", "reverse"] as const));
      const target =
        held.order[
          tc.draw(gs.integers({ minValue: 0, maxValue: 8 })) % Math.max(held.order.length, 1)
        ];
      if (action === "add" || target === undefined)
        await span.mutation("add", { id, text: tc.draw(word) });
      else if (action === "edit")
        await span.mutation("edit", { block: target, text: tc.draw(word) });
      else await span.mutation("reverse", { id });
    }
    await span.mutation("restore", { id, revId });
    expect(await span.query<Held>("get", { id })).toEqual(saved);
  }, settings(10));
});

/**
 * An app's spanning savepoint is one transaction: a 1,000-block document saves and restores within
 * Convex's limits, and what each block costs is the same at 100 and at 1,000 blocks.
 */
test("a spanning savepoint's cost per block is flat from 100 to 1,000 blocks", async () => {
  const cost = async (blocks: number) => {
    const span = new Span();
    const id = await span.mutation<string>("create", {});
    for (let added = 0; added < blocks; added += 250)
      await span.mutation("fill", { id, count: Math.min(250, blocks - added) });
    const saved = await span.measure<{ revId: string }>("save", { id });
    await span.mutation("add", { id, text: "added since" });
    const restored = await span.measure("restore", { id, revId: saved.result.revId });
    expect((await span.query<{ order: string[] }>("get", { id })).order).toHaveLength(blocks);
    return { save: saved.cost, restore: restored.cost };
  };
  const small = await cost(100);
  const large = await cost(1_000);
  for (const step of ["save", "restore"] as const)
    for (const metric of [
      "documentsRead",
      "documentsWritten",
      "bytesRead",
      "bytesWritten",
    ] as const)
      expect(
        large[step][metric],
        `${step} ${metric}: ${small[step][metric]} at 100, ${large[step][metric]} at 1,000`,
      ).toBeLessThanOrEqual(small[step][metric] * 10 + 4096);
});

type Item = { _id?: string; label: string; children?: Item[] };
type Plan = { items?: Item[]; nodes?: Item[] };

/** Every item identity a list or tree value names, its nodes' children included. */
function identities(items: readonly Item[] | undefined): string[] {
  return (items ?? []).flatMap((item) => [
    ...(item._id === undefined ? [] : [item._id]),
    ...identities(item.children),
  ]);
}

/** A list or tree value as it reads without its items' identities. */
function unnamed(items: readonly Item[] | undefined): unknown {
  return (items ?? []).map(({ _id, children, ...item }) =>
    children === undefined ? item : { ...item, children: unnamed(children) },
  );
}

/**
 * Law (Restore), on the deployment: a hosted restore through the revisions API writes the saved
 * list and tree back over whatever was dropped, replaced or moved since; an item the field dropped
 * comes back under a fresh identity.
 */
test("a hosted restore puts back list items and tree nodes dropped, replaced or moved since the save", async () => {
  await hegel.testAsync(async (tc) => {
    const outline = new Outline();
    const id = await outline.mutation<string>("create", {});
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 5 }));
    await outline.mutation("write", {
      id,
      plan: {
        items: Array.from({ length: count }, (_, at) => ({ label: `i${at}` })),
        nodes: Array.from({ length: count }, (_, at) => ({ label: `n${at}`, children: [] })),
      },
    });
    const saved = await outline.mutation<Plan>("get", { id });
    const { revId } = await outline.mutation<{ revId: string }>("save", { id });
    const edit = (items: readonly Item[], tree: boolean): Item[] => {
      let next = [...items];
      for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 4 })); step > 0; step -= 1) {
        const action = tc.draw(gs.sampledFrom(["drop", "replace", "move", "relabel"] as const));
        const at = tc.draw(gs.integers({ minValue: 0, maxValue: 7 })) % Math.max(next.length, 1);
        const item = next[at];
        if (item === undefined) {
          next.push(tree ? { label: "new", children: [] } : { label: "new" });
          continue;
        }
        if (action === "drop") next.splice(at, 1);
        else if (action === "replace")
          next[at] = tree ? { label: `${item.label}'`, children: [] } : { label: `${item.label}'` };
        else if (action === "move") next = [...next.slice(0, at), ...next.slice(at + 1), item];
        else next[at] = { ...item, label: `${item.label}!` };
      }
      return next;
    };
    await outline.mutation("write", {
      id,
      plan: { items: edit(saved.items ?? [], false), nodes: edit(saved.nodes ?? [], true) },
    });
    const current = await outline.mutation<Plan>("get", { id });
    const kept = [...identities(current.items), ...identities(current.nodes)].filter((named) =>
      [...identities(saved.items), ...identities(saved.nodes)].includes(named),
    );
    await outline.mutation("restore", { id, revId });
    const back = await outline.mutation<Plan>("get", { id });
    // An item the field still held keeps its identity: it is kept and moved, never written anew.
    const named = [...identities(back.items), ...identities(back.nodes)];
    for (const identity of kept) expect(named).toContain(identity);
    expect(unnamed(back.items)).toEqual(unnamed(saved.items));
    expect(unnamed(back.nodes)).toEqual(unnamed(saved.nodes));
  }, settings(10));
});

/**
 * Law (Restore), on the deployment: a hosted restore whose write would author a group past the
 * 256-command bound is refused `EMBEDDED_INVALID_ARGUMENT` as any such write is, writes nothing,
 * and keeps its revision retained.
 */
test("a hosted restore past a group's command bound is refused, writes nothing and keeps its revision", async () => {
  await hegel.testAsync(async (tc) => {
    const outline = new Outline();
    const id = await outline.mutation<string>("create", {});
    const count = tc.draw(gs.integers({ minValue: 200, maxValue: 240 }));
    let items: Item[] = [];
    for (let from = 0; from < count; from += 60) {
      items = [
        ...items,
        ...Array.from({ length: Math.min(60, count - from) }, (_, at) => ({
          label: `i${from + at}`,
        })),
      ];
      await outline.mutation("write", { id, plan: { items } });
      items = (await outline.mutation<Plan>("get", { id })).items ?? [];
    }
    const { revId } = await outline.mutation<{ revId: string }>("save", { id });
    await outline.mutation("write", { id, plan: { items: [] } });
    const before = await outline.mutation("get", { id });
    await expect(outline.mutation("restore", { id, revId })).rejects.toMatchObject({
      data: { code: "EMBEDDED_INVALID_ARGUMENT" },
    });
    expect(await outline.mutation("get", { id })).toEqual(before);
    expect((await outline.query<{ status: string }>("revision", { id, revId })).status).toBe(
      "retained",
    );
  }, settings(3));
});
