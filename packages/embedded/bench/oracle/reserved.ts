/**
 * `node node_modules/.cache/oracle-build/reserved.mjs`: three parts read at once by a component
 * query past its first part, `ConvexReads.parts` over three 700 KB chunk bodies, with room for one
 * more document as large as Convex allows and not two. Each read past the first part counts the
 * reads still running before it awaits, so no two spend one reserve: the parts end typed, never
 * past Convex's 16 MiB read limit (docs/spec/runtime/limits/transactions.yaml, Reserved).
 */
import { ConvexReads } from "../../src/component/chunked/reads";
import { Meter } from "../../src/component/meter";
import { Reserved } from "../../src/component/reserved";
import { ReserveSpentError } from "../../src/lib/error";
import { LIMITS } from "../../src/lib/limits";
import { type Ctx, Versions } from "./store";

const FIELD = "reserved";
const INCS = [1, 2, 3];
const BODY = 700_000;

const store = new Versions();
await store.write(async (ctx) => {
  for (const inc of INCS)
    await ctx.db.insert("chunkBodies", { field: FIELD, inc, chunk: new ArrayBuffer(BODY) });
});
const outcome = await store.read(store.now, async (ctx: Ctx) =>
  ctx.bound(
    {
      bytesRead: Math.floor(1.5 * LIMITS.documentBytes),
      documentsRead: LIMITS.documentsRead,
      databaseQueries: LIMITS.indexRanges,
    },
    async () => {
      const meter: Meter = Reflect.construct(Meter, [ctx]);
      const db: Reserved = Reflect.construct(Reserved, [ctx.db, meter]);
      db.passed();
      const reads: ConvexReads = Reflect.construct(ConvexReads, [{ ...ctx, db }]);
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
const pass = outcome === "spent";
process.stdout.write(
  `${JSON.stringify({
    item: "P1",
    gate: "reserved: three parts read at once with room for one end typed, within Convex's read limit",
    unit: "parts ending typed",
    n: 1,
    m: 1,
    at: Number(pass),
    atM: 1,
    bound: "= 1",
    pass,
    outcome,
  })}\n`,
);
process.exitCode = pass ? 0 : 1;
