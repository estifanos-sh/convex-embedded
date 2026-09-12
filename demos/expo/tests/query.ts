import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { FunctionReference, FunctionReturnType } from "convex/server";
import type { Id } from "../../../convex/_generated/dataModel";
import * as React from "react";
import { act, create, type ReactTestRenderer } from "react-test-renderer";

import { api } from "../../../convex/_generated/api";
import {
  type EmbeddedQueryClient,
  type EmbeddedQueryWatch,
  openQuerySubscription,
  queryIdentity,
  useQuerySubscription,
} from "../src/subscription";

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
  true;

type Document = FunctionReturnType<typeof api.documents.read>[number];

function documentWatch() {
  let callback = () => undefined as void;
  const state = {
    value: [] as Document[] | undefined,
    stops: 0,
    notify: () => callback(),
  };
  const client: EmbeddedQueryClient = {
    watchQuery<Query extends FunctionReference<"query">>(): EmbeddedQueryWatch<
      FunctionReturnType<Query>
    > {
      return {
        localQueryResult: () => state.value as FunctionReturnType<Query> | undefined,
        onUpdate: (next) => {
          callback = next;
          return () => {
            state.stops++;
          };
        },
      };
    },
  };
  return { state, client };
}

function materializedDocument(id: Id<"documents">, title: string): Document {
  return {
    _creationTime: 1,
    _id: id,
    slug: "remote",
    title,
    updatedAt: 1,
  };
}

function openMaterializedDocumentSubscription(
  client: EmbeddedQueryClient,
  id: Id<"documents">,
  onUpdate?: (documents: Document[]) => void,
) {
  return openQuerySubscription(
    client,
    api.documents.read,
    { id },
    {
      accept: (documents) =>
        documents[0] !== undefined && documents[0]._id.startsWith("documents|"),
      onUpdate,
    },
  );
}

void describe("embedded query subscriptions", () => {
  void it("uses Convex semantics instead of generated proxy identity", () => {
    const first = api.documents.read;
    const second = api.documents.read;

    assert.notEqual(first, second);
    assert.equal(queryIdentity(first, { limit: 40 }), queryIdentity(second, { limit: 40 }));
    assert.notEqual(queryIdentity(first, { limit: 40 }), queryIdentity(second, { limit: 20 }));
  });

  void it("keeps one watcher for equivalent renders and cleans up changes", async () => {
    let starts = 0;
    let stops = 0;
    const client: EmbeddedQueryClient = {
      watchQuery<Query extends FunctionReference<"query">>(): EmbeddedQueryWatch<
        FunctionReturnType<Query>
      > {
        starts += 1;
        return {
          localQueryResult: () => undefined,
          onUpdate: () => {
            let active = true;
            return () => {
              if (!active) return;
              active = false;
              stops += 1;
            };
          },
        };
      },
    };

    function Probe({ limit }: { limit: number }) {
      useQuerySubscription(client, api.documents.read, { limit });
      return null;
    }

    let renderer!: ReactTestRenderer;
    await act(async () => {
      renderer = create(React.createElement(Probe, { limit: 40 }));
    });
    assert.equal(starts, 1);
    assert.equal(stops, 0);

    await act(async () => {
      renderer.update(React.createElement(Probe, { limit: 40 }));
    });
    assert.equal(starts, 1);
    assert.equal(stops, 0);

    await act(async () => {
      renderer.update(React.createElement(Probe, { limit: 20 }));
    });
    assert.equal(starts, 2);
    assert.equal(stops, 1);

    await act(async () => {
      renderer.unmount();
    });
    assert.equal(stops, 2);
  });

  void it("waits through an initial local miss until a remote document is materialized", async () => {
    const { state, client } = documentWatch();
    const id = "documents|remote" as Id<"documents">;
    let resolved = false;
    const subscription = openMaterializedDocumentSubscription(client, id);
    const result = subscription.result.then((documents) => {
      resolved = true;
      return documents;
    });

    await Promise.resolve();
    assert.equal(resolved, false);
    state.value = [materializedDocument("hosted-remote" as Id<"documents">, "Remote")];
    state.notify();

    await Promise.resolve();
    assert.equal(resolved, false);
    state.value = [{ ...state.value[0]!, _id: id }];
    state.notify();

    assert.equal((await result)[0]?.title, "Remote");
    assert.equal(state.stops, 0);
    subscription.close();
    assert.equal(state.stops, 1);
  });

  void it("retains a materialized remote document until its owner closes", async () => {
    const { state, client } = documentWatch();
    const id = "documents|remote" as Id<"documents">;
    const subscription = openMaterializedDocumentSubscription(client, id);

    state.value = [materializedDocument(id, "Remote")];
    state.notify();

    assert.equal((await subscription.result)[0]?.title, "Remote");
    assert.equal(state.stops, 0);
    subscription.close();
    subscription.close();
    assert.equal(state.stops, 1);
  });

  void it("delivers retained query changes after the first materialized value", async () => {
    const { state, client } = documentWatch();
    const updates: Document[][] = [];
    const id = "documents|remote" as Id<"documents">;
    const subscription = openMaterializedDocumentSubscription(client, id, (documents) =>
      updates.push(documents),
    );

    state.value = [materializedDocument(id, "First")];
    state.notify();
    assert.equal((await subscription.result)[0]?.title, "First");
    assert.equal(updates.length, 0);

    state.value = [{ ...state.value[0]!, slug: "peer", title: "Peer" }];
    state.notify();
    assert.equal(updates.at(-1)?.[0]?.title, "Peer");
    assert.equal(updates.at(-1)?.[0]?.slug, state.value[0]?.slug);

    state.value = [];
    state.notify();
    assert.equal(updates.at(-1)?.length, 0);
    subscription.close();
  });

  void it("cancels a pending remote materialization subscription", async () => {
    const { state, client } = documentWatch();
    const abort = new AbortController();
    const subscription = openQuerySubscription(
      client,
      api.documents.read,
      { id: "documents|remote" as Id<"documents"> },
      { accept: (documents) => documents.length > 0, signal: abort.signal },
    );
    abort.abort();

    await assert.rejects(subscription.result, { name: "AbortError" });
    assert.equal(state.stops, 1);
  });
});
