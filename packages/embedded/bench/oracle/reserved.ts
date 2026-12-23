/**
 * `node node_modules/.cache/oracle-build/reserved.mjs`: three parts read at once by a component
 * query past its first part, `ConvexReads.parts` over three 700 KB chunk bodies, with room for one
 * more document as large as Convex allows and not two. Each read past the first part counts the
 * reads still running before it awaits, so no two spend one reserve: the parts end typed, never
 * past Convex's 16 MiB read limit (docs/spec/runtime/limits/transactions.yaml, Reserved). Every
 * index range a reserved read begins ends with it: a `first` over three rows, a directory page its
 * room stops after one change and the parts the reserve refuses leave no range open.
 */
import { Changes } from "../../src/component/changes";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Meter } from "../../src/component/meter";
import { Reserved } from "../../src/component/reserved";
import { ReserveSpentError } from "../../src/lib/error";
import { LIMITS } from "../../src/lib/limits";
import { type Ctx, Versions } from "./store";

const FIELD = "reserved";
const INCS = [1, 2, 3];
const BODY = 700_000;
const PRINCIPAL = "reserved";

const store = new Versions();
await store.write(async (ctx) => {
  for (const inc of INCS) {
    await ctx.db.insert("chunkBodies", { field: FIELD, inc, chunk: new ArrayBuffer(BODY) });
    const [key, changed] = [`key ${inc}`, BigInt(inc)];
    await ctx.db.insert("directory", {
      key,
      principal: PRINCIPAL,
      index: changed,
      writer: PRINCIPAL,
      changed,
    });
    await ctx.db.insert("directoryGone", { key, principal: PRINCIPAL, changed: changed + 10n });
  }
});
const reserved = (ctx: Ctx): Reserved => {
  const db: Reserved = Reflect.construct(Reserved, [ctx.db, Reflect.construct(Meter, [ctx])]);
  db.passed();
  return db;
};
const firsts = await store.read(store.now, async (ctx: Ctx) => {
  await reserved(ctx)
    .query("directory")
    .withIndex("by_changed", (q) => q.eq("principal", PRINCIPAL))
    .first();
  return store.open;
});
const paged = await store.read(store.now, async (ctx: Ctx) => {
  const changes: Changes = Reflect.construct(Changes, [ctx]);
  await changes.since(PRINCIPAL, 0n, 64);
  return store.open;
});
const outcome = await store.read(store.now, async (ctx: Ctx) =>
  ctx.bound(
    {
      bytesRead: Math.floor(1.5 * LIMITS.documentBytes),
      documentsRead: LIMITS.documentsRead,
      databaseQueries: LIMITS.indexRanges,
    },
    async () => {
      const reads: ConvexReads = Reflect.construct(ConvexReads, [{ ...ctx, db: reserved(ctx) }]);
      return await reads.parts(FIELD, INCS).then(
        () => "read",
        (error: unknown) =>
          error instanceof ReserveSpentError
            ? "spent"
            : `failed: ${error instanceof Error ? error.message : String(error)}`,
      );
    },
  ),
);
const open = [firsts, paged, store.open];
const pass = outcome === "spent" && open.every((ranges) => ranges === 0);
process.stdout.write(
  `gate ${JSON.stringify({
    item: "P1",
    gate: "reserved: three parts read at once with room for one end typed, within Convex's read limit, and no range a reserved read begins left open",
    unit: "parts ending typed; ranges left open by a first, a stopped page and the refused parts",
    n: 1,
    m: 1,
    at: Number(pass),
    atM: 1,
    bound: "= 1",
    pass,
    outcome,
    open,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
