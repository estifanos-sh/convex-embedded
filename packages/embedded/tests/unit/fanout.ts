import { expect, test } from "vitest";

import { Leader, type RunnerState } from "../../src/browser/coordinator/leader";
import type { RuntimeIdentity, WorkerResponse } from "../../src/browser/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type { OnUpdateCallback } from "../../src/runtime/watch";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { withRemote } from "../testkit/runtime";

/**
 * The leader shares one runtime watch per query across every tab, so a tab's watches cost the
 * leader nothing per other tab: with 1x and 10x tabs, and 1x and 10x watches per tab, the runtime
 * holds one watch per query, one query's new value reaches that query's subscribers only, and
 * the remote scope is republished once per query that gains or loses its last remote subscriber.
 */

const identity: RuntimeIdentity = {
  moduleGraphHash: "modules",
  packageVersion: "0.0.0",
  contractId: CURRENT_WIRE_CONTRACT_ID,
  schemaHash: "schema",
  storageId: "documents",
  storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
};

interface Cost {
  runtimeWatches: number;
  posts: number;
  scopeWrites: number;
}

async function turns(): Promise<void> {
  for (let turn = 0; turn < 4; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
}

async function fanout(tabs: number, watches: number): Promise<Cost> {
  const callbacks = new Map<string, OnUpdateCallback>();
  let scopeWrites = 0;
  const runtime = withRemote({
    runner: {
      local: { configured: false },
      watch: (_name: string, args: Record<string, unknown>, callback: OnUpdateCallback) => {
        callbacks.set(String(args.channel), callback);
        return () => callbacks.delete(String(args.channel));
      },
      remote: {
        scope: {
          write: async () => {
            scopeWrites += 1;
          },
        },
      },
      changes: { subscribe: () => () => undefined },
    },
    store: { close: async () => undefined },
  });
  const leader = new Leader(
    runtime,
    { fence: "1", leaderId: "owner" },
    { identity, storagePath: "documents.db" },
    () => undefined,
  );
  let posts = 0;
  const runners: RunnerState[] = Array.from({ length: tabs }, (_, tab) => ({
    activeMutations: 0,
    id: `tab${tab}`,
    observed: false,
    post: (response: WorkerResponse) => {
      if (response.op === "watch.value" || response.op === "watch.patch") posts += 1;
    },
    remoteConfigured: true,
    watches: new Map(),
  }));
  let request = 0;
  for (const runner of runners) {
    leader.attach(runner);
    for (let watch = 0; watch < watches; watch += 1) {
      request += 1;
      await leader.handle(runner, {
        args: { channel: `c${watch}` },
        id: request,
        name: "messages:list",
        op: "watch.open",
        runnerId: runner.id,
        watchId: watch,
      });
    }
  }
  const runtimeWatches = callbacks.size;
  const openScopeWrites = scopeWrites;
  posts = 0;
  callbacks.get("c0")?.([{ _id: "m1", title: "one" }]);
  await turns();
  const updatePosts = posts;
  await leader.close();
  return { runtimeWatches, posts: updatePosts, scopeWrites: openScopeWrites };
}

test("a watch update reaches its own subscribers, however many tabs and watches are open", async () => {
  const base = await fanout(4, 10);
  const tabs = await fanout(40, 10);
  const watches = await fanout(4, 100);
  console.log(
    `cost matrix: tabs x watches 4x10 / 40x10 / 4x100: runtime watches ` +
      `${base.runtimeWatches}/${tabs.runtimeWatches}/${watches.runtimeWatches}, posts per update ` +
      `${base.posts}/${tabs.posts}/${watches.posts}, scope writes ` +
      `${base.scopeWrites}/${tabs.scopeWrites}/${watches.scopeWrites}`,
  );
  expect(tabs.runtimeWatches).toBe(base.runtimeWatches);
  expect(watches.runtimeWatches).toBe(10 * base.runtimeWatches);
  expect(tabs.posts).toBe(10 * base.posts);
  expect(watches.posts).toBe(base.posts);
  expect(tabs.scopeWrites).toBe(base.scopeWrites);
  expect(watches.scopeWrites).toBe(10 * base.scopeWrites);
});
