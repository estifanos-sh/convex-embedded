import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineTable } from "convex/server";
import { convexToJson, jsonToConvex, v, type JSONValue, type Value } from "convex/values";
import { expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { decodeResponse, encodeRequest } from "../../src/expo/codec";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../../src/expo/contract";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import { sha256Bytes } from "../../src/lib/sha";
import { component as componentApi, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { nativeModule } from "../testkit/native";
import * as fn from "../testkit/registered";

/**
 * The transport envelopes across the language boundary, drawn: every request the Rust driver
 * encodes is one the TypeScript endpoint consumes, every response the endpoint produces the
 * driver decodes, and a response missing a required field or carrying an unknown one is
 * refused. The mobile bridge envelope is spelled byte for byte alike by both sides and read back
 * by the other, and a perturbed one is refused by both.
 */

type Envelope = (family: string, input: string) => string;

const native = (): Envelope => {
  const envelope = (nativeModule() as unknown as { testkitEnvelope?: Envelope }).testkitEnvelope;
  if (envelope === undefined) throw new Error("build the native artifact with testkit");
  return envelope;
};

const rust = (input: Record<string, unknown>): unknown =>
  JSON.parse(native()("remote", JSON.stringify(input)));

const refused = (input: Record<string, unknown>): boolean => {
  try {
    rust(input);
    return false;
  } catch {
    return true;
  }
};

const references = {
  pull: protocol("pull"),
  checkpointRead: { name: "checkpoint" },
  causalRead: { name: "causal" },
  replayWrite: { name: "replay" },
  progress: { name: "progress" },
};
const embedded = defineEmbedded({
  component: componentApi({ protocol: references }),
  schema: defineEmbeddedSchema({
    documents: replicatedTable({ owner: v.string(), title: v.string(), body: e.text() }),
    receipts: defineTable({ token: v.string() }),
  }),
});

const word = () => gs.text({ minSize: 1, maxSize: 8, alphabet: "abcdefghij:0123456789" });
const hex = (bytes: number) =>
  gs.text({ minSize: bytes * 2, maxSize: bytes * 2, alphabet: "0123456789abcdef" });
const bytes = () => gs.arrays(gs.integers({ minValue: 0, maxValue: 255 }), { maxSize: 6 });
/** A 16-byte identity no replica or actor may hold is the zero one. */
const nonzero = () => hex(16).filter((id) => /[1-9a-f]/.test(id));
const safe = () => gs.integers({ minValue: 0, maxValue: Number.MAX_SAFE_INTEGER });

/** The endpoint's answer in the Convex export spelling the driver decodes. */
const exported = (value: unknown): JSONValue => convexToJson(value as Value);

/** Each required top-level field of `response` removed in turn, then an unknown one added. */
const mutations = (response: JSONValue, optional: readonly string[]): JSONValue[] => {
  if (response === null || typeof response !== "object" || Array.isArray(response)) return [];
  const keys = Object.keys(response).filter((key) => !optional.includes(key));
  return [
    ...keys.map((key) => Object.fromEntries(Object.entries(response).filter(([k]) => k !== key))),
    { ...response, unexpected: true },
  ];
};

test("every drawn request the driver encodes the endpoint consumes, and the driver decodes its answer", async () => {
  const pull = (ctx: unknown, args: unknown) => fn.invoke(embedded.pull, ctx, args);
  const push = (ctx: unknown, args: unknown) => fn.invoke(embedded.push, ctx, args);
  const upload = (ctx: unknown, args: unknown) => fn.invoke(embedded.upload, ctx, args);
  await hegel.testAsync(async (tc) => {
    const runtime = {
      schemaHash: tc.draw(word()),
      moduleGraphHash: tc.draw(word()),
      contractId: CURRENT_WIRE_CONTRACT_ID,
    };
    const owner = tc.draw(word());
    const common = { runtime, functionName: "documents:list", args: { owner } };
    const row = `documents:${tc.draw(word())}`;
    const cursor = tc.draw(gs.oneOf(gs.just(null), word()));
    const epoch = tc.draw(safe());
    const entry = (count: number) =>
      Array.from({ length: count }, (_, index) => ({
        effectId: `effect:${index}`,
        cursor: `cursor:${index}`,
        bytes: new Uint8Array(tc.draw(bytes())).buffer,
        hash: `hash:${index}`,
      }));
    const checkpoint = {
      id: tc.draw(word()),
      epoch,
      throughCursor: tc.draw(word()),
      bytes: tc.draw(safe()),
      hash: tc.draw(word()),
    };
    const live = {
      members: [{ table: "documents", rowId: row }],
      changes: [
        {
          op: "put",
          table: "documents",
          rowId: row,
          plainHash: tc.draw(word()),
          fields: { _id: row, _creationTime: 1, title: tc.draw(word()) },
        },
      ],
      merge: tc.draw(gs.booleans())
        ? [
            {
              table: "documents",
              rowId: row,
              field: "body",
              kind: "text",
              epoch,
              lineage: tc.draw(hex(32)),
              checkpoint,
              latestCursor: tc.draw(word()),
            },
          ]
        : [],
    };
    const checkpointPage = tc.draw(gs.booleans())
      ? { kind: "stale" }
      : {
          checkpoint,
          chunks: [
            { ordinal: 0, bytes: new Uint8Array(tc.draw(bytes())).buffer, hash: tc.draw(word()) },
          ],
          effects: entry(tc.draw(gs.integers({ minValue: 0, maxValue: 2 }))),
          continueCursor: cursor,
          isDone: cursor === null,
        };
    const causalPage = {
      effects: entry(tc.draw(gs.integers({ minValue: 0, maxValue: 2 }))),
      continueCursor: cursor,
      isDone: cursor === null,
    };
    const queryContext = {
      auth: { getUserIdentity: async () => null },
      runQuery: async (reference: unknown) => {
        if (reference === references.pull) return live;
        if (reference === references.checkpointRead) return checkpointPage;
        if (reference === references.causalRead) return causalPage;
        return {
          embeddedResult: "eligible",
          installation: "components/embedded/protocol:pull",
          result: { latest: null, total: tc.draw(safe()) },
          rows: [
            {
              table: "documents",
              rowId: row,
              fields: { _id: row, _creationTime: 1 },
              mergeFields: ["body"],
              mergeKinds: ["text"],
            },
          ],
        };
      },
    };
    const request = (input: Record<string, unknown>) => jsonToConvex(rust(input) as JSONValue);
    const answered = async (
      name: string,
      endpoint: Promise<unknown>,
      optional: readonly string[] = [],
    ) => {
      const json = exported(await endpoint);
      expect(refused({ response: name, json }), `${name} decodes`).toBe(false);
      for (const mutated of mutations(json, optional)) {
        expect(refused({ response: name, json: mutated }), JSON.stringify(mutated)).toBe(true);
      }
    };

    const identity = exported(
      await pull(
        queryContext,
        request({ request: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] }),
      ),
    );
    const contractIds = [CURRENT_WIRE_CONTRACT_ID];
    expect(refused({ response: "identity", json: identity, contractIds })).toBe(false);
    expect(
      refused({
        response: "identity",
        json: { ...(identity as Record<string, JSONValue>), contractId: tc.draw(word()) },
        contractIds,
      }),
      "another contract",
    ).toBe(true);
    // The retained result and its rows travel only when the query has one.
    await answered("live", pull(queryContext, request({ request: "live", ...common })), [
      "result",
      "resultRows",
    ]);
    const place = { table: "documents", rowId: row, field: "body", epoch, cursor };
    await answered(
      "checkpoint",
      pull(
        queryContext,
        request({ request: "checkpoint", ...common, ...place, checkpointId: checkpoint.id }),
      ),
    );
    await answered(
      "causal",
      pull(queryContext, request({ request: "causal", ...common, ...place })),
    );

    const found = tc.draw(gs.booleans());
    await answered(
      "cursor",
      pull(
        {
          ...queryContext,
          runQuery: async () => ({
            embeddedResult: "eligible",
            installation: "components/embedded/protocol:pull",
            result: {
              page: found ? [{ _id: row }] : [],
              continueCursor: tc.draw(word()),
              isDone: !found,
            },
            rows: found
              ? [{ table: "documents", rowId: row, fields: {}, mergeFields: [], mergeKinds: [] }]
              : [],
          }),
        },
        request({
          request: "cursor",
          ...common,
          args: { paginationOpts: { cursor: null, numItems: 1 } },
          path: "/paginationOpts/cursor",
          boundary: { rowId: row, values: [{ field: "_id", value: row }] },
          cursor,
        }),
      ),
    );

    const size = tc.draw(safe());
    const contentType = tc.draw(gs.oneOf(gs.just(undefined), word()));
    const blob = {
      request: "upload",
      runtime,
      localStorageId: `local:${tc.draw(word())}`,
      sha256: tc.draw(hex(32)),
      size,
      ...(contentType === undefined ? {} : { contentType }),
    };
    const url = `https://upload.example/${tc.draw(word())}`;
    await answered(
      "upload",
      upload(
        {
          auth: { getUserIdentity: async () => ({ tokenIdentifier: "user" }) },
          storage: { generateUploadUrl: async () => url },
        },
        request(blob),
      ),
    );
    expect(refused({ ...blob, size: Number.MAX_SAFE_INTEGER + 1 }), "an unsafe size").toBe(true);

    const replicaId = tc.draw(nonzero());
    const consumedSeq = tc.draw(gs.integers({ minValue: 0, maxValue: 1000 }));
    await expect(
      push(
        { auth: { getUserIdentity: async () => null }, runMutation: async () => undefined },
        request({ request: "progress", runtime, replicaId, consumedSeq }),
      ),
    ).resolves.toBeNull();

    const mutationId = `mutation:${tc.draw(word())}`;
    const payload = new Uint8Array(tc.draw(bytes()));
    const envelope = {
      mutationId,
      replayId: `replay:${tc.draw(word())}`,
      logicalFingerprint: tc.draw(word()),
      commitSeq: consumedSeq + 1 + tc.draw(gs.integers({ minValue: 0, maxValue: 5 })),
      clientRuntime: runtime,
      functionName: "documents:write",
      args: { title: tc.draw(word()) },
      resultHash: tc.draw(word()),
      idPaths: [],
      mutationTime: tc.draw(gs.integers({ minValue: 0, maxValue: 2 ** 40 })),
      randomSeed: tc.draw(word()),
      localInserts: [],
      localSchedules: [],
      inserts: [],
      reads: [],
      schedules: [],
      uploads: [],
      afterImages: [],
      merge: tc.draw(gs.booleans())
        ? [
            {
              effectId: "effect:1",
              actorId: tc.draw(nonzero()),
              table: "documents",
              rowId: row,
              field: "body",
              kind: "text",
              paged: false,
              epoch,
              payload: { $bytes: Buffer.from(payload).toString("base64") },
              hash: sha256Bytes(payload),
              intent: { op: "splice", index: 0, delete: 0, insert: tc.draw(word()) },
            },
          ]
        : [],
      revisionCheckpoints: [],
    };
    const outcome = tc.draw(gs.sampledFrom(["conflict", "rejected", "rebase"] as const));
    const settled = {
      mutationId,
      outcome,
      error: { code: `EMBEDDED_${outcome.toUpperCase()}` },
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      merge: [],
      authoritative: [],
    };
    await answered(
      "push",
      push(
        {
          auth: { getUserIdentity: async () => null },
          meta: { getRequestMetadata: async () => ({ requestId: "request:1" }) },
          runMutation: async () => settled,
        },
        request({
          request: "mutation",
          envelope: JSON.stringify(envelope),
          replicaId,
          consumedSeq,
        }),
      ),
    );
    for (const key of Object.keys(envelope)) {
      if (key === "replayId" || key === "logicalFingerprint") continue;
      const missing = Object.fromEntries(Object.entries(envelope).filter(([k]) => k !== key));
      expect(
        refused({ request: "mutation", envelope: JSON.stringify(missing), replicaId, consumedSeq }),
        `an envelope without ${key}`,
      ).toBe(true);
    }
    expect(
      refused({
        request: "mutation",
        envelope: `${JSON.stringify(envelope)} {}`,
        replicaId,
        consumedSeq,
      }),
      "trailing JSON",
    ).toBe(true);
  }, settings(40));
}, 600_000);

/** A JSON value drawn as a tree no deeper than `depth`. */
const json = (depth: number): gs.Generator<unknown> =>
  gs.composite((tc) => {
    switch (tc.draw(gs.integers({ minValue: 0, maxValue: depth > 0 ? 5 : 3 }))) {
      case 0:
        return null;
      case 1:
        return tc.draw(gs.booleans());
      case 2:
        return tc.draw(gs.integers({ minValue: -(2 ** 31), maxValue: 2 ** 31 }));
      case 3:
        return tc.draw(gs.text({ maxSize: 6 }));
      case 4:
        return tc.draw(gs.arrays(json(depth - 1), { maxSize: 3 }));
      default:
        return Object.fromEntries(
          tc.draw(
            gs.arrays(gs.tuples(gs.text({ minSize: 1, maxSize: 4 }), json(depth - 1)), {
              maxSize: 3,
            }),
          ),
        );
    }
  });

test("both sides spell a drawn bridge envelope alike and read each other's", () => {
  hegel.test((tc) => {
    const envelope = native();
    const operation = tc.draw(word());
    const value = tc.draw(json(2));
    const buffers = tc.draw(gs.arrays(bytes(), { maxSize: 3 }));
    const spelled = JSON.stringify(value);

    const sent = new TextDecoder().decode(encodeRequest(operation, value));
    const expected = envelope(
      "mobile",
      JSON.stringify({ direction: "encodeRequest", operation, json: spelled, buffers: [] }),
    );
    expect(sent).toBe(expected);
    expect(
      JSON.parse(envelope("mobile", JSON.stringify({ direction: "decodeRequest", text: sent }))),
    ).toEqual({ operation, json: spelled, buffers: [] });
    const cut = sent.slice(0, tc.draw(gs.integers({ minValue: 0, maxValue: sent.length - 1 })));
    for (const perturbed of [
      cut,
      `${sent}x`,
      sent.replace(CURRENT_MOBILE_BRIDGE_CONTRACT_ID, `sha256:${"0".repeat(64)}`),
      sent.replace(/}$/, ',"extra":1}'),
    ]) {
      expect(() =>
        envelope("mobile", JSON.stringify({ direction: "decodeRequest", text: perturbed })),
      ).toThrow();
    }

    const ok = tc.draw(gs.booleans());
    const error = ok ? null : { code: `EMBEDDED_${tc.draw(word())}`, message: tc.draw(word()) };
    const answered = envelope(
      "mobile",
      JSON.stringify({ direction: "encodeResponse", ok, json: spelled, buffers, error }),
    );
    const received = new TextEncoder().encode(answered);
    if (error === null) {
      const decoded = decodeResponse(received);
      expect(JSON.stringify(decoded)).toBe(spelled);
    } else {
      expect(() => decodeResponse(received)).toThrow(
        `[convex-embedded:${error.code}] ${error.message}`,
      );
    }
    expect(() => decodeResponse(new TextEncoder().encode(`${answered}x`))).toThrow();
    expect(() =>
      decodeResponse(
        new TextEncoder().encode(
          answered.replace(CURRENT_MOBILE_BRIDGE_CONTRACT_ID, `sha256:${"0".repeat(64)}`),
        ),
      ),
    ).toThrow();
  }, settings(100));
});
