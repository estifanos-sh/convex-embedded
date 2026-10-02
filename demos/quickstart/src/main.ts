import {
  ConvexEmbeddedClient,
  EmbeddedError,
  UploadFetch,
} from "@estifanos-sh/convex-embedded/browser";

import { api } from "../convex/_generated/api";
import type { Id } from "../convex/_generated/dataModel";
import * as drafts from "../local/drafts";

const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();

client.connection.subscribe(({ local, replication }) => {
  document.title = `Notes (${local.status}, ${replication.status})`;
});

const list = document.querySelector("#notes") ?? document.body;
const notes = client.watch(api.notes.list, { paginationOpts: { numItems: 20, cursor: null } });
const render = () => {
  const page = notes.localQueryResult()?.page ?? [];
  list.replaceChildren(
    ...page.map((note) => {
      const item = document.createElement("li");
      item.textContent = `${note.title}: ${note.body} (${note.likes} likes)`;
      return item;
    }),
  );
};
notes.onUpdate(render);
render();

const id = await client.mutation(api.notes.create, { title: "First note" });
await client.mutation(api.notes.write, { id, body: "Written on this device." });
await client.mutation(api.notes.like, { id });
await client.mutation(drafts.save, { noteId: id, text: "Not synced anywhere." });

const uploads = new UploadFetch(client);

export async function attach(note: Id<"notes">, file: File): Promise<void> {
  const url = await client.mutation(api.files.generateUploadUrl, {});
  const response = await uploads.fetch(url, {
    method: "POST",
    headers: { "Content-Type": file.type },
    body: file,
  });
  const { storageId } = (await response.json()) as { storageId: Id<"_storage"> };
  await client.mutation(api.files.attach, { id: note, photo: storageId });
}

export async function write(note: Id<"notes">, body: string): Promise<void> {
  try {
    await client.mutation(api.notes.write, { id: note, body });
  } catch (error) {
    if (error instanceof EmbeddedError && error.code === "EMBEDDED_INADMISSIBLE") {
      console.warn(`The write was refused: ${error.refusal}`);
      return;
    }
    throw error;
  }
}
