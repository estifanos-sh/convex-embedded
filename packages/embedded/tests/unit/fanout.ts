import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Leader, type RunnerState } from "../../src/browser/coordinator/leader";
import type { RuntimeIdentity, WorkerResponse } from "../../src/browser/protocol";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type { OnUpdateCallback } from "../../src/runtime/watch";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { settings } from "../testkit/merge/history";
import { withRemote } from "../testkit/runtime";

/**
 * The leader shares one runtime watch per query across every tab, so a tab's watches cost the
 * leader nothing per other tab: whatever the drawn tabs and watches per tab, the runtime holds
 * one watch per query, one query's new value reaches that query's subscribers only (one post per
 * tab), and the remote scope is republished once per query that gains its first remote
 * subscriber.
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
  await hegel.testAsync(async (tc) => {
    const tabs = tc.draw(gs.integers({ minValue: 1, maxValue: 40 }));
    const watches = tc.draw(gs.integers({ minValue: 1, maxValue: 100 }));
    expect(await fanout(tabs, watches)).toEqual({
      runtimeWatches: watches,
      posts: tabs,
      scopeWrites: watches,
    });
  }, settings(40));
});
