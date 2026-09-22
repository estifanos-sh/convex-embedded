import { Value } from "../../src/runtime/value";
import { describe } from "vitest";

import {
  adapterWrite,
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

describe.skipIf(!layers.has("adapter"))("adapter", () => {
  registerAdapterScenarios();
});

describe.skipIf(!layers.has("binding"))("binding", () => {
  registerBindingScenarios();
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
    let index = 0;
    return runtimeCase(harness, () =>
      harness.runner.mutation(runtimeBenchRevs.patch, {
        body: `patched-${index}`,
        id: harness.ids[index++ % harness.ids.length],
        updated: index,
      }),
    );
  });

  benchScenario("mutation.patch.with_id", async () => {
    const harness = await createHarness({ seedRows: options.rows });
    let index = 0;
    return runtimeCase(harness, () => {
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
    });
  });

  benchScenario("mutation.rewrite_same_row", async () => {
    const harness = await createHarness({ seedRows: 1 });
    let sequence = 0;
    return runtimeCase(harness, () => {
      sequence += 1;
      return harness.runner.mutation(runtimeBenchRevs.patch, {
        body: `rewrite-${sequence}`,
        id: harness.ids[0]!,
        updated: sequence,
      });
    });
  });

  registerInsertMutations(createHarness);

  benchScenario("mutation.read_your_writes", async () => {
    const harness = await createHarness({ seedRows: 0 });
    let sequence = 0;
    return runtimeCase(harness, () =>
      harness.runner.mutation(runtimeBenchRevs.readYourWrites, {
        body: `ryw-${sequence}`,
        channel: harness.channel,
        sequence: sequence++,
      }),
    );
  });
}

function registerInsertMutations(createHarness: HarnessFactory): void {
  benchScenario("mutation.insert", async () => {
    const harness = await createHarness({ seedRows: 0 });
    let sequence = 0;
    return runtimeCase(harness, () =>
      harness.runner.mutation(runtimeBenchRevs.insert, {
        body: `inserted-${sequence}`,
        channel: harness.channel,
        sequence: sequence++,
      }),
    );
  });

  benchScenario("mutation.insert.with_id", async () => {
    const harness = await createHarness({ seedRows: 0 });
    let sequence = 0;
    return runtimeCase(harness, () => {
      const id = sequence++;
      return harness.runner.mutation(
        runtimeBenchRevs.insert,
        { body: `inserted-with-id-${id}`, channel: harness.channel, sequence: id },
        mutationIdOption(`bench:${id}`),
      );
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

function runtimeCase(harness: RuntimeBenchHarness, run: () => unknown): BenchCase {
  return { close: () => harness.close(), readCacheStats: harness.readCacheStats, run };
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

function mutationIdOption(mutationId: string): RunMutationOptions {
  return { mutationIsFresh: true, mutationId };
}

import { nativeModule } from "../testkit/native";
