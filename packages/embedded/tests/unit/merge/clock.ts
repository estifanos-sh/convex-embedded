import { derivedHeight, u32be } from "../../testkit/merge/identity.js";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { ClockTrie, clockRoot, contextRoot, type ClockEntry } from "../../../src/merge/clock.js";
import { concat, fromHex } from "../../../src/merge/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL(
      "../../../../../protocol/merge/maintenance/checkpoint-causal-context.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as {
  contexts: {
    name: string;
    lineage: string;
    epoch: string;
    entryRuns: {
      startActorId: string;
      count: number;
      throughCounter: string;
      terminalHeight: string;
    }[];
    expectedRoot: string;
  }[];
  heightDerivation: {
    name: string;
    context: string;
    expected: { status: string; causalHeight?: string };
  }[];
  lineages: { label: string; kind: string; table: string; hostedRowId: string; field: string }[];
};

const encoder = new TextEncoder();
/** The corpus names lineages by label; the key is derived from the parts, as production does. */
const lineageKey = async (label: string): Promise<Uint8Array> => {
  const lineage = corpus.lineages.find((candidate) => candidate.label === label)!;
  const parts = [lineage.table, lineage.hostedRowId, lineage.field].map((part) =>
    encoder.encode(part),
  );
  const body = concat(...parts.flatMap((part) => [u32be(part.length), part]));
  const bytes = concat(
    encoder.encode("convex-embedded/merge/field-lineage-key\0"),
    Uint8Array.of(0),
    u32be(body.length),
    body,
  );
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await crypto.subtle.digest("SHA-256", copy as ArrayBuffer));
};

/** Runs expand to one leaf per actor, counting up from the run's starting actor. */
const expand = (runs: (typeof corpus.contexts)[number]["entryRuns"]): ClockEntry[] =>
  runs.flatMap((run) => {
    const start = BigInt(`0x${run.startActorId}`);
    return Array.from({ length: run.count }, (_, offset) => ({
      actor: fromHex((start + BigInt(offset)).toString(16).padStart(32, "0")),
      counter: BigInt(run.throughCounter),
      height: BigInt(run.terminalHeight),
    }));
  });

describe("sparse causal-context clock", () => {
  it("reproduces every published context root", async () => {
    expect(corpus.contexts.length).toBeGreaterThan(0);
    for (const context of corpus.contexts) {
      const key = await lineageKey(context.lineage);
      expect(contextRoot(key, BigInt(context.epoch), expand(context.entryRuns)), context.name).toBe(
        context.expectedRoot,
      );
    }
  });

  it("reaches every published root one entry at a time through the persistent trie", async () => {
    for (const context of corpus.contexts) {
      const key = await lineageKey(context.lineage);
      const entries = expand(context.entryRuns);
      // Insert in an order unrelated to the sorted trie order, replacing some actors on the way,
      // so the incremental path covers what the batch build derives from the final set alone.
      const shuffled = [...entries].reverse();
      let trie = ClockTrie.EMPTY;
      for (const entry of shuffled) {
        trie = trie.with({ ...entry, counter: entry.counter + 7n, height: 0n });
      }
      for (const entry of shuffled) trie = trie.with(entry);
      expect(trie.contextRoot(key, BigInt(context.epoch)), context.name).toBe(context.expectedRoot);
    }
    expect(ClockTrie.EMPTY.contextRoot(new Uint8Array(32), 0n)).toBe(
      contextRoot(new Uint8Array(32), 0n, []),
    );
  });

  it("derives a group's height from the maximum its context proves", async () => {
    for (const vector of corpus.heightDerivation) {
      if (vector.expected.status !== "derived") continue;
      const context = corpus.contexts.find((candidate) => candidate.name === vector.context)!;
      const { max } = clockRoot(expand(context.entryRuns));
      expect(derivedHeight(max).toString(), vector.name).toBe(vector.expected.causalHeight);
    }
  });
});
