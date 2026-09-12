import { makeFunctionReference } from "convex/server";
import { expect, test } from "vitest";

import type { DocFieldCapability } from "@estifanos-sh/convex-embedded/server";

import { getTimerTime } from "../../src/lib/time";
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
const documentBodyApply = makeFunctionReference<
  "mutation",
  { id: string; update: ArrayBuffer },
  null
>("documents:bodyApply");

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
      client.doc({
        apply: documentBodyApply,
        args: { id: document._id },
        capability: documentBody,
      }),
    );
    expect(await step("initial field read", field.root.get({ key: "opened" }))).toBeNull();
    expect(await step("initial body read", field.root.get({ key: "body" }))).toBeNull();
    const receipt = await step(
      "field author",
      field.group.create((group) => {
        const body = group.container.create("text");
        group.map.assign({ target: group.root, key: "opened", value: true });
        group.map.assign({ target: group.root, key: "body", value: body });
        group.text.insert({ target: body, at: { type: "start" }, text: "durable text" });
        return { body };
      }),
    );
    expect(receipt.id.key).toMatch(/^cg_[A-Za-z0-9_-]+$/);
    expect(receipt.id.bytes).toBeInstanceOf(ArrayBuffer);
    const groupId = new Uint8Array(receipt.id.bytes);
    expect(groupId.byteLength).toBe(68);
    expect([...groupId.subarray(0, 4)]).toEqual([0x43, 0x43, 0x47, 0x49]);
    expect(groupId.subarray(4, 36)).toHaveLength(32);
    expect(groupId.subarray(36, 44)).toHaveLength(8);
    expect(groupId.subarray(44)).toHaveLength(24);
    const malformedBytes = groupId.slice(0, -1);
    await expect(
      field.group.visibility.assign({
        targetGroupId: {
          bytes: malformedBytes.buffer,
          key: `cg_${btoa(String.fromCharCode(...malformedBytes))
            .replaceAll("+", "-")
            .replaceAll("/", "_")
            .replace(/=+$/, "")}`,
        },
        visible: false,
      }),
    ).rejects.toThrow("group token has invalid width");
    expect(await step("local field read", field.root.get({ key: "opened" }))).toMatchObject({
      key: "opened",
      value: true,
    });
    const beforeClose = await step(
      "local body open",
      field.container.get({
        ref: { id: receipt.result.body, kind: "text" },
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
      client.doc({
        apply: documentBodyApply,
        args: { id: document._id },
        capability: documentBody,
      }),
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
        ref: { id: reopenedRef.id as typeof receipt.result.body, kind: "text" },
      }),
    );
    if (!reopened || reopened.state !== "active") throw new Error("reopened body is not active");
    expect(
      await step(
        "reopened body read",
        reopened.handle.list({ paginationOpts: { numItems: 32, cursor: null } }),
      ),
    ).toMatchObject({ page: [{ text: "durable text" }] });
    await step(
      "reopened body append",
      field.group.create((group) => {
        group.text.insert({
          target: reopenedRef.id as typeof receipt.result.body,
          at: { type: "end" },
          text: " again",
        });
        return null;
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
