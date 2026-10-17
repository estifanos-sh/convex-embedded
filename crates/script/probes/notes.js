// The bench's notes and cards handlers (`packages/embedded/bench/linear/convex`), as the engines
// spike ran them: a keystroke, a list append and a page of cards.
export const create = (ctx) =>
  ctx.db.insert("notes", { body: { text: "", marks: [] }, plain: "", doc: {} });

export const type = async (ctx, { id, text }) => {
  const note = await ctx.db.get(id);
  if (note === null) throw new Error(`note ${id} not found`);
  await ctx.db.patch(id, { body: { text: note.body.text + text, marks: note.body.marks } });
  return null;
};

export const append = async (ctx, { id, n }) => {
  const note = await ctx.db.get(id);
  if (note === null) throw new Error(`note ${id} not found`);
  await ctx.db.patch(id, { doc: { items: [...(note.doc.items ?? []), { n }] } });
  return null;
};

export const seed = async (ctx, { n, note }) => {
  await ctx.db.insert("cards", note === undefined ? { n } : { n, note });
  return null;
};

export const page = async (ctx, { limit }) =>
  (await ctx.db.query("cards").withIndex("by_n").take(limit)).map(({ n, note }) => ({
    n,
    note: note ?? null,
  }));
