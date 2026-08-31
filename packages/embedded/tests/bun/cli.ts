import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { ConvexEmbeddedClient } from "../../src/bun";
import { defineFunctions } from "../../src/runtime/functions";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";

const schema = defineEmbeddedSchema({
  messages: replicatedTable({ channel: v.string(), body: v.string() }).index("by_channel", [
    "channel",
  ]),
});
type DataModel = DataModelFromSchemaDefinition<typeof schema>;
const { query, mutation } = defineFunctions<DataModel>().replicated;

const modules = {
  messages: {
    send: mutation({
      args: { channel: v.string(), body: v.string() },
      handler: (ctx, args) => ctx.db.insert("messages", args),
    }),
    list: query({
      args: { channel: v.string() },
      handler: (ctx, args) =>
        ctx.db
          .query("messages")
          .withIndex("by_channel", (q) => q.eq("channel", args.channel))
          .collect(),
    }),
  },
};

const send = makeFunctionReference<"mutation", { channel: string; body: string }, string>(
  "messages:send",
);
const list = makeFunctionReference<"query", { channel: string }, { body: string }[]>(
  "messages:list",
);

const [command = "list", ...rest] = process.argv.slice(2);
const path = process.env.CONVEX_EMBEDDED_DB ?? ".convex-embedded/db.sqlite3";
const client = new ConvexEmbeddedClient({ modules, native: workspaceAddon(), path, schema });
await client.open();

if (command === "send") {
  console.log(await client.mutation(send, { body: rest.join(" "), channel: "general" }));
} else if (command === "list") {
  for (const message of await client.query(list, { channel: "general" })) {
    console.log(message.body);
  }
} else {
  console.error("usage: convex-embedded [list | send <body>]");
  process.exitCode = 2;
}

await client.close();

/**
 * A published app gets its addon from `@estifanos-sh/convex-embedded/bun/native`, whose literal
 * `require` per target is what lets `bun build --compile` embed it. This checkout builds its addon
 * from source instead of installing a platform package, so this entry names those paths the same
 * way: only the branch matching the build target survives, and only its addon is embedded.
 */
function workspaceAddon(): unknown {
  if (process.platform === "darwin" && process.arch === "arm64") {
    return require("../../dist/native/darwin-arm64/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    return require("../../dist/native/linux-arm64-gnu/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "x64") {
    return require("../../dist/native/linux-x64-gnu/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return require("../../dist/native/win32-x64/convex-embedded.node");
  }
  throw new Error(`no workspace addon was built for ${process.platform}-${process.arch}`);
}
