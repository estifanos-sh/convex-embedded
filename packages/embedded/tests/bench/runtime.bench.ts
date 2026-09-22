import { Value } from "../../src/runtime/value";
import { makeFunctionReference } from "convex/server";
import { describe } from "vitest";

import {
  adapterWrite,
  benchModules,
  benchSchema,
  benchId,
  bindingEq,
  bindingWrite,
  createAdapterBenchHarness,
  createBindingBenchHarness,
  createNativeRuntimeBenchHarness,
  createRuntimeBenchHarness,
  type AdapterBenchHarness,
  type BindingBenchHarness,
  type RuntimeBenchHarness,
  type RuntimeBenchHarnessOptions,
  runtimeBenchRevs,
  runtimeBenchStoreSchema,
  temporaryStorePath,
} from "./harness/fixture";
import { benchScenario, type BenchCase } from "./harness/cases";
import { nodeBenchOptions } from "./harness/node";
import { ConvexEmbeddedClient } from "../../src/node/client";
import type {
  CommitOptionsShape as BindingCommitOptions,
  CountSpecShape as BindingCountSpec,
  ReadSpecShape as BindingReadSpec,
  WriteBatchShape as BindingWriteBatch,
} from "../../src/storage/shape";
import { ColKeys } from "../../src/storage/keys";
import type { OneDocWriteCommit, WriteBatch } from "../../src/storage/types";
import type { Runner } from "../../src/runtime/runner";
import type { RunMutationOptions } from "../../src/runtime/mutation";
import type { ArtifactModule } from "../../src/storage/artifact";

type NativeStoreFactory = ArtifactModule["Store"];

interface MutationTimingRecorder {
  means(): Partial<Record<string, number>> | undefined;
  reset(): void;
}

const mutationTimingPhases = [
  "prepare_ms",
  "args_encode_ms",
  "begin_ms",
  "handler_ms",
  "batch_ms",
  "result_encode_ms",
  "commit_ms",
  "notify_ms",
  "total_ms",
] as const;

const clientInsert = makeFunctionReference<
  "mutation",
  { body: string; channel: string; sequence: number },
  string
>(runtimeBenchRevs.insert);
const clientPatch = makeFunctionReference<
  "mutation",
  { body: string; id: string; updated: number },
  null
>(runtimeBenchRevs.patch);
const clientSeed = makeFunctionReference<"mutation", { channel: string; rows: number }, string[]>(
  runtimeBenchRevs.seed,
);
const clientSeedBatchRows = 8_192;

const options = nodeBenchOptions();
const layers = new Set(options.layers);
/** Every scenario that precomputes per-iteration inputs sizes them for the whole measured run. */
const totalIterations = options.iterations + options.warmups;

/**
 * `BenchStorage` implements no read cache — it has neither `readCacheStats`
 * nor `clearReadCacheForBench` — so every `*.cache_hit` scenario measures an
 * uncached read here and only means what its name says under `runtime-hot`.
 * The gap is not small: `query.index.take20.cache_hit` reports 2.02ms in this
 * layer against 0.0057ms natively. Read this layer for allocation shape and
 * for the cost of the runtime above the store, never for cache behaviour.
 */
describe.skipIf(!layers.has("memory"))("memory", () => {
  registerRuntimeScenarios(createRuntimeBenchHarness);
});

describe.skipIf(!layers.has("runtime-hot"))("runtime-hot", () => {
  registerRuntimeScenarios(createNativeRuntimeBenchHarness);
});

describe.skipIf(!layers.has("runtime-insert"))("runtime-insert", () => {
  registerRuntimeInsertScenarios(createNativeRuntimeBenchHarness);
});

describe.skipIf(!layers.has("adapter"))("adapter", () => {
  registerAdapterScenarios();
});

describe.skipIf(!layers.has("binding"))("binding", () => {
  registerBindingScenarios();
});

describe.skipIf(!layers.has("client"))("client", () => {
  registerClientScenarios();
});

type HarnessFactory = (options?: RuntimeBenchHarnessOptions) => Promise<RuntimeBenchHarness>;

function registerRuntimeScenarios(createHarness: HarnessFactory): void {
  benchScenario("query.get.cache_hit", async () => {
    const harness = await createHarness({ seedRows: options.rows });
    let cursor = 0;
    return runtimeCase(harness, () =>
      harness.runner.query(runtimeBenchRevs.get, {
        id: harness.ids[cursor++ % harness.ids.length],
      }),
    );
  });

  for (const limit of [20, 100, 1_000]) {
    benchScenario(`query.index.take${limit}.cache_hit`, async () => {
      const harness = await createHarness({ seedRows: options.rows });
      return runtimeCase(harness, () =>
        harness.runner.query(runtimeBenchRevs.listByChannel, {
          channel: harness.channel,
          limit,
        }),
      );
    });
  }

  benchScenario("query.index.count.cache_hit", async () => {
    const harness = await createHarness({ seedRows: options.rows });
    return runtimeCase(harness, () =>
      harness.runner.query(runtimeBenchRevs.countByChannel, { channel: harness.channel }),
    );
  });

  benchScenario("mutation.patch", async () => {
    const harness = await createHarness({ seedRows: options.rows });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let index = 0;
    return runtimeCase(
      harness,
      () =>
        harness.runner.mutation(runtimeBenchRevs.patch, {
          body: `patched-${index}`,
          id: harness.ids[index++ % harness.ids.length],
          updated: index,
        }),
      phases,
    );
  });

  benchScenario("mutation.patch.with_id", async () => {
    const harness = await createHarness({ seedRows: options.rows });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let index = 0;
    return runtimeCase(
      harness,
      () => {
        const id = index++;
        return harness.runner.mutation(
          runtimeBenchRevs.patch,
          {
            body: `patched-with-id-${id}`,
            id: harness.ids[id % harness.ids.length],
            updated: id,
          },
          mutationIdOption(`bench-patch:${id}`),
        );
      },
      phases,
    );
  });

  benchScenario("mutation.rewrite_same_row", async () => {
    const harness = await createHarness({ seedRows: 1 });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let sequence = 0;
    return runtimeCase(
      harness,
      () => {
        sequence += 1;
        return harness.runner.mutation(runtimeBenchRevs.patch, {
          body: `rewrite-${sequence}`,
          id: harness.ids[0]!,
          updated: sequence,
        });
      },
      phases,
    );
  });

  registerInsertMutations(createHarness);

  benchScenario("mutation.read_your_writes", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let sequence = 0;
    return runtimeCase(
      harness,
      () =>
        harness.runner.mutation(runtimeBenchRevs.readYourWrites, {
          body: `ryw-${sequence}`,
          channel: harness.channel,
          sequence: sequence++,
        }),
      phases,
    );
  });

  if (options.watcherFanout > 0) {
    registerWatchScenarios(createHarness, options.watcherFanout);
  }
}

function registerInsertMutations(createHarness: HarnessFactory): void {
  benchScenario("mutation.insert", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let sequence = 0;
    return runtimeCase(
      harness,
      () =>
        harness.runner.mutation(runtimeBenchRevs.insert, {
          body: `inserted-${sequence}`,
          channel: harness.channel,
          sequence: sequence++,
        }),
      phases,
    );
  });

  benchScenario("mutation.insert.with_id", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const phases = createMutationTimingRecorder(options.split, harness.runner);
    let sequence = 0;
    return runtimeCase(
      harness,
      () => {
        const id = sequence++;
        return harness.runner.mutation(
          runtimeBenchRevs.insert,
          { body: `inserted-with-id-${id}`, channel: harness.channel, sequence: id },
          mutationIdOption(`bench:${id}`),
        );
      },
      phases,
    );
  });
}

/** The one-document commit the bench drives; a store without one is a harness error. */
function oneDoc(store: RuntimeBenchHarness["store"]): NonNullable<typeof store.doc.commit> {
  const { commit } = store.doc;
  if (!commit) throw new Error("bench store has no one-document commit");
  return commit;
}

function registerRuntimeInsertScenarios(createHarness: HarnessFactory): void {
  registerInsertMutations(createHarness);

  benchScenario("storage.one_doc_write.no_handler", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const commits: OneDocWriteCommit[] = Array.from({ length: totalIterations }, (_, index) => ({
      fresh: true,
      docWrite: adapterWrite(benchId(index), harness.channel, index),
    }));
    let sequence = 0;
    return runtimeCase(harness, () =>
      oneDoc(harness.store)(commits[sequence++ % commits.length]!, {
        changes: "omit",
        mutation: "none",
        source: "local",
      }),
    );
  });

  benchScenario("storage.one_doc_write.no_handler.with_id", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const inserts = storageInsertsWithId(harness.channel, "inserted-with-id", "bench");
    let sequence = 0;
    return runtimeCase(harness, () => {
      const item = inserts[sequence++ % inserts.length]!;
      return oneDoc(harness.store)(item.commit, {
        changes: "omit",
        mutationArgs: item.args,
        mutationIsFresh: true,
        mutationId: item.mutationId,
        mutation: "terminal",
        mutationName: "messages:insert",
        mutationResult: item.result,
        source: "local",
      });
    });
  });

  benchScenario("storage.one_doc_write.no_handler.with_id.lookup", async () => {
    const harness = await createHarness({ seedRows: 0 });
    const mutation = harness.store.mutation;
    if (!mutation) throw new Error("storage lookup benchmark requires mutation storage");
    const inserts = storageInsertsWithId(harness.channel, "inserted-with-lookup", "bench-lookup");
    for (const item of inserts) {
      await mutation.write({
        args: item.args,
        mutationId: item.mutationId,
        name: "messages:insert",
      });
    }
    let sequence = 0;
    return runtimeCase(harness, () => {
      const item = inserts[sequence++ % inserts.length]!;
      return oneDoc(harness.store)(item.commit, {
        changes: "omit",
        mutationArgs: item.args,
        mutationIsFresh: false,
        mutationId: item.mutationId,
        mutation: "terminal",
        mutationName: "messages:insert",
        mutationResult: item.result,
        source: "local",
      });
    });
  });
}

function registerWatchScenarios(createHarness: HarnessFactory, subscribers: number): void {
  benchScenario(`watch.same_query_fanout.${subscribers}`, async () => {
    const harness = await createHarness({ seedRows: 20 });
    const tracker = createWatchTracker(subscribers);
    const stops = Array.from({ length: subscribers }, () =>
      harness.runner.watch(
        runtimeBenchRevs.listByChannel,
        { channel: harness.channel, limit: 20 },
        () => tracker.callback(),
      ),
    );
    return watchedPatchCase(harness, stops, tracker, "watch-same");
  });

  benchScenario(`watch.constant_work_fanout.${subscribers}`, async () => {
    const harness = await createHarness({ seedRows: 40 });
    const tracker = createWatchTracker(subscribers);
    const stops = Array.from({ length: subscribers }, (_, index) =>
      harness.runner.watch(
        runtimeBenchRevs.listByChannelNonce,
        { channel: harness.channel, limit: 20, nonce: index },
        () => tracker.callback(),
      ),
    );
    return watchedPatchCase(harness, stops, tracker, "watch-constant");
  });

  benchScenario(`watch.distinct_query_fanout.${subscribers}`, async () => {
    const harness = await createHarness({ seedRows: Math.max(20, subscribers) });
    const tracker = createWatchTracker(subscribers);
    const stops = Array.from({ length: subscribers }, (_, index) =>
      harness.runner.watch(
        runtimeBenchRevs.listByChannel,
        { channel: harness.channel, limit: index + 1 },
        () => tracker.callback(),
      ),
    );
    return watchedPatchCase(harness, stops, tracker, "watch-distinct");
  });

  benchScenario(`watch.hidden_data_only_fanout.${subscribers}`, async () => {
    const harness = await createHarness({ seedRows: Math.max(200, subscribers * 2) });
    const tracker = createWatchTracker(subscribers);
    let unexpectedCallbacks = 0;
    const stops = Array.from({ length: subscribers }, (_, index) =>
      harness.runner.watch(
        runtimeBenchRevs.listByChannel,
        { channel: harness.channel, limit: index + 1 },
        () => {
          const wasInitialized = tracker.initialized();
          tracker.callback();
          if (wasInitialized) unexpectedCallbacks += 1;
        },
      ),
    );
    await tracker.waitForInitial();
    let sequence = 0;
    return watchCase(harness, stops, async () => {
      sequence += 1;
      await harness.runner.mutation(runtimeBenchRevs.patch, {
        body: `watch-hidden-${sequence}`,
        id: harness.ids[harness.ids.length - 1]!,
        updated: sequence,
      });
      if (unexpectedCallbacks) {
        throw new Error(
          `hidden data-only watch unexpectedly delivered ${unexpectedCallbacks} callbacks`,
        );
      }
    });
  });
}

function registerAdapterScenarios(): void {
  benchScenario("adapter.doc.read", async () => {
    const harness = await createAdapterBenchHarness({ seedRows: options.rows });
    let cursor = 0;
    return adapterCase(harness, () =>
      harness.store.doc.read("messages", harness.ids[cursor++ % harness.ids.length]!),
    );
  });

  for (const pageSize of [20, 100, 1_000]) {
    benchScenario(`adapter.doc.page.read${pageSize}`, async () => {
      const harness = await createAdapterBenchHarness({ seedRows: options.rows });
      return adapterCase(harness, () =>
        harness.store.doc.page.read({
          table: "messages",
          index: "by_channel",
          bounds: [{ kind: "eq", value: harness.channel }],
          order: "asc",
          pageSize,
        }),
      );
    });
  }

  benchScenario("adapter.doc.page.read1000.resume", async () => {
    const harness = await createAdapterBenchHarness({ seedRows: options.rows });
    const resumeMax = Math.max(1, harness.ids.length - 1_002);
    let sequence = 0;
    return adapterCase(harness, () => {
      const index = sequence++ % resumeMax;
      return harness.store.doc.page.read({
        table: "messages",
        index: "by_channel",
        bounds: [{ kind: "eq", value: harness.channel }],
        order: "asc",
        pageSize: 1_000,
        resumeAfterKey: [harness.channel, index + 1, benchId(index)],
      });
    });
  });

  benchScenario("adapter.doc.count", async () => {
    const harness = await createAdapterBenchHarness({ seedRows: options.rows });
    return adapterCase(harness, () =>
      harness.store.doc.count.read({
        table: "messages",
        index: "by_channel",
        bounds: [{ kind: "eq", value: harness.channel }],
      }),
    );
  });

  registerAdapterPatchScenario("adapter.commit.patch.data_only", "patched", true);
  registerAdapterPatchScenario("adapter.commit.patch.full_index", "full-patched", false);

  benchScenario("adapter.commit.rewrite_same_row.data_only", async () => {
    const harness = await createAdapterBenchHarness({ seedRows: 1 });
    const batches: WriteBatch[] = Array.from({ length: totalIterations }, (_, index) => ({
      docWrites: [adapterWrite(harness.ids[0]!, harness.channel, 0, `rewrite-${index + 1}`)],
      dataOnlyIds: [{ table: "messages", id: harness.ids[0]! }],
      deletes: [],
    }));
    let sequence = 0;
    return adapterCase(harness, () =>
      harness.store.commit(batches[sequence++ % batches.length]!, {
        changes: "include",
        mutation: "none",
        source: "local",
      }),
    );
  });

  for (const [name, changes] of [
    ["adapter.commit.insert", "include"],
    ["adapter.commit.insert.no_changes", "omit"],
  ] as const) {
    benchScenario(name, async () => {
      const harness = await createAdapterBenchHarness({ seedRows: 0 });
      const batches = adapterInsertBatches(harness.channel);
      let sequence = 0;
      return adapterCase(harness, () =>
        harness.store.commit(batches[sequence++ % batches.length]!, {
          changes,
          mutation: "none",
          source: "local",
        }),
      );
    });
  }

  for (const [name, changes] of [
    ["adapter.commit.insert.one_doc_write", "include"],
    ["adapter.commit.insert.one_doc_write.no_changes", "omit"],
  ] as const) {
    benchScenario(name, async () => {
      const harness = await createAdapterBenchHarness({ seedRows: 0 });
      const commits: OneDocWriteCommit[] = Array.from({ length: totalIterations }, (_, index) => ({
        fresh: true,
        docWrite: adapterWrite(benchId(index), harness.channel, index),
      }));
      let sequence = 0;
      return adapterCase(harness, () =>
        harness.store.doc.commit(commits[sequence++ % commits.length]!, {
          changes,
          mutation: "none",
          source: "local",
        }),
      );
    });
  }

  benchScenario("adapter.commit.insert.remote", async () => {
    const harness = await createAdapterBenchHarness({ seedRows: 0 });
    const batches = adapterInsertBatches(harness.channel);
    let sequence = 0;
    return adapterCase(harness, () =>
      harness.store.commit(batches[sequence++ % batches.length]!, {
        changes: "include",
        source: "remote",
      }),
    );
  });
}

function registerAdapterPatchScenario(name: string, bodyPrefix: string, dataOnly: boolean): void {
  benchScenario(name, async () => {
    const harness = await createAdapterBenchHarness({ seedRows: options.rows });
    const batches = adapterPatchBatches(harness, bodyPrefix, dataOnly);
    let sequence = 0;
    return adapterCase(harness, () =>
      harness.store.commit(batches[sequence++ % batches.length]!, {
        changes: "include",
        mutation: "none",
        source: "local",
      }),
    );
  });
}

function registerClientScenarios(): void {
  benchScenario("client.mutation.insert", async () => {
    const harness = await createClientBenchHarness({ seedRows: 0 });
    let sequence = 0;
    return {
      close: () => harness.close(),
      run: () =>
        harness.client.mutation(clientInsert, {
          body: `client-inserted-${sequence}`,
          channel: harness.channel,
          sequence: sequence++,
        }),
    };
  });

  benchScenario("client.mutation.patch", async () => {
    const harness = await createClientBenchHarness({ seedRows: options.rows });
    let index = 0;
    return {
      close: () => harness.close(),
      run: () =>
        harness.client.mutation(clientPatch, {
          body: `client-patched-${index}`,
          id: harness.ids[index++ % harness.ids.length]!,
          updated: index,
        }),
    };
  });
}

function registerBindingScenarios(): void {
  benchScenario("binding.docRead", async () => {
    const harness = await createBindingBenchHarness({ seedRows: options.rows });
    let cursor = 0;
    return bindingCase(harness, () =>
      harness.binding.doc().read("messages", harness.ids[cursor++ % harness.ids.length]!),
    );
  });

  for (const pageSize of [20, 100, 1_000]) {
    benchScenario(`binding.docPageRead${pageSize}`, async () => {
      const harness = await createBindingBenchHarness({ seedRows: options.rows });
      return bindingCase(harness, () =>
        bindingDocPageRead(harness, {
          table: "messages",
          index: "by_channel",
          bounds: [bindingEq(harness.channel)],
          order: "asc",
          pageSize,
        }),
      );
    });
  }

  benchScenario("binding.docPageRead1000.resume", async () => {
    const harness = await createBindingBenchHarness({ seedRows: options.rows });
    const resumeMax = Math.max(1, harness.ids.length - 1_002);
    let sequence = 0;
    return bindingCase(harness, () =>
      bindingDocPageRead(harness, resumeSpec(harness.channel, sequence++ % resumeMax)),
    );
  });

  benchScenario("js.page.parse1000", async () => {
    const { harness, samples } = await bindingTextSamples();
    let sequence = 0;
    return bindingCase(
      harness,
      () => (JSON.parse(samples[sequence++ % samples.length]!) as unknown[]).length,
    );
  });

  benchScenario("js.page.parse_revive1000", async () => {
    const { harness, samples } = await bindingTextSamples();
    let sequence = 0;
    return bindingCase(
      harness,
      () => parseReviveDocs(samples[sequence++ % samples.length]!).length,
    );
  });

  benchScenario("js.page.parse_revive_freeze1000", async () => {
    const { harness, samples } = await bindingTextSamples();
    let sequence = 0;
    return bindingCase(harness, () => {
      const docs = parseReviveDocs(samples[sequence++ % samples.length]!);
      Value.freeze({ cursor: null, docs });
      return docs.length;
    });
  });

  benchScenario("js.page.parse_revive_freeze_plain1000", async () => {
    const { harness, samples } = await bindingTextSamples();
    let sequence = 0;
    return bindingCase(harness, () => {
      const docs = parseReviveDocs(samples[sequence++ % samples.length]!);
      Value.freeze({ cursor: null, docs });
      return docs.length;
    });
  });

  benchScenario("js.page.walk_only1000", async () => {
    const { harness, samples } = await bindingTextSamples();
    let sequence = 0;
    return bindingCase(harness, () => {
      const docs = parseReviveDocs(samples[sequence++ % samples.length]!);
      return walkTouchingEveryNode({ cursor: null, docs });
    });
  });

  benchScenario("binding.docCountRead", async () => {
    const harness = await createBindingBenchHarness({ seedRows: options.rows });
    return bindingCase(harness, () =>
      bindingDocCountRead(harness, {
        table: "messages",
        index: "by_channel",
        bounds: [bindingEq(harness.channel)],
      }),
    );
  });

  benchScenario("binding.clock.next", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    return bindingCase(harness, () => harness.binding.clock().read());
  });

  benchScenario("binding.commit.patch.data_only", async () => {
    const harness = await createBindingBenchHarness({ seedRows: options.rows });
    const batches = bindingPatchBatches(harness, "patched", true);
    let sequence = 0;
    return bindingCase(harness, () =>
      bindingCommit(harness, batches[sequence++ % batches.length]!, { source: "local" }),
    );
  });

  benchScenario("binding.commit.patch.full_index", async () => {
    const harness = await createBindingBenchHarness({ seedRows: options.rows });
    const batches = bindingPatchBatches(harness, "full-patched", false);
    let sequence = 0;
    return bindingCase(harness, () =>
      bindingCommit(harness, batches[sequence++ % batches.length]!, { source: "local" }),
    );
  });

  benchScenario("binding.commit.rewrite_same_row.data_only", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 1 });
    const batches = Array.from({ length: totalIterations }, (_, index) => ({
      docWrites: [bindingWrite(harness.ids[0]!, harness.channel, 0, `rewrite-${index + 1}`)],
      dataOnlyIds: [{ table: "messages", id: harness.ids[0]! }],
      deletes: [],
      freshIds: [],
      idMappings: [],
    }));
    let sequence = 0;
    return bindingCase(harness, () =>
      bindingCommit(harness, batches[sequence++ % batches.length]!, { source: "local" }),
    );
  });

  for (const [name, options] of [
    ["binding.commit.insert", { source: "local" }],
    ["binding.commit.insert.no_changes", { includeChanges: false, source: "local" }],
    ["binding.commit.insert.remote", { source: "remote" }],
  ] as const) {
    benchScenario(name, async () => {
      const harness = await createBindingBenchHarness({ seedRows: 0 });
      const batches = bindingInsertBatches(harness.channel);
      let sequence = 0;
      return bindingCase(harness, () =>
        bindingCommit(harness, batches[sequence++ % batches.length]!, { ...options }),
      );
    });
  }

  benchScenario("binding.mutation.fresh", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    let sequence = 0;
    return bindingCase(harness, () => {
      const index = sequence++;
      return harness.binding.mutation().cacheWrite({
        args: `{"body":"message ${index}","channel":"${harness.channel}","sequence":${index}}`,
        mutationId: `bench-mutation:${index}`,
        name: "messages:send",
      });
    });
  });

  benchScenario("binding.commit.insert.inline", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    const writes = bindingInsertOneDocWrites(harness.channel);
    let sequence = 0;
    return bindingCase(harness, () =>
      bindingCommitOneDocWrite(harness, writes[sequence++ % writes.length]!, {
        source: "local",
      }),
    );
  });

  registerBindingInlineMutationScenarios();

  benchScenario("binding.commit.empty", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    return bindingCase(harness, () =>
      bindingCommit(harness, emptyBindingBatch(), { source: "remote" }),
    );
  });

  benchScenario("binding.commit.empty.local", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    return bindingCase(harness, () =>
      bindingCommit(harness, emptyBindingBatch(), { includeChanges: false, source: "local" }),
    );
  });

  benchScenario("binding.commit.empty.with_id", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    const batch = emptyBindingBatch();
    let sequence = 0;
    return bindingCase(harness, () => {
      const index = sequence++;
      return bindingCommit(harness, batch, {
        includeChanges: false,
        mutationArgs: `{"sequence":${index}}`,
        mutationId: `bench-empty-commit:${index}`,
        mutationName: "messages:noop",
        mutationResult: "null",
        mutationIsFresh: true,
        source: "local",
      });
    });
  });

  registerBindingOpenScenarios();
}

/**
 * The four inline variants isolate how much of a fresh-mutation commit is argument encoding, id
 * minting, and result encoding, so each one holds exactly one of those precomputed.
 */
const inlineMutationVariants = [
  { args: "live", id: "live", result: "live", suffix: "" },
  { args: "precomputed", id: "precomputed", result: "precomputed", suffix: ".precomputed" },
  { args: "precomputed", id: "live", result: "live", suffix: ".precomputed_args" },
  { args: "live", id: "live", result: "precomputed", suffix: ".precomputed_result" },
] as const;

function registerBindingInlineMutationScenarios(): void {
  for (const variant of inlineMutationVariants) {
    const name = `binding.commit.insert.inline.with_id${variant.suffix}`;
    benchScenario(name, async () => {
      const harness = await createBindingBenchHarness({ seedRows: 0 });
      const writes = bindingInsertOneDocWrites(harness.channel);
      const metadata = Array.from({ length: totalIterations }, (_, index) => ({
        args: `{"body":"message ${index}","channel":"${harness.channel}","sequence":${index}}`,
        id: `bench-commit-precomputed:${index}`,
        result: `"${benchId(index)}"`,
      }));
      let sequence = 0;
      return bindingCase(harness, () => {
        const index = sequence++;
        const item = metadata[index % metadata.length]!;
        return bindingCommitOneDocWrite(harness, writes[index % writes.length]!, {
          mutationArgs:
            variant.args === "precomputed"
              ? item.args
              : `{"body":"message ${index}","channel":"${harness.channel}","sequence":${index}}`,
          mutationId: variant.id === "precomputed" ? item.id : `${name}:${index}`,
          mutationName: "messages:send",
          mutationResult: variant.result === "precomputed" ? item.result : `"${benchId(index)}"`,
          mutationIsFresh: true,
          source: "local",
        });
      });
    });
  }

  benchScenario("binding.commit.insert.inline.with_id.lookup", async () => {
    const harness = await createBindingBenchHarness({ seedRows: 0 });
    const writes = bindingInsertOneDocWrites(harness.channel);
    let sequence = 0;
    return bindingCase(harness, () => {
      const index = sequence++;
      return bindingCommitOneDocWrite(harness, writes[index % writes.length]!, {
        mutationArgs: `{"body":"message ${index}","channel":"${harness.channel}","sequence":${index}}`,
        mutationId: `bench-commit-lookup:${index}`,
        mutationName: "messages:send",
        mutationResult: `"${benchId(index)}"`,
        source: "local",
      });
    });
  });
}

function registerBindingOpenScenarios(): void {
  benchScenario("binding.open.cold", () =>
    Promise.resolve(
      bindingOpenCase(async (Store) => {
        const binding = await Store.open(temporaryStorePath());
        await Promise.resolve(binding.close());
      }),
    ),
  );

  benchScenario("binding.open.warm", async () => {
    const warmPath = await warmBindingStorePath();
    return bindingOpenCase(async (Store) => {
      const binding = await Store.open(warmPath);
      await Promise.resolve(binding.close());
    });
  });

  benchScenario("binding.open_setup.cold", () =>
    Promise.resolve(
      bindingOpenCase(async (Store) => {
        const binding = await Store.open(temporaryStorePath());
        try {
          await binding.setup(runtimeBenchStoreSchema);
        } finally {
          await Promise.resolve(binding.close());
        }
      }),
    ),
  );

  benchScenario("binding.open_setup.warm", async () => {
    const warmPath = await warmBindingStorePath();
    return bindingOpenCase(async (Store) => {
      const binding = await Store.open(warmPath);
      try {
        await binding.setup(runtimeBenchStoreSchema);
      } finally {
        await Promise.resolve(binding.close());
      }
    });
  });
}

function runtimeCase(
  harness: RuntimeBenchHarness,
  run: () => unknown,
  phases?: MutationTimingRecorder,
): BenchCase {
  return { close: () => harness.close(), phases, readCacheStats: harness.readCacheStats, run };
}

async function watchedPatchCase(
  harness: RuntimeBenchHarness,
  stops: readonly (() => void)[],
  tracker: ReturnType<typeof createWatchTracker>,
  bodyPrefix: string,
): Promise<BenchCase> {
  await tracker.waitForInitial();
  let sequence = 0;
  return watchCase(harness, stops, async () => {
    sequence += 1;
    const settled = tracker.waitForNext();
    await harness.runner.mutation(runtimeBenchRevs.patch, {
      body: `${bodyPrefix}-${sequence}`,
      id: harness.ids[0]!,
      updated: sequence,
    });
    await settled;
  });
}

function watchCase(
  harness: RuntimeBenchHarness,
  stops: readonly (() => void)[],
  run: () => Promise<void>,
): BenchCase {
  return {
    close: async () => {
      for (const stop of stops) stop();
      await harness.close();
    },
    readCacheStats: harness.readCacheStats,
    run,
  };
}

function adapterCase(harness: AdapterBenchHarness, run: () => unknown): BenchCase {
  return { close: () => harness.close(), readCacheStats: harness.readCacheStats, run };
}

function bindingCase(harness: BindingBenchHarness, run: () => unknown): BenchCase {
  return { close: () => harness.close(), run };
}

function bindingOpenCase(run: (store: NativeStoreFactory) => Promise<void>): BenchCase {
  const Store = nativeModule().Store;
  return { run: () => run(Store) };
}

async function warmBindingStorePath(): Promise<string> {
  const path = temporaryStorePath();
  const binding = await nativeModule().Store.open(path);
  await binding.setup(runtimeBenchStoreSchema);
  await Promise.resolve(binding.close());
  return path;
}

async function bindingTextSamples(): Promise<{
  harness: BindingBenchHarness;
  samples: string[];
}> {
  const harness = await createBindingBenchHarness({ seedRows: options.rows });
  const resumeMax = Math.max(1, harness.ids.length - 1_002);
  const count = Math.min(64, Math.max(1, resumeMax));
  const samples: string[] = [];
  for (let index = 0; index < count; index += 1) {
    const page = await bindingDocPageRead(harness, resumeSpec(harness.channel, index));
    samples.push(page.text);
  }
  return { harness, samples };
}

function resumeSpec(channel: string, index: number): BindingReadSpec {
  return {
    table: "messages",
    index: "by_channel",
    bounds: [bindingEq(channel)],
    order: "asc",
    pageSize: 1_000,
    resumeAfterKey: [{ text: channel }, { real: index + 1 }, { text: benchId(index) }],
  };
}

function storageInsertsWithId(
  channel: string,
  body: string,
  mutationPrefix: string,
): Array<{ args: string; commit: OneDocWriteCommit; mutationId: string; result: string }> {
  return Array.from({ length: totalIterations }, (_, index) => {
    const id = benchId(index);
    return {
      args: `{"body":"${body}-${index}","channel":"${channel}","sequence":${index}}`,
      commit: {
        fresh: true,
        docWrite: adapterWrite(id, channel, index, `${body}-${index}`),
      } satisfies OneDocWriteCommit,
      mutationId: `${mutationPrefix}:${index}`,
      result: `"${id}"`,
    };
  });
}

function adapterInsertBatches(channel: string): WriteBatch[] {
  return Array.from({ length: totalIterations }, (_, index) => ({
    docWrites: [adapterWrite(benchId(index), channel, index)],
    freshIds: [{ table: "messages", id: benchId(index) }],
    deletes: [],
  }));
}

function adapterPatchBatches(
  harness: AdapterBenchHarness,
  bodyPrefix: string,
  dataOnly: boolean,
): WriteBatch[] {
  return Array.from({ length: totalIterations }, (_, batchIndex) => {
    const index = batchIndex % harness.ids.length;
    const id = harness.ids[index]!;
    return {
      docWrites: [adapterWrite(id, harness.channel, index, `${bodyPrefix}-${batchIndex + 1}`)],
      ...(dataOnly ? { dataOnlyIds: [{ table: "messages", id }] } : {}),
      deletes: [],
    };
  });
}

function bindingInsertBatches(channel: string): BindingWriteBatch[] {
  return Array.from({ length: totalIterations }, (_, index) => ({
    docWrites: [bindingWrite(benchId(index), channel, index)],
    deletes: [],
    freshIds: [{ table: "messages", id: benchId(index) }],
    idMappings: [],
  }));
}

function bindingPatchBatches(
  harness: BindingBenchHarness,
  bodyPrefix: string,
  dataOnly: boolean,
): BindingWriteBatch[] {
  return Array.from({ length: totalIterations }, (_, batchIndex) => {
    const index = batchIndex % harness.ids.length;
    const id = harness.ids[index]!;
    return {
      docWrites: [bindingWrite(id, harness.channel, index, `${bodyPrefix}-${batchIndex + 1}`)],
      ...(dataOnly ? { dataOnlyIds: [{ table: "messages", id }] } : {}),
      deletes: [],
      freshIds: [],
      idMappings: [],
    };
  });
}

function emptyBindingBatch(): BindingWriteBatch {
  return { docWrites: [], deletes: [], freshIds: [], idMappings: [] };
}

function bindingDocPageRead(harness: BindingBenchHarness, spec: BindingReadSpec) {
  return harness.binding.doc().pageRead(spec);
}

function bindingDocCountRead(harness: BindingBenchHarness, spec: BindingCountSpec) {
  return harness.binding.doc().countRead(spec);
}

function bindingCommit(
  harness: BindingBenchHarness,
  batch: BindingWriteBatch,
  commitOptions: BindingCommitOptions,
) {
  return harness.binding.commit(batch, commitOptions);
}

interface BindingOneDocWrite {
  batch: BindingWriteBatch;
  encodedCols: Uint8Array;
}

/** One insert per iteration, each carrying the encoded index keys the one-row shortcut takes. */
function bindingInsertOneDocWrites(channel: string): BindingOneDocWrite[] {
  return bindingInsertBatches(channel).map((batch, sequence) => ({
    batch,
    encodedCols: ColKeys.encode({ idx_channel: channel, idx_sequence: sequence }),
  }));
}

function bindingCommitOneDocWrite(
  harness: BindingBenchHarness,
  write: BindingOneDocWrite,
  commitOptions: BindingCommitOptions,
) {
  const docWrite = write.batch.docWrites[0]!;
  const doc = harness.binding.doc();
  if (!doc.commit) throw new Error("the native binding has no one-document commit");
  return doc.commit({
    table: docWrite.table,
    id: docWrite.id,
    data: docWrite.data,
    encodedCols: write.encodedCols,
    creationTime: docWrite.creationTime,
    source: commitOptions.source,
    mutationId: commitOptions.mutationId,
    mutationName: commitOptions.mutationName,
    mutationArgs: commitOptions.mutationArgs,
    mutationResult: commitOptions.mutationResult,
    fresh: write.batch.freshIds.length === 1,
    dataOnly: write.batch.dataOnlyIds?.length === 1,
    mutationIsFresh: commitOptions.mutationIsFresh,
  });
}

/**
 * The same traversal `Value.freeze` performs, minus `Object.freeze` and
 * the shareable bookkeeping. Subtracting this from the freeze scenarios says
 * how much of their cost is the walk — which folding into `Value.revive` could
 * remove — and how much is the freeze itself, which folding cannot.
 */
function walkTouchingEveryNode(value: unknown): number {
  if (value === null || typeof value !== "object") return 1;
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return 1;
  let seen = 1;
  if (Array.isArray(value)) {
    for (const entry of value) seen += walkTouchingEveryNode(entry);
  } else {
    for (const key of Object.keys(value)) {
      seen += walkTouchingEveryNode((value as Record<string, unknown>)[key]);
    }
  }
  return seen;
}

function parseReviveDocs(text: string): Record<string, unknown>[] {
  const docs = JSON.parse(text) as Record<string, unknown>[];
  for (const doc of docs) Value.revive(doc);
  return docs;
}

async function createClientBenchHarness(harnessOptions: RuntimeBenchHarnessOptions = {}): Promise<{
  channel: string;
  client: ConvexEmbeddedClient;
  close(): Promise<void>;
  ids: string[];
}> {
  const client = new ConvexEmbeddedClient({
    modules: { messages: benchModules },
    native: nativeModule(),
    path: temporaryStorePath(),
    schema: benchSchema,
  });
  try {
    await client.open();
    const channel = harnessOptions.channel ?? "general";
    const ids: string[] = [];
    for (
      let remaining = harnessOptions.seedRows ?? 0;
      remaining > 0;
      remaining -= clientSeedBatchRows
    ) {
      ids.push(
        ...(await client.mutation(clientSeed, {
          channel,
          rows: Math.min(remaining, clientSeedBatchRows),
        })),
      );
    }
    return { channel, client, close: () => client.close(), ids };
  } catch (error) {
    try {
      await client.close();
    } catch {
      // Preserve the setup error after a best-effort cleanup of a partially opened client.
    }
    throw error;
  }
}

function createMutationTimingRecorder(enabled: boolean, runner: Runner): MutationTimingRecorder {
  if (!enabled) return { means: () => undefined, reset: () => undefined };
  const totals = new Map<string, number>();
  let count = 0;
  runner.trace.subscribe((span) => {
    if (span.name !== "runner.mutation" || span.end === undefined) return;
    count += 1;
    for (const key of mutationTimingPhases) {
      const value = key === "total_ms" ? span.end - span.start : Number(span.attributes[key] ?? 0);
      totals.set(key, (totals.get(key) ?? 0) + value);
    }
  });
  return {
    means() {
      if (count === 0) return undefined;
      const means: Partial<Record<string, number>> = {};
      for (const key of mutationTimingPhases) means[key] = (totals.get(key) ?? 0) / count;
      return means;
    },
    reset() {
      count = 0;
      totals.clear();
    },
  };
}

function mutationIdOption(mutationId: string): RunMutationOptions {
  return { mutationIsFresh: true, mutationId };
}

function createWatchTracker(expected: number): {
  callback(): void;
  initialized(): boolean;
  waitForInitial(): Promise<void>;
  waitForNext(): Promise<void>;
} {
  let initialSeen = 0;
  let initialResolve: (() => void) | undefined;
  const initial = new Promise<void>((resolve) => {
    initialResolve = resolve;
  });
  let remaining = 0;
  let resolveNext: (() => void) | undefined;
  return {
    callback() {
      if (initialSeen < expected) {
        initialSeen += 1;
        if (initialSeen === expected) initialResolve?.();
        return;
      }
      if (!remaining) return;
      remaining -= 1;
      if (!remaining) resolveNext?.();
    },
    initialized: () => initialSeen >= expected,
    waitForInitial: () => initial,
    waitForNext() {
      if (remaining) throw new Error("watch benchmark already waiting for an update");
      remaining = expected;
      return new Promise<void>((resolve) => {
        resolveNext = resolve;
      });
    },
  };
}
import { nativeModule } from "../testkit/native";
