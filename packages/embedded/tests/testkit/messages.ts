import { type DataModelFromSchemaDefinition, makeFunctionReference } from "convex/server";
import { v } from "convex/values";

import { defineFunctions } from "./functions";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";

export const messageSchema = defineEmbeddedSchema({
  messages: replicatedTable({ channel: v.string(), body: v.string() }).index("by_channel", [
    "channel",
  ]),
});
const { query, mutation } =
  defineFunctions<DataModelFromSchemaDefinition<typeof messageSchema>>().replicated;

export const messages = {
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
};

export const sendMessage = makeFunctionReference<
  "mutation",
  { channel: string; body: string },
  string
>("messages:send");
export const listMessages = makeFunctionReference<"query", { channel: string }, { body: string }[]>(
  "messages:list",
);
