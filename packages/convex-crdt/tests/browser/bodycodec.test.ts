import {
  decodeSemanticGroup,
  equalValueFixtures,
  meterPush,
  parseBodyCodecCorpus,
  readAllocationFixture,
  readCompleteGroupBytesFixture,
  readCompleteGroupFixture,
  readOperationFixture,
  readValueFixture,
  validateAuthorUtf16,
  type OperationBodyCorpus,
  type ValueBodyCorpus,
  type WorkloadBodyCorpus,
} from "@convex-crdt-test/bodycodec";
import { parseScenario } from "@convex-crdt-test/conformance";
import { describe, expect, it } from "vitest";

import operationJson from "../../../../protocol/crdt/v1/production-codec/operation.json";
import valueJson from "../../../../protocol/crdt/v1/production-codec/value.json";
import workloadJson from "../../../../protocol/crdt/v1/production-codec/workload.json";
import { encodeGroup } from "../support/reference-codec.js";
import { evaluateReference } from "../support/reference.js";
import { SemanticSubject } from "../support/semantic-subject.js";

const values = parseBodyCodecCorpus(valueJson) as ValueBodyCorpus;
const operations = parseBodyCodecCorpus(operationJson) as OperationBodyCorpus;
const workloads = parseBodyCodecCorpus(workloadJson) as WorkloadBodyCorpus;

describe("built production body codec contract", () => {
  it("executes the aggregate value-node meter in Chromium", () => {
    const body = [1, 0, 8, 0x80, 0x40];
    for (let index = 0; index < 8192; index += 1) body.push(8, 0);
    const frame = (operationBody: number[]): Uint8Array => {
      const bytes = new Uint8Array(75 + operationBody.length);
      bytes.set([0x43, 0x47, 0x52, 0x50, 1]);
      new DataView(bytes.buffer).setUint32(5, bytes.length);
      bytes[24] = 1;
      bytes.fill(0x42, 41, 73);
      new DataView(bytes.buffer).setUint16(73, 1);
      bytes.set(operationBody, 75);
      return bytes;
    };
    expect(readCompleteGroupBytesFixture(frame(body))).toEqual({ status: "valid" });
    body[body.length - 1] = 1;
    body.push(0);
    expect(readCompleteGroupBytesFixture(frame(body))).toMatchObject({
      status: "rejected",
      code: "limitExceeded",
      meter: "canonicalValueNodesPerGroup",
    });
  });

  for (const vector of values.cases) {
    it(`value: ${vector.name}`, () => {
      expect(readValueFixture(vector.inputHex)).toEqual(vector.expected);
    });
  }

  for (const vector of values.authorStrings) {
    it(`author string: ${vector.name}`, () => {
      expect(validateAuthorUtf16(vector.utf16Hex)).toEqual(vector.expected);
    });
  }

  for (const vector of values.equality) {
    it(`equality: ${vector.name}`, () => {
      expect(equalValueFixtures(vector.leftHex, vector.rightHex)).toBe(vector.equal);
    });
  }

  for (const vector of operations.cases) {
    it(`operation: ${vector.name}`, () => {
      expect(readOperationFixture(vector.inputHex)).toEqual(vector.expected);
    });
  }
  for (const vector of operations.groupCases) {
    it(`complete frame: ${vector.name}`, () => {
      expect(readCompleteGroupFixture(vector.fullHex)).toEqual(vector.expected);
    });
  }

  for (const vector of operations.semanticCases) {
    it(`semantic: ${vector.name}`, () => {
      const decoded = decodeSemanticGroup(vector.fullHex, vector.rootKind);
      if (decoded.status === "rejected") {
        expect(decoded).toEqual(vector.expected);
        return;
      }
      const subject = new SemanticSubject("0", [{ id: "field", kind: vector.rootKind }]);
      const delivered = subject.deliver(encodeGroup(decoded.group));
      if (vector.expected.status === "rejected") {
        expect(delivered).toEqual({ status: "rejected", code: vector.expected.cause });
        return;
      }
      expect(delivered).toEqual({ status: "applied", activated: [] });
      const scenario = parseScenario({
        format: "convex-crdt-scenario/v1",
        law: "container.composition",
        name: vector.name,
        epoch: "0",
        containers: [{ id: "field", kind: vector.rootKind }],
        groups: [decoded.group],
        deliveries: [[decoded.group.id]],
        prefixes: [],
        expected: {},
      });
      expect(evaluateReference(scenario, [decoded.group.id])).toEqual(vector.expected.observation);
    });
  }

  for (const vector of workloads.pushCases) {
    it(`workload: ${vector.name}`, () => {
      const actual = meterPush(vector.members);
      if (vector.expected.status === "valid" && vector.expected.metrics === undefined) {
        expect(actual.status).toBe("valid");
      } else {
        expect(actual).toEqual(vector.expected);
      }
    });
  }

  for (const vector of workloads.allocationCases) {
    it(`allocation: ${vector.name}`, () => {
      expect(readAllocationFixture(vector.kind, vector.inputHex)).toEqual(vector.expected);
    });
  }
});
