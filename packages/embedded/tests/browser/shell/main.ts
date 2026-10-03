/** The app the offline cold-start law builds through the plugin: a client and two calls. */
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { makeFunctionReference } from "convex/server";

declare const __SHELL_REMOTE_URL__: string | null;

const read = makeFunctionReference<
  "query",
  { limit: number; prefix: string },
  Array<{ title: string }>
>("documents:read");
const write = makeFunctionReference<"mutation", { slug: string; title: string }>("documents:write");

const client = new ConvexEmbeddedClient(
  __SHELL_REMOTE_URL__ === null ? {} : { url: __SHELL_REMOTE_URL__ },
);

declare global {
  var __shell:
    | {
        connection(): string;
        read(prefix: string): Promise<string[]>;
        write(title: string): Promise<void>;
      }
    | undefined;
  /** Why the client failed to open, so the law reports it instead of waiting out a deadline. */
  var __shellFailure: string | undefined;
}

void client.open().then(
  () => {
    globalThis.__shell = {
      connection() {
        return JSON.stringify(client.connection.get());
      },
      async read(prefix) {
        const rows = await client.query(read, { limit: 100, prefix });
        return rows.map((row) => row.title);
      },
      async write(title) {
        await client.mutation(write, { slug: title, title });
      },
    };
  },
  (error: unknown) => {
    globalThis.__shellFailure =
      error instanceof Error ? `${error.name}: ${error.message}` : String(error);
  },
);
