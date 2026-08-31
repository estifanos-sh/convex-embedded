import {
  parseManifest,
  parseScenario,
  parseTransitionScenario,
  type Container,
  type Group,
} from "@convex-crdt-test/conformance";
import * as publicRoot from "@estifanos-sh/convex-crdt";
import { describe, expect, it } from "vitest";

import manifestJson from "../../../../protocol/crdt/v1/manifest.json";
import { MaintenanceSubject } from "../support/maintenance-subject.js";
import { parseMaintenanceScenario } from "../support/maintenance.js";
import {
  bytesFromHex,
  decodeGroup,
  encodeGroup,
  hexFromBytes,
  ReferenceCodecError,
  type ReferenceCodecErrorCode,
} from "../support/reference-codec.js";
import { evaluateReference } from "../support/reference.js";
import { SemanticSubject, type SemanticRejectionCode } from "../support/semantic-subject.js";
import { ReferenceSubject, type ConformanceSubject } from "../support/subject.js";
import {
  parseProductionCodecCorpus,
  readAddressFixture,
  readPreludeFixture,
} from "../support/production-codec-fixture.js";
import { deliverAttempt } from "../support/transition.js";

const modules = {
  ...import.meta.glob("../../../../protocol/crdt/v1/cases/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/transitions/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/identity/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/maintenance/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/codec/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/production-codec/**/*.json", {
    eager: true,
    import: "default",
  }),
  ...import.meta.glob("../../../../protocol/crdt/v1/invalid/**/*.json", {
    eager: true,
    import: "default",
  }),
} as Record<string, unknown>;
const corpusPrefix = "../../../../protocol/crdt/v1/";
const manifest = parseManifest(manifestJson);

function readJson(path: string): unknown {
  const value = modules[`${corpusPrefix}${path}`];
  if (value === undefined) throw new Error(`browser bundle is missing corpus file ${path}`);
  return value;
}

type CodecVector = {
  format: "convex-crdt-codec-vector/v1";
  group: Group;
  canonicalHex: string;
};
type InvalidGroupBytes = {
  format: "convex-crdt-invalid/v1";
  entrypoint: "groupBytes";
  inputHex: string;
  expected: { code: ReferenceCodecErrorCode };
};
type SemanticInvalidCorpus = {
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
type SemanticBatchInvalidCorpus = {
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

describe("built package browser portability", () => {
  it("keeps the published root runtime empty", () => {
    expect(Object.keys(publicRoot)).toEqual([]);
  });

  it("runs in a real browser without a Node Buffer shim", () => {
    expect("Buffer" in globalThis).toBe(false);
  });

  for (const { path } of manifest.cases) {
    it(path, () => {
      const scenario = parseScenario(readJson(path));
      expect(manifest.laws).toContain(scenario.law);
      for (const delivery of scenario.deliveries) {
        expect(evaluateReference(scenario, delivery)).toEqual(scenario.expected);
      }
      for (const prefix of scenario.prefixes) {
        expect(evaluateReference(scenario, prefix.delivery)).toEqual(prefix.expected);
      }
    });
  }

  for (const { path } of manifest.transitions) {
    it(path, () => {
      const scenario = parseTransitionScenario(readJson(path));
      let subject: ConformanceSubject = new ReferenceSubject(scenario);
      for (const step of scenario.steps) {
        if (step.type === "deliver") {
          expect(deliverAttempt(subject, scenario, step.attempt)).toEqual(step.expected);
        } else if (step.type === "observe") expect(subject.observe()).toEqual(step.expected);
        else subject = subject.reopen();
      }
    });
  }

  for (const { path } of manifest.maintenance) {
    it(`${path} executes the normative maintenance transition`, () => {
      const scenario = parseMaintenanceScenario(readJson(path));
      for (const law of scenario.laws) expect(manifest.laws).toContain(law);
      let subject = new MaintenanceSubject(scenario);
      for (const step of scenario.steps) {
        if (step.type === "deliver") {
          const attempt = scenario.attempts.find(({ id }) => id === step.attempt);
          if (attempt === undefined) throw new Error(`unknown maintenance attempt ${step.attempt}`);
          expect(subject.deliver(encodeGroup(attempt.group))).toEqual(step.expected);
        } else if (step.type === "maintain") {
          expect(subject.maintain(step.command)).toEqual(step.expected);
        } else if (step.type === "observe") {
          expect(subject.observe()).toEqual(step.expected);
        } else subject = subject.reopen();
      }
    });
  }

  for (const { path } of manifest.codec) {
    it(`${path} has identical canonical bytes`, () => {
      const vector = readJson(path) as CodecVector;
      expect(vector.format).toBe("convex-crdt-codec-vector/v1");
      const bytes = bytesFromHex(vector.canonicalHex);
      expect(encodeGroup(vector.group)).toEqual(bytes);
      expect(decodeGroup(bytes)).toEqual(vector.group);
      expect(hexFromBytes(encodeGroup(decodeGroup(bytes)))).toBe(vector.canonicalHex);
    });
  }

  for (const { path } of manifest.productionCodec.filter(({ path }) =>
    ["production-codec/container-address.json", "production-codec/prelude.json"].includes(path),
  )) {
    it(`${path} preserves the explicit production fixture bytes`, () => {
      const corpus = parseProductionCodecCorpus(readJson(path));
      if (corpus.format === "convex-crdt-production-prelude-vectors/v1") {
        for (const vector of corpus.cases) {
          expect(
            readPreludeFixture(vector.preludeHex, vector.enclosingFrameBytes),
            vector.name,
          ).toEqual(vector.expected);
        }
      } else {
        for (const vector of corpus.cases) {
          expect(readAddressFixture(vector.inputHex), vector.name).toEqual(vector.expected);
        }
      }
    });
  }

  for (const { path } of manifest.invalid.filter(({ path }) =>
    path.startsWith("invalid/group-bytes/"),
  )) {
    it(`${path} rejects with the same typed error`, () => {
      const vector = readJson(path) as InvalidGroupBytes;
      expect(vector.format).toBe("convex-crdt-invalid/v1");
      expect(vector.entrypoint).toBe("groupBytes");
      try {
        decodeGroup(bytesFromHex(vector.inputHex));
        throw new Error(`${path} was accepted`);
      } catch (error) {
        expect(error).toBeInstanceOf(ReferenceCodecError);
        expect((error as ReferenceCodecError).code).toBe(vector.expected.code);
      }
    });
  }

  for (const { path } of manifest.invalid.filter(({ path }) =>
    path.startsWith("invalid/semantic/"),
  )) {
    const corpus = readJson(path) as SemanticInvalidCorpus | SemanticBatchInvalidCorpus;
    if (corpus.format === "convex-crdt-semantic-batch-invalid/v1") {
      it(`${path} atomically rejects structural batches through canonical browser bytes`, () => {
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
    it(`${path} preserves exact semantic codes and state across reopen`, () => {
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
        expect(subject.observe(), vector.name).toEqual(before);
        expect(subject.deliver(encodeGroup(vector.attempt)), vector.name).toEqual({
          status: "rejected",
          code: vector.expected.code,
        });
        expect(subject.durableCount(), vector.name).toBe(beforeCount);
      }
    });
  }
});
