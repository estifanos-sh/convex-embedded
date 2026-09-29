import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";
import { expect, test } from "vitest";

import type { DocHandle } from "@estifanos-sh/convex-embedded/browser";
import type { DocFieldCapability } from "@estifanos-sh/convex-embedded/server";

import { getTimerTime } from "../../src/lib/time";
import { forged } from "../testkit/value";
import { read as readTime } from "../testkit/time";

const createDocument = makeFunctionReference<
  "mutation",
  { slug?: string; title?: string; updatedAt?: number },
  { _id: string }
>("documents:write");
const documentBody = makeFunctionReference<
  "query",
  { id: string },
  DocFieldCapability<{ opened?: boolean; body?: string }>
>("documents:body");
type Token = { bytes: ArrayBuffer; key: string };
/** A text container's identity, as the edit's result carries it and the field's reads take it. */
type BodyId = Extract<
  NonNullable<Parameters<DocHandle<Value>["container"]["get"]>[0]>["ref"],
  { kind: "text" }
>["id"];
const documentEditBody = makeFunctionReference<
  "mutation",
  { id: string; edits: unknown[] },
  Array<{ id: Token; kind?: string } | Token>
>("documents:editBody");

function step<T>(label: string, promise: Promise<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`field-author timed out: ${label}`)), 5_000);
    void promise.then(resolve, reject).finally(() => clearTimeout(timer));
  });
}

test("authors and reopens a document field through the packaged browser runtime", async () => {
  localStorage.setItem(
    "convex-embedded.storageId",
    `browser-field-author-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
  );
  const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
  let client = new ConvexEmbeddedClient();
  let field: Awaited<ReturnType<typeof client.doc>> | undefined;
  try {
    await step("first client open", client.open());
    const document = await step(
      "document create",
      client.mutation(createDocument, {
        slug: "client-realm-field-author",
        title: "field author",
        updatedAt: readTime(),
      }),
    );
    field = await step(
      "first field open",
      client.doc({ args: { id: document._id }, query: documentBody }),
    );
    expect(await step("initial field read", field.root.get({ key: "opened" }))).toBeNull();
    expect(await step("initial body read", field.root.get({ key: "body" }))).toBeNull();
    // The mutation's result carries the identity the edit created, as `ctx.db.insert` returns an id.
    const created = await step(
      "field edit",
      client.mutation(documentEditBody, {
        id: document._id,
        edits: [
          { verb: "text" },
          { verb: "map.assign", target: "root", key: "opened", value: true },
          { verb: "map.assign", target: "root", key: "body", value: { ref: 0 } },
          { verb: "text.insert", target: { ref: 0 }, at: { type: "start" }, text: "durable text" },
        ],
      }),
    );
    const bodyId = created[0] !== undefined && "id" in created[0] ? created[0].id : undefined;
    if (bodyId === undefined) throw new Error("the edit returned no body container");
    expect(await step("local field read", field.root.get({ key: "opened" }))).toMatchObject({
      key: "opened",
      value: true,
    });
    const beforeClose = await step(
      "local body open",
      field.container.get({
        ref: { id: forged<BodyId>(bodyId), kind: "text" },
      }),
    );
    if (!beforeClose || beforeClose.state !== "active") throw new Error("body is not active");
    expect(
      await step(
        "local body read",
        beforeClose.handle.list({ paginationOpts: { numItems: 32, cursor: null } }),
      ),
    ).toMatchObject({ page: [{ text: "durable text" }] });
    await step("field flush", field.flush());
    await step("first field close", field.close());
    field = undefined;
    await step("first client close", client.close());

    client = new ConvexEmbeddedClient();
    await step("reopened client open", client.open());
    field = await step(
      "reopened field open",
      client.doc({ args: { id: document._id }, query: documentBody }),
    );
    expect(await step("reopened field read", field.root.get({ key: "opened" }))).toMatchObject({
      key: "opened",
      value: true,
    });
    const reopenedBody = await step("reopened body read", field.root.get({ key: "body" }));
    if (!reopenedBody?.value || typeof reopenedBody.value !== "object")
      throw new Error("reopened body is missing");
    const reopenedRef = reopenedBody.value as { id?: unknown; kind?: unknown };
    if (reopenedRef.kind !== "text" || !reopenedRef.id)
      throw new Error("reopened body is not text");
    const reopened = await step(
      "reopened body open",
      field.container.get({
        ref: { id: forged<BodyId>(reopenedRef.id), kind: "text" },
      }),
    );
    if (!reopened || reopened.state !== "active") throw new Error("reopened body is not active");
    expect(
      await step(
        "reopened body read",
        reopened.handle.list({ paginationOpts: { numItems: 32, cursor: null } }),
      ),
    ).toMatchObject({ page: [{ text: "durable text" }] });
    expect(reopenedRef.id).toEqual(bodyId);
    await step(
      "reopened body append",
      client.mutation(documentEditBody, {
        id: document._id,
        edits: [{ verb: "text.insert", target: bodyId, at: { type: "end" }, text: " again" }],
      }),
    );
    expect(
      await step(
        "reopened body appended read",
        reopened.handle.list({ paginationOpts: { numItems: 32, cursor: null } }),
      ),
    ).toMatchObject({ page: [{ text: "durable text again" }] });
  } finally {
    await field?.close();
    await client.close();
  }
});
