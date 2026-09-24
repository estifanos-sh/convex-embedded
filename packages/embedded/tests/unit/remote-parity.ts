import { defineTable } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, protocol } from "../testkit/component";
import { fixture } from "../testkit/fixture";
import * as fn from "../testkit/registered";
import { at, fields, first, text } from "../testkit/value";

type RequestVector = {
  name: string;
  json: { request?: Record<string, unknown> } & Record<string, unknown>;
};
type JsonRecord = Record<string, unknown>;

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
          mergeKinds: ["text"],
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
            rows: [
              {
                table: "documents",
                rowId: "documents:1",
                fields: {},
                mergeFields: [],
                mergeKinds: [],
              },
            ],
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
