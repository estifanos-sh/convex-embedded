import { readFileSync } from "node:fs";

import { defineTable } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { WIRE_SURFACE } from "../../src/contract/generated";
import {
  CURRENT_WIRE_CONTRACT_ID,
  wireContractId,
  selectWireContractId,
} from "../../src/contract/wire";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";

type RequestVector = {
  name: string;
  json: { request?: Record<string, unknown> } & Record<string, unknown>;
};
type JsonRecord = Record<string, unknown>;
type ValidatorField = { fieldType: unknown; optional: boolean };
type WireShape = { fields: readonly string[]; optional?: readonly string[] };

const corpus = JSON.parse(
  readFileSync(new URL("../../../../protocol/remote/envelopes.json", import.meta.url), "utf8"),
) as {
  contractId: string;
  requests: { pull: RequestVector[]; push: RequestVector[]; upload: RequestVector[] };
  responses: {
    identity: JsonRecord;
    pull: Record<string, JsonRecord>;
    push: Array<JsonRecord & { outcome: string }>;
    upload: JsonRecord;
  };
  rejections: Array<{ name: string; target: string; json: unknown }>;
};

function exactFields(
  value: Record<string, unknown>,
  fields: readonly string[],
  optional: readonly string[] = [],
): boolean {
  const required = fields.filter((field) => !optional.includes(field));
  return (
    required.every((field) => field in value) &&
    Object.keys(value).every((field) => fields.includes(field))
  );
}

function requestFields(vector: RequestVector): Record<string, unknown> {
  if ("request" in vector.json) return vector.json.request!;
  return vector.json;
}

const component = {
  protocol: {
    pull: { [Symbol.for("toReferencePath")]: "components/embedded/protocol:pull" },
    checkpointRead: { name: "checkpoint" },
    causalRead: { name: "causal" },
    replayWrite: { name: "replay" },
    progress: { name: "progress" },
  },
} as any;

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), title: v.string(), body: e.text() }),
  receipts: defineTable({ token: v.string() }),
});

function handler(endpoint: unknown): (ctx: any, args: any) => Promise<unknown> {
  return (endpoint as { _handler: (ctx: any, args: any) => Promise<unknown> })._handler;
}

function hydrate(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(hydrate);
  if (!value || typeof value !== "object") return value;
  const record = value as Record<string, unknown>;
  if (Object.keys(record).length === 1 && typeof record.$bytes === "string") {
    const bytes = Buffer.from(record.$bytes, "base64");
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  }
  return Object.fromEntries(Object.entries(record).map(([key, child]) => [key, hydrate(child)]));
}

describe("remote parity corpus", () => {
  test("pins the generated compatibility authority", () => {
    expect(corpus.contractId).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(selectWireContractId([corpus.contractId])).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(wireContractId(corpus.contractId)).toBe(CURRENT_WIRE_CONTRACT_ID);
  });

  test("covers every generated request variant", () => {
    expect(corpus.requests.pull.map(({ name }) => name).sort()).toEqual(
      [...WIRE_SURFACE.discriminators.pull].sort(),
    );
    expect(corpus.requests.push.map(({ name }) => name).sort()).toEqual(
      [...WIRE_SURFACE.discriminators.push].sort(),
    );

    for (const vector of corpus.requests.pull) {
      const shape = WIRE_SURFACE.pull[vector.name as keyof typeof WIRE_SURFACE.pull] as WireShape;
      expect(shape).toBeDefined();
      expect(exactFields(requestFields(vector), shape.fields)).toBe(true);
    }
    for (const vector of corpus.requests.push) {
      const shape = WIRE_SURFACE.push[vector.name as keyof typeof WIRE_SURFACE.push] as WireShape;
      expect(shape).toBeDefined();
      expect(
        exactFields(requestFields(vector), shape.fields, "optional" in shape ? shape.optional : []),
      ).toBe(true);
    }
    for (const vector of corpus.requests.upload) {
      expect(
        exactFields(
          requestFields(vector),
          (WIRE_SURFACE.upload as WireShape).fields,
          (WIRE_SURFACE.upload as Required<WireShape>).optional,
        ),
      ).toBe(true);
    }
  });

  test("derives every corpus request shape from the component validators", () => {
    const embedded = defineEmbedded({ component, schema });
    const pull = JSON.parse((embedded.pull as any).exportArgs()) as any;
    const push = JSON.parse((embedded.push as any).exportArgs()) as any;
    const upload = JSON.parse((embedded.upload as any).exportArgs()) as any;
    const variants = (exported: any, kind: string) =>
      exported.value.request.fieldType.value.find(
        (variant: any) => variant.value.kind.fieldType.value === kind,
      ).value as Record<string, ValidatorField>;

    for (const vector of corpus.requests.pull) {
      const fields = variants(pull, vector.name);
      expect(exactFields(requestFields(vector), Object.keys(fields))).toBe(true);
    }
    for (const vector of corpus.requests.push) {
      const fields = variants(push, vector.name);
      expect(
        exactFields(
          requestFields(vector),
          Object.keys(fields),
          Object.entries(fields)
            .filter(([, field]) => field.optional)
            .map(([name]) => name),
        ),
      ).toBe(true);
    }
    for (const vector of corpus.requests.upload) {
      expect(
        exactFields(
          requestFields(vector),
          Object.keys(upload.value),
          Object.entries(upload.value)
            .filter(([, field]: [string, any]) => field.optional)
            .map(([name]) => name),
        ),
      ).toBe(true);
    }
    const mutation = variants(push, "mutation");
    expect(JSON.stringify(mutation.merge.fieldType)).toContain("payload");
    expect(JSON.stringify(mutation.reads.fieldType)).toContain("membersHash");
    expect(JSON.stringify(mutation.revisionCheckpoints.fieldType)).toContain("snapshots");
    expect(JSON.stringify(mutation.afterImages.fieldType)).toContain("deleted");
  });

  test("represents every response family and binary marker", () => {
    expect(corpus.responses.identity.contractId).toBe(CURRENT_WIRE_CONTRACT_ID);
    expect(Object.keys(corpus.responses.pull).sort()).toEqual([
      "causal",
      "checkpoint",
      "cursor",
      "live",
      "stale",
    ]);
    expect(corpus.responses.push.map((value) => value.outcome).sort()).toEqual([
      "applied",
      "conflict",
      "rebase",
      "rejected",
    ]);
    expect(corpus.responses.pull.checkpoint).toMatchObject({
      chunks: [{ bytes: { $bytes: "AQID" } }],
    });
    expect(corpus.responses.pull.causal).toMatchObject({
      effects: [{ bytes: { $bytes: "Bg==" } }],
    });
  });

  test("rejects field mutations and unsupported contracts", () => {
    for (const vector of corpus.requests.pull) {
      const shape = WIRE_SURFACE.pull[vector.name as keyof typeof WIRE_SURFACE.pull] as WireShape;
      for (const field of shape.fields) {
        const mutated = { ...requestFields(vector) };
        delete mutated[field];
        expect(exactFields(mutated, shape.fields)).toBe(false);
      }
    }
    for (const vector of corpus.requests.push) {
      const shape = WIRE_SURFACE.push[vector.name as keyof typeof WIRE_SURFACE.push] as WireShape;
      const optional = shape.optional ?? [];
      for (const field of shape.fields.filter((field) => !optional.includes(field))) {
        const mutated = { ...requestFields(vector) };
        delete mutated[field];
        expect(exactFields(mutated, shape.fields, optional)).toBe(false);
      }
    }
    for (const field of (WIRE_SURFACE.upload as WireShape).fields.filter(
      (field) => !(WIRE_SURFACE.upload as Required<WireShape>).optional.includes(field),
    )) {
      const mutated = { ...requestFields(corpus.requests.upload[0]!) };
      delete mutated[field];
      expect(
        exactFields(
          mutated,
          (WIRE_SURFACE.upload as WireShape).fields,
          (WIRE_SURFACE.upload as Required<WireShape>).optional,
        ),
      ).toBe(false);
    }
    const wrongContract = corpus.rejections.find(({ name }) => name === "wrong-contract")!;
    expect(() => wireContractId((wrongContract.json as { contractId: string }).contractId)).toThrow(
      "is not supported",
    );
  });

  test("uses the public component endpoints to consume requests and produce responses", async () => {
    const embedded = defineEmbedded({ component, schema });
    const pull = handler(embedded.pull);
    const push = handler(embedded.push);
    const upload = handler(embedded.upload);
    const requests = corpus.requests;
    const responses = corpus.responses;
    const live = responses.pull.live;
    const captured = {
      embeddedResult: "eligible",
      installation: "components/embedded/protocol:pull",
      result: {
        latest: { _id: "documents:1", _creationTime: 1, title: "hello", count: 42 },
        total: 42,
      },
      rows: [
        {
          table: "documents",
          rowId: "documents:1",
          fields: { _id: "documents:1", _creationTime: 1, title: "hello", count: 42 },
          mergeFields: ["body"],
        },
      ],
    };
    const queryContext = {
      auth: { getUserIdentity: async () => null },
      runQuery: async (reference: unknown) => {
        if (reference === component.protocol.pull) {
          return {
            members: live.members,
            changes: live.changes,
            merge: live.merge,
          };
        }
        if (reference === component.protocol.checkpointRead) return responses.pull.checkpoint;
        if (reference === component.protocol.causalRead) return responses.pull.causal;
        return captured;
      },
    };

    await expect(pull(queryContext, requests.pull[0]!.json)).resolves.toEqual(responses.identity);
    await expect(pull(queryContext, requests.pull[1]!.json)).resolves.toEqual(live);
    await expect(pull(queryContext, requests.pull[2]!.json)).resolves.toEqual(
      responses.pull.checkpoint,
    );
    await expect(pull(queryContext, requests.pull[3]!.json)).resolves.toEqual(
      responses.pull.causal,
    );
    await expect(
      pull(
        {
          ...queryContext,
          runQuery: async () => ({
            embeddedResult: "eligible",
            installation: "components/embedded/protocol:pull",
            result: { page: [{ _id: "documents:1" }], continueCursor: "cursor:2", isDone: false },
            rows: [{ table: "documents", rowId: "documents:1", fields: {}, mergeFields: [] }],
          }),
        },
        requests.pull[4]!.json,
      ),
    ).resolves.toEqual(responses.pull.cursor);

    for (const vector of requests.upload) {
      await expect(
        upload(
          {
            auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
            storage: { generateUploadUrl: async () => responses.upload.uploadUrl },
          },
          vector.json,
        ),
      ).resolves.toEqual(responses.upload);
    }

    await expect(
      push(
        { auth: { getUserIdentity: async () => null }, runMutation: async () => undefined },
        requests.push.find(({ name }) => name === "progress")!.json,
      ),
    ).resolves.toBeNull();
    for (const response of responses.push.filter(({ outcome }) => outcome !== "applied")) {
      await expect(
        push(
          {
            auth: { getUserIdentity: async () => null },
            meta: { getRequestMetadata: async () => ({ requestId: "request:1" }) },
            runMutation: async () => response,
          },
          hydrate(requests.push.find(({ name }) => name === "mutation")!.json),
        ),
      ).resolves.toEqual(response);
    }

    const wrongContract = corpus.rejections.find(({ name }) => name === "wrong-contract")!;
    await expect(
      upload(
        {
          auth: { getUserIdentity: async () => null },
          storage: { generateUploadUrl: async () => "unexpected" },
        },
        { ...requests.upload[0]!.json, runtime: wrongContract.json },
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_PROTOCOL_MISMATCH" } });
    const unsafeUpload = corpus.rejections.find(({ name }) => name === "unsafe-upload-size")!;
    await expect(
      upload(
        {
          auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
          storage: { generateUploadUrl: async () => "unexpected" },
        },
        unsafeUpload.json,
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_UPLOAD_INVALID" } });
    const trailing = corpus.rejections.find(({ name }) => name === "trailing-envelope-json")!;
    expect(() => JSON.parse(trailing.json as string)).toThrow();
  });
});
