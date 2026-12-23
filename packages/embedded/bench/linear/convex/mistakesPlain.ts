import { mutationGeneric, queryGeneric } from "convex/server";
import { v } from "convex/values";

import { both, CONVEX, given, large as past, make, MISTAKES } from "./mistaken";

export const large = queryGeneric({ args: {}, handler: async () => past() });

export const made = mutationGeneric({
  args: { at: v.number(), ...given },
  handler: async (ctx, { at, ...given }) => await make(ctx, at, given),
});

/** Mistake `at`'s name and, where it is one of Convex's too, what {@link tried}'s handler
 * catches as a plain Convex function; nothing past the last. */
export const tried = mutationGeneric({
  args: { run: v.string(), at: v.number() },
  handler: async (ctx, { run, at }) => {
    const [name] = MISTAKES[at] ?? [];
    if (name === undefined) return null;
    if (!Object.hasOwn(CONVEX, name)) return { name };
    const mistaken = `plain ${run}/${at}`;
    const id = String(await ctx.db.insert("reads", { run: mistaken, n: 0, body: "" }));
    await ctx.db.insert("reads", { run: mistaken, n: 1, body: "" });
    const gone = await ctx.db.insert("reads", { run: mistaken, n: 2, body: "" });
    await ctx.db.delete(gone);
    const held = { run: mistaken, id, gone: String(gone), note: "<unnamed>", lost: "<unnamed>" };
    return { name, caught: await both(ctx, at, "mistakesPlain:made", held) };
  },
});
