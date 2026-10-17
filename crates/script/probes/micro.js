// The engines spike's micro operations (`spikes/engines/js/micro.ts`), the same work per op.
export const empty = async () => null;

export const read = async (ctx, { id }) => {
  await ctx.db.get(id);
  return null;
};

const values = new Map();
const fixture = (bytes) => {
  if (bytes === 0) return {};
  if (bytes <= 200)
    return {
      title: "a hundred bytes of row",
      n: 42,
      done: false,
      tags: ["alpha", "beta"],
      score: 0.5,
    };
  const items = [];
  let size = 12;
  for (let n = 0; size < bytes; n += 1) {
    items.push({ n, s: "abcdefghijklmnopqrstuvwxyzabcdefgh" });
    size += 20 + 34 + String(n).length;
  }
  return { items };
};

export const write = async (ctx, { id, size }) => {
  let value = values.get(size);
  if (value === undefined) values.set(size, (value = fixture(size)));
  await ctx.db.patch(id, { v: value });
  return null;
};

export const awaits = async (_ctx, { n }) => {
  for (let i = 0; i < n; i += 1) await i;
  return null;
};

export const reads = async (ctx, { id, n }) => {
  for (let i = 0; i < n; i += 1) await ctx.db.get(id);
  return null;
};

/** A result whose getter reads through the port while the engine encodes it. */
export const reentrant = async (ctx, { id }) => ({
  get row() {
    void ctx.db.get(id);
    return "read during encode";
  },
  after: [1, 2, 3],
});
