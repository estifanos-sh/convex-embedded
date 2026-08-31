import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { parseManifest, type Container, type Group } from "../src/conformance.js";
import { bytesFromHex, encodeGroup, ReferenceCodecError } from "./support/reference-codec.js";
import { SemanticSubject, type SemanticRejectionCode } from "./support/semantic-subject.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;
const manifest = parseManifest(readJson("manifest.json"));

export type SemanticInvalidCorpus = {
  format: "convex-crdt-semantic-invalid/v1";
  cases: {
    name: string;
    epoch: string;
    containers: Container[];
    accepted: Group[];
    attempt: Group;
    expected: { code: SemanticRejectionCode };
  }[];
};
export type SemanticBatchInvalidCorpus = {
  format: "convex-crdt-semantic-batch-invalid/v1";
  cases: {
    name: string;
    epoch: string;
    containers: Container[];
    accepted: Group[];
    attempt: Group[];
    corrected: Group[];
    expected: { code: SemanticRejectionCode };
  }[];
};

describe("shared semantic-invalid corpus", () => {
  for (const { path } of manifest.invalid.filter(({ path }) =>
    path.startsWith("invalid/semantic/"),
  )) {
    const corpus = readJson(path) as SemanticInvalidCorpus | SemanticBatchInvalidCorpus;
    if (corpus.format === "convex-crdt-semantic-batch-invalid/v1") {
      it(`${path} permits a corrected adversarial candidate after atomic rejection`, () => {
        expect(corpus.cases.length).toBeGreaterThan(0);
        for (const vector of corpus.cases) {
          expect(
            vector.corrected.map(({ id }) => id),
            `${vector.name} corrected group ids`,
          ).toEqual(vector.attempt.map(({ id }) => id));
          let subject = new SemanticSubject(vector.epoch, vector.containers);
          for (const accepted of vector.accepted) {
            expect(subject.deliver(encodeGroup(accepted)), vector.name).toEqual({
              status: "applied",
              activated: [],
            });
          }
          const beforeCounts = subject.durableCounts();
          const before = subject.observe();
          const attempt = vector.attempt.map((group) => encodeGroup(group));
          expect(subject.deliverBatch(attempt), vector.name).toEqual({
            status: "rejected",
            code: vector.expected.code,
          });
          expect(subject.durableCounts(), vector.name).toEqual(beforeCounts);
          expect(subject.observe(), vector.name).toEqual(before);

          subject = subject.reopen();
          expect(subject.durableCounts(), vector.name).toEqual(beforeCounts);
          expect(subject.observe(), vector.name).toEqual(before);
          expect(subject.deliverBatch(attempt), vector.name).toEqual({
            status: "rejected",
            code: vector.expected.code,
          });
          expect(subject.durableCounts(), vector.name).toEqual(beforeCounts);
          expect(subject.observe(), vector.name).toEqual(before);

          expect(
            subject.deliverBatch(vector.corrected.map((group) => encodeGroup(group))),
            vector.name,
          ).toEqual({ status: "applied", activated: [] });
          expect(subject.durableCounts(), vector.name).toEqual({
            applied: beforeCounts.applied + vector.corrected.length,
            settlements: beforeCounts.settlements + vector.corrected.length,
          });
        }
      });
      continue;
    }
    it(`${path} has exact codes, rollback, reopen, and retry for every stateful case`, () => {
      expect(corpus.format).toBe("convex-crdt-semantic-invalid/v1");
      expect(corpus.cases.length).toBeGreaterThan(0);
      for (const vector of corpus.cases) {
        let subject = new SemanticSubject(vector.epoch, vector.containers);
        for (const accepted of vector.accepted) {
          expect(subject.deliver(encodeGroup(accepted)), vector.name).toEqual({
            status: "applied",
            activated: [],
          });
        }
        const beforeCount = subject.durableCount();
        const before = subject.observe();
        expect(subject.deliver(encodeGroup(vector.attempt)), vector.name).toEqual({
          status: "rejected",
          code: vector.expected.code,
        });
        expect(subject.durableCount(), vector.name).toBe(beforeCount);
        expect(subject.observe(), vector.name).toEqual(before);
        subject = subject.reopen();
        expect(subject.durableCount(), vector.name).toBe(beforeCount);
        expect(subject.observe(), vector.name).toEqual(before);
        expect(subject.deliver(encodeGroup(vector.attempt)), vector.name).toEqual({
          status: "rejected",
          code: vector.expected.code,
        });
        expect(subject.durableCount(), vector.name).toBe(beforeCount);
      }
    });
  }

  it("codec rejection remains distinct and precedes semantic validation", () => {
    const vector = readJson("invalid/group-bytes/truncated.json") as {
      inputHex: string;
      expected: { code: string };
    };
    const subject = new SemanticSubject("1", [{ id: "value", kind: "register" }]);
    try {
      subject.deliver(bytesFromHex(vector.inputHex));
      throw new Error("malformed bytes were accepted");
    } catch (error) {
      expect(error).toBeInstanceOf(ReferenceCodecError);
      expect((error as ReferenceCodecError).code).toBe(vector.expected.code);
    }
    expect(subject.reopen().durableCount()).toBe(0);
  });
});
