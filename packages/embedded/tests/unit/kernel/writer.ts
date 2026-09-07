import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import { hex } from "../../../src/kernel/identity.js";
import {
  crashState,
  crc32,
  decodeWriterRecord,
  DurableWriter,
  encodeWriterRecord,
  MAX_COUNTER,
  MESSAGES,
  mintActor,
  type CrashBoundary,
  type Entropy,
} from "../../../src/kernel/writer.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/writer-identity.json", import.meta.url),
    "utf8",
  ),
) as {
  epoch: string;
  entropy: {
    zeroActor: string;
    primaryActor: string;
    concurrentActor: string;
    restoredActor: string;
    drawLimit: number;
  };
  crashOutcomes: { boundary: CrashBoundary; state: string }[];
  expected: {
    ordinary: { id: string; operationId: string };
    visibility: { id: string; operationId: string; targetGroupId: string; visible: boolean };
    concurrent: { id: string; operationId: string };
    envelope: { id: string; groupId: string; bodyHex: string; byteLength: number; sha256: string };
    maximumCounter: string;
    maximumGroup: { id: string; operationId: string };
    exhaustedState: string;
    restoredEpoch: string;
    restored: { id: string; operationId: string };
    writerRecord: Record<string, { bytesHex: string; byteLength: number; checksum: string }>;
    errors: Record<string, string>;
    copy: { identical: string; divergent: string; locallyDetectable: boolean };
    eviction: { state: string; counter: string };
    corruption: Record<string, string | boolean>;
  };
};

const spec = corpus.expected;
const draws = (...actors: string[]): Entropy => ({
  draws: actors,
  limit: corpus.entropy.drawLimit,
});

const primary = () => draws(corpus.entropy.primaryActor);

describe("minting an actor", () => {
  it("refuses an all-zero draw and keeps looking", () => {
    // An all-zero actor is not a valid identity anywhere in v1.
    const actor = mintActor(draws(corpus.entropy.zeroActor, corpus.entropy.primaryActor));
    expect(hex(actor)).toBe(corpus.entropy.primaryActor);
  });

  it("fails closed rather than falling back to something derived", () => {
    // An actor that was not random is one two devices could both produce, which is a fork waiting
    // to happen. Better to refuse to write at all.
    const exhausted = draws(...Array.from({ length: 20 }, () => corpus.entropy.zeroActor));
    expect(() => mintActor(exhausted)).toThrow(spec.errors.entropy);
  });
});

describe("the durable writer record", () => {
  for (const [label, record] of Object.entries(spec.writerRecord)) {
    if (label === "format") continue;
    it(`encodes and checksums the ${label} record`, () => {
      const decoded = decodeWriterRecord(Buffer.from(record.bytesHex, "hex"));
      const bytes = encodeWriterRecord(decoded);
      expect(hex(bytes)).toBe(record.bytesHex);
      expect(bytes.length).toBe(record.byteLength);
      expect(crc32(bytes)).toBe(record.checksum);
    });
  }

  it("refuses a record it cannot read rather than guessing", () => {
    const good = Buffer.from(spec.writerRecord.initial!.bytesHex, "hex");
    // A truncated record, an unknown version, and an unknown state each fail closed. Guessing a
    // counter that lands on one already used forks the actor, and no merge undoes that.
    expect(() => decodeWriterRecord(good.subarray(0, 20))).toThrow(spec.errors.corrupt);
    const wrongVersion = Buffer.from(good);
    wrongVersion[0] = 9;
    expect(() => decodeWriterRecord(wrongVersion)).toThrow(spec.errors.corrupt);
    const wrongState = Buffer.from(good);
    wrongState[17] = 7;
    expect(() => decodeWriterRecord(wrongState)).toThrow(spec.errors.corrupt);
  });
});

describe("authoring under one exclusive writer", () => {
  it("mints its first group and operation identities", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    expect(writer.createGroup()).toEqual(spec.ordinary);
    expect(hex(writer.bytes)).toBe(spec.writerRecord.initial!.bytesHex.replace(/00$/u, "01"));
  });

  it("authors a visibility control as its own group against a causal prior", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    const ordinary = writer.createGroup();
    const control = writer.assignVisibility(ordinary.id, false);
    expect(control).toEqual(spec.visibility);
    // Its own counter: a control is a separate sole-operation group, never mixed into the group it
    // is about.
    expect(control.id).not.toBe(ordinary.id);
  });

  it("refuses a control over another actor's group, or over one that is not prior", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    const ordinary = writer.createGroup();
    // A control that could hide a peer's group would let one writer rewrite what others said.
    expect(() => writer.assignVisibility(`${corpus.entropy.concurrentActor}:0`, false)).toThrow(
      spec.errors.foreignTarget,
    );
    // Hiding a group that does not yet exist would be a claim about the future.
    expect(() => writer.assignVisibility(`${hex(writer.bytes.slice(1, 17))}:99`, false)).toThrow(
      spec.errors.nonPriorTarget,
    );
    expect(ordinary.id).toBeDefined();
  });

  it("refuses a second open writer on the same field", () => {
    // Two open writers would each believe they owned the counter sequence. Concurrency is a second
    // actor, not a second holder of the first.
    const writer = new DurableWriter();
    writer.open(primary());
    expect(() => writer.open(primary())).toThrow(spec.errors.exclusiveWriter);
  });

  it("gives a genuinely concurrent writer its own actor", () => {
    const other = new DurableWriter();
    other.open(draws(corpus.entropy.concurrentActor));
    expect(other.createGroup()).toEqual(spec.concurrent);
  });

  it("recovers its actor and next counter across a reopen", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    const first = writer.createGroup();
    writer.close();
    // Reopening must not mint: a fresh actor per reload manufactures a new writer head every time
    // and loses the same-actor visibility targets the old one could still name.
    writer.open(draws(corpus.entropy.concurrentActor));
    const second = writer.createGroup();
    expect(second.id.split(":")[0]).toBe(first.id.split(":")[0]);
    expect(BigInt(second.id.split(":")[1]!)).toBe(BigInt(first.id.split(":")[1]!) + 1n);
  });
});

describe("the end of an actor's counter sequence", () => {
  it("uses the maximum counter once, then is exhausted", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    const record = decodeWriterRecord(writer.bytes);
    // Fast-forward the durable record rather than authoring 2^64 groups.
    const at = encodeWriterRecord({ ...record, counter: MAX_COUNTER });
    const reopened = new DurableWriter();
    reopened.open(primary());
    Object.assign(reopened as unknown as { record: unknown }, {
      record: decodeWriterRecord(at),
    });
    expect(reopened.createGroup()).toEqual(spec.maximumGroup);
    expect(reopened.state).toBe(spec.exhaustedState);
    // Wrapping would reissue every identity the actor ever had.
    expect(() => reopened.createGroup()).toThrow(spec.errors.counter);
    expect(BigInt(spec.maximumCounter)).toBe(MAX_COUNTER);
  });
});

describe("what a crash leaves behind", () => {
  for (const outcome of corpus.crashOutcomes) {
    it(`leaves ${outcome.state} at ${outcome.boundary}`, () => {
      expect(crashState(outcome.boundary)).toBe(outcome.state);
    });
  }

  it("spends a counter once its reservation commits, whatever followed", () => {
    // A gap costs nothing. Reusing a reserved counter is the one unrecoverable mistake: two groups
    // under one identity is a fork of the actor's history.
    const after = corpus.crashOutcomes.filter(
      (each) => each.boundary !== "counterReserve.beforeCommit",
    );
    for (const outcome of after) expect(outcome.state).not.toBe("counterReusable");
    expect(crashState("counterReserve.beforeCommit")).toBe("counterReusable");
  });

  it("publishes a group and its envelope in one transaction", () => {
    // Part way through leaves the gap and nothing else; only a committed publish leaves an envelope.
    expect(crashState("groupPublish.afterGroupWrite")).toBe("gapOnly");
    expect(crashState("groupPublish.afterEnvelopeWrite")).toBe("gapOnly");
    expect(crashState("groupPublish.afterCommit")).toBe("exactEnvelope");
  });
});

describe("restore, eviction and corruption", () => {
  it("mints a new actor on restore rather than continuing the old sequence", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    writer.createGroup();
    writer.restore(draws(corpus.entropy.restoredActor));
    // A restored epoch is a different history; continuing the counter would let two generations
    // share one identity.
    expect(writer.createGroup()).toEqual(spec.restored);
    expect(hex(writer.bytes)).toBe(spec.writerRecord.restored!.bytesHex.replace(/00$/u, "01"));
    expect(BigInt(spec.restoredEpoch)).toBeGreaterThan(BigInt(corpus.epoch));
  });

  it("stops naming pre-restore groups as visibility targets", () => {
    // The restored epoch is a different generation, and the new actor never authored the old
    // groups. A control naming one would be this actor claiming authority over content it did not
    // write, which is exactly what actor-scoped visibility exists to prevent.
    const writer = new DurableWriter();
    writer.open(primary());
    const before = writer.createGroup();
    writer.restore(draws(corpus.entropy.restoredActor));
    expect(() => writer.assignVisibility(before.id, false)).toThrow(spec.errors.foreignTarget);

    // A group authored after the restore is a legitimate target again.
    const after = writer.createGroup();
    expect(writer.assignVisibility(after.id, false).targetGroupId).toBe(after.id);
  });

  it("starts fresh after eviction without retiring anything", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    writer.createGroup();
    writer.evict();
    writer.open(draws(corpus.entropy.concurrentActor));
    // Fresh, at counter zero. The old actor's authored work may still exist and its hosted binding
    // stays; what is gone is only this device's ability to keep writing as it.
    expect(writer.createGroup().id.endsWith(`:${spec.eviction.counter}`)).toBe(true);
    expect(spec.eviction.state).toBe("fresh");
  });

  it("fails closed on corruption and keeps the bytes", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    writer.createGroup();
    writer.markCorrupt();
    expect(() => writer.open(primary())).toThrow(spec.errors.corrupt);
    // Discarding the bytes would destroy the only evidence of what the counter had reached, which
    // is exactly what a repair needs.
    expect(writer.preservesBytes).toBe(spec.corruption.preservesBytes);
    expect(spec.corruption.state).toBe("failClosed");
    expect(spec.corruption.unresolvedEnvelopeState).toBe("failClosed");
    expect(spec.corruption.preservesEnvelopeEvidence).toBe(true);
  });

  it("cannot tell a copied writer from itself, and says so", () => {
    // Two devices holding one actor's state are indistinguishable locally. The fixture records that
    // plainly: an identical copy is a duplicate the host absorbs, a divergent one is an identity
    // conflict the host refuses, and neither is detectable here.
    expect(spec.copy.locallyDetectable).toBe(false);
    expect(spec.copy.identical).toBe("duplicate");
    expect(spec.copy.divergent).toBe("identityConflict");
  });
});

describe("the envelope a published group carries", () => {
  it("records its own bytes and their digest", () => {
    const writer = new DurableWriter();
    writer.open(primary());
    const group = writer.createGroup();
    const digest = createHash("sha256")
      .update(Buffer.from(spec.envelope.bodyHex, "hex"))
      .digest("hex");
    expect(writer.publish(group.id, spec.envelope.bodyHex, digest)).toEqual(spec.envelope);
    expect(digest).toBe(spec.envelope.sha256);
  });

  it("registers every message the contract names", () => {
    for (const [code, message] of Object.entries(spec.errors)) {
      expect(MESSAGES[code as keyof typeof MESSAGES], code).toBe(message);
    }
  });
});
