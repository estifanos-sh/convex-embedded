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
import { component as componentApi, protocol } from "../testkit/component";
import { fixture } from "../testkit/fixture";
import * as fn from "../testkit/registered";
import { at, fields, first, rows, text } from "../testkit/value";

type RequestVector = {
  name: string;
  json: { request?: Record<string, unknown> } & Record<string, unknown>;
};
type JsonRecord = Record<string, unknown>;
type ValidatorField = { fieldType: unknown; optional: boolean };
type WireShape = { fields: readonly string[]; optional: readonly string[] };

const corpus = fixture<{
  contractId: string;
  requests: { pull: RequestVector[]; push: RequestVector[]; upload: RequestVector[] };
  responses: {
    identity: JsonRecord;
    pull: Record<string, JsonRecord>;
    push: Array<JsonRecord & { outcome: string }>;
    upload: JsonRecord;
  };
  rejections: Array<{ name: string; target: string; json: unknown }>;
}>("remote/envelopes.json");

const rejection = (name: string): unknown =>
  at(
    corpus.rejections.find((candidate) => candidate.name === name),
    "json",
  );

/** One generated wire shape, whichever endpoint family it belongs to. */
function shape(value: unknown): WireShape {
  const optional = at(value, "optional");
  return {
    fields: rows(at(value, "fields")).map(text),
    optional: optional === undefined ? [] : rows(optional).map(text),
  };
}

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

const requestFields = (vector: RequestVector): Record<string, unknown> =>
  vector.json.request ?? vector.json;

const references = {
  pull: protocol("pull"),
  checkpointRead: { name: "checkpoint" },
  causalRead: { name: "causal" },
  replayWrite: { name: "replay" },
  progress: { name: "progress" },
};
const component = componentApi({ protocol: references });

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), title: v.string(), body: e.text() }),
  receipts: defineTable({ token: v.string() }),
});

function hydrate(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(hydrate);
  const record = fields(value);
  if (!value || typeof value !== "object") return value;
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
      expect(at(WIRE_SURFACE.pull, vector.name)).toBeDefined();
      expect(
        exactFields(requestFields(vector), shape(at(WIRE_SURFACE.pull, vector.name)).fields),
      ).toBe(true);
    }
    for (const vector of corpus.requests.push) {
      expect(at(WIRE_SURFACE.push, vector.name)).toBeDefined();
      const { fields, optional } = shape(at(WIRE_SURFACE.push, vector.name));
      expect(exactFields(requestFields(vector), fields, optional)).toBe(true);
    }
    for (const vector of corpus.requests.upload) {
      const { fields, optional } = shape(WIRE_SURFACE.upload);
      expect(exactFields(requestFields(vector), fields, optional)).toBe(true);
    }
  });

  test("derives every corpus request shape from the component validators", () => {
    const embedded = defineEmbedded({ component, schema });
    const pull = fn.args(embedded.pull);
    const push = fn.args(embedded.push);
    const upload = fn.args(embedded.upload);
    const validators = (value: unknown): Record<string, ValidatorField> =>
      Object.fromEntries(
        Object.entries(fields(value)).map(([name, field]) => [
          name,
          { fieldType: at(field, "fieldType"), optional: at(field, "optional") === true },
        ]),
      );
    const variants = (exported: unknown, kind: string): Record<string, ValidatorField> =>
      validators(
        at(
          rows(at(exported, "value", "request", "fieldType", "value")).find(
            (variant) => at(variant, "value", "kind", "fieldType", "value") === kind,
          ),
          "value",
        ),
      );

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
      const uploadFields = validators(at(upload, "value"));
      expect(
        exactFields(
          requestFields(vector),
          Object.keys(uploadFields),
          Object.entries(uploadFields)
            .filter(([, field]) => field.optional)
            .map(([name]) => name),
        ),
      ).toBe(true);
    }
    const mutation = variants(push, "mutation");
    expect(JSON.stringify(mutation.merge?.fieldType)).toContain("payload");
    expect(JSON.stringify(mutation.reads?.fieldType)).toContain("membersHash");
    expect(JSON.stringify(mutation.revisionCheckpoints?.fieldType)).toContain("snapshots");
    expect(JSON.stringify(mutation.afterImages?.fieldType)).toContain("deleted");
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
      const { fields } = shape(at(WIRE_SURFACE.pull, vector.name));
      for (const field of fields) {
        const mutated = { ...requestFields(vector) };
        delete mutated[field];
        expect(exactFields(mutated, fields)).toBe(false);
      }
    }
    for (const vector of corpus.requests.push) {
      const { fields, optional } = shape(at(WIRE_SURFACE.push, vector.name));
      for (const field of fields.filter((field) => !optional.includes(field))) {
        const mutated = { ...requestFields(vector) };
        delete mutated[field];
        expect(exactFields(mutated, fields, optional)).toBe(false);
      }
    }
    const upload = shape(WIRE_SURFACE.upload);
    for (const field of upload.fields.filter((field) => !upload.optional.includes(field))) {
      const mutated = { ...requestFields(first(corpus.requests.upload)) };
      delete mutated[field];
      expect(exactFields(mutated, upload.fields, upload.optional)).toBe(false);
    }
    expect(() => wireContractId(text(at(rejection("wrong-contract"), "contractId")))).toThrow(
      "is not supported",
    );
  });

  test("uses the public component endpoints to consume requests and produce responses", async () => {
    const embedded = defineEmbedded({ component, schema });
    const pull = (ctx: unknown, args: unknown) => fn.invoke(embedded.pull, ctx, args);
    const push = (ctx: unknown, args: unknown) => fn.invoke(embedded.push, ctx, args);
    const upload = (ctx: unknown, args: unknown) => fn.invoke(embedded.upload, ctx, args);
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
        if (reference === references.pull) {
          return {
            members: live.members,
            changes: live.changes,
            merge: live.merge,
          };
        }
        if (reference === references.checkpointRead) return responses.pull.checkpoint;
        if (reference === references.causalRead) return responses.pull.causal;
        return captured;
      },
    };

    await expect(pull(queryContext, at(requests.pull, 0, "json"))).resolves.toEqual(
      responses.identity,
    );
    await expect(pull(queryContext, at(requests.pull, 1, "json"))).resolves.toEqual(live);
    await expect(pull(queryContext, at(requests.pull, 2, "json"))).resolves.toEqual(
      responses.pull.checkpoint,
    );
    await expect(pull(queryContext, at(requests.pull, 3, "json"))).resolves.toEqual(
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
        at(requests.pull, 4, "json"),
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
        at(
          requests.push.find(({ name }) => name === "progress"),
          "json",
        ),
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
          hydrate(
            at(
              requests.push.find(({ name }) => name === "mutation"),
              "json",
            ),
          ),
        ),
      ).resolves.toEqual(response);
    }

    await expect(
      upload(
        {
          auth: { getUserIdentity: async () => null },
          storage: { generateUploadUrl: async () => "unexpected" },
        },
        { ...first(requests.upload).json, runtime: rejection("wrong-contract") },
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_PROTOCOL_MISMATCH" } });
    await expect(
      upload(
        {
          auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
          storage: { generateUploadUrl: async () => "unexpected" },
        },
        rejection("unsafe-upload-size"),
      ),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_UPLOAD_INVALID" } });
    expect(() => JSON.parse(text(rejection("trailing-envelope-json")))).toThrow();
  });
});
