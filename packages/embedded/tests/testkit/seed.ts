import { rm } from "node:fs/promises";
import { join } from "node:path";
import { Scratch } from "./scratch";

import { ConvexHttpClient } from "convex/browser";
import type { FunctionReturnType } from "convex/server";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { fixtureRemoteUrl } from "./remote";
import { waitUntil } from "./runtime";

type Document = FunctionReturnType<typeof api.documents.read>[number];

/**
 * A hosted document created the only way the product allows: a collaborative row's initial causal
 * state is authored by an Embedded client, so a hosted mutation cannot insert one. The row is
 * written through the replicated `write` on a throwaway client and returned as the deployment
 * holds it, hosted id included.
 */
export async function seedDocument(fields: {
  slug: string;
  title?: string;
  updatedAt?: number;
}): Promise<Document> {
  const url = fixtureRemoteUrl();
  const directory = await Promise.resolve(Scratch.directory("embedded-seed-"));
  const client = new ConvexEmbeddedClient({
    modules: { documents },
    path: join(directory, "embedded.sqlite3"),
    schema,
    url,
  });
  try {
    await client.open();
    await client.mutation(api.documents.write, fields);
    const hosted = new ConvexHttpClient(url);
    const document = await waitUntil(
      () => hosted.query(api.documents.read, { slug: fields.slug }).then((rows) => rows[0]),
      (value) => value !== undefined,
      `hosted seed ${fields.slug}`,
      20_000,
    );
    if (document === undefined) throw new Error(`Timed out seeding ${fields.slug}.`);
    return document;
  } finally {
    await client.close();
    await rm(directory, { recursive: true, force: true });
  }
}
