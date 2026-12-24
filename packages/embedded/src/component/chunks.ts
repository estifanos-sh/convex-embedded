import { type Infer, v } from "convex/values";

import { hostedError } from "../lib/error";
import { Reserved } from "./reserved";
import type { Usage } from "../lib/limit";
import { mutation, type MutationCtx, query, type QueryCtx } from "./server";
import { Answers, type Chunks } from "./chunked/answer";
import { Folder } from "./chunked/fold";
import { Host } from "./chunked/hosted";
import { ConvexReads } from "./chunked/reads";
import { ConvexStore, stored } from "./chunked/store";
import type { Dictionary } from "./chunked/dictionary";
import { ensureKind, kindValidator } from "./chunked/kind";
import { framedValidator, Patched } from "./chunked/patched";
import { versionValidator } from "./chunked/version";
import {
  followedValidator,
  refusedFollowValidator,
  renewedFollowValidator,
  startedValidator,
} from "../server/batch";
import { type Held, heldValidator } from "./chunked/holder";
import { Ancestry } from "./sequenced/ancestry";
import { Capabilities } from "./sequenced/capabilities";
import { Meter, readValidator } from "./meter";
import { handlesValidator } from "./handles";
import { Stamp } from "./stamp";
import { markersValidator, nextValidator, statusAnswerValidator } from "./status";
import type { Follow, Hold, Hosted as HostedLaw } from "../../../../docs/spec/fields/log.yaml";
import type { Indexed, Moved, Markers, Status } from "../../../../docs/spec/sync/peers.yaml";
import type { Hosted as HostedReset } from "../../../../docs/spec/sync/reset.md";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Renewed } from "../../../../docs/spec/fields/feeds.yaml";

export const experimental_reuseContext = true;

/** {@link Moved} */
const succeeded = async (
  db: QueryCtx["db"],
  answers: Answers,
  writer: string,
  field: string,
  dictionary: Dictionary,
): Promise<Infer<ReturnType<typeof nextValidator>> | undefined> => {
  const next = await Ancestry.next(db, writer);
  if (next === undefined) return undefined;
  const hex = next.writer.hex;
  const status = (await answers.status(hex, field)) ?? null;
  const ready = await answers.ready(hex);
  const index = (await dictionary.read(hex))?.index;
  return {
    writer: hex,
    from: next.from,
    status,
    ...(ready === undefined ? {} : { ready }),
    ...(index === undefined ? {} : { index }),
  };
};

const shippedValidator = () =>
  startedValidator().extend({
    nested: v.array(
      v.object({
        address: v.array(v.string()),
        router: v.bytes(),
        directory: v.optional(v.bytes()),
        /** docs/spec/fields/kinds.yaml, Composed */
        docs: v.optional(v.array(v.object({ inc: v.number(), chunk: v.bytes() }))),
        maps: v.optional(v.array(v.bytes())),
      }),
    ),
  });

const shipped = (
  answer: Extract<Chunks, { kind: "started" }>,
): Infer<ReturnType<typeof shippedValidator>> => ({
  kind: "started",
  control: answer.control,
  seed: answer.seed,
  ...(answer.seeded === undefined ? {} : { seeded: answer.seeded }),
  row: answer.row,
  router: stored(answer.router),
  ...(answer.directory === undefined ? {} : { directory: stored(answer.directory) }),
  nested: answer.nested.map((each) => ({
    address: [...each.address],
    router: stored(each.router),
    ...(each.directory === undefined ? {} : { directory: stored(each.directory) }),
    ...(each.docs === undefined
      ? {}
      : { docs: each.docs.map((doc) => ({ inc: doc.inc, chunk: stored(doc.chunk) })) }),
    ...(each.maps === undefined ? {} : { maps: each.maps.map(stored) }),
  })),
  chunks: answer.chunks.map((each) => ({ inc: each.inc, chunk: stored(each.chunk) })),
  maps: answer.maps.map(stored),
  ...(answer.retired === undefined ? {} : { retired: answer.retired }),
  ...(answer.own === undefined ? {} : { own: answer.own }),
  ...(answer.members === undefined ? {} : { members: [...answer.members] }),
  status: answer.status ?? null,
  ...(answer.raw === undefined ? {} : { raw: answer.raw }),
});

export type HostedField =
  | "unchanged"
  | {
      folded: Held;
      row: { writer: string; index: number; records: ArrayBuffer };
      outweighed?: true;
    };

/** {@link Hold} */
export const hostingFieldValidator = () =>
  v.object({
    field: v.string(),
    table: v.string(),
    rowId: v.string(),
    name: v.string(),
    kind: kindValidator(),
    value: v.any(),
    rest: v.number(),
    entry: v.optional(versionValidator()),
    written: v.any(),
    framed: framedValidator(),
  });

/** docs/spec/runtime/limits/transactions.yaml, Ranged */
export const owedValidator = () =>
  v.object({ bytesWritten: v.optional(v.number()), documentsWritten: v.optional(v.number()) });

export const hostedFieldValidator = () =>
  v.union(
    v.literal("unchanged"),
    v.object({
      folded: heldValidator(v.optional(v.any())),
      row: v.object({ writer: v.string(), index: v.number(), records: v.bytes() }),
      /** docs/spec/fields/merge.yaml, Floor */
      outweighed: v.optional(v.literal(true)),
    }),
  );

/** {@link Hold}; {@link HostedLaw} */
export const hostedFields = async (
  ctx: MutationCtx,
  fields: readonly Infer<ReturnType<typeof hostingFieldValidator>>[],
  owing?: Infer<ReturnType<typeof owedValidator>>,
): Promise<HostedField[]> => {
  if (fields.length === 0) return [];
  const out: HostedField[] = [];
  const patched = new Patched();
  const folders: Folder[] = [];
  let owed: Partial<Usage> = owing ?? {};
  const store = new ConvexStore(ctx, new Map(fields.map(({ field, rowId }) => [field, rowId])));
  for (const { rest, framed, ...args } of fields) {
    const hosted = { ...args, kind: ensureKind(args.kind) };
    const read = await store.head(args.field);
    const written = await new Host(store).write(hosted, read);
    const patch = {
      name: args.name,
      kind: hosted.kind,
      value: args.value,
      entry: args.entry,
      framed,
    };
    if (typeof written === "string") {
      owed = Meter.plus(owed, patched.add({ ...patch, restored: false }, { kind: "idle" }));
      out.push(written);
      continue;
    }
    const { field, table, rowId, name, value, entry } = args;
    const folding = new Folder(store);
    folders.push(folding);
    const folded = await folding.fold(
      {
        field,
        table,
        rowId,
        name,
        kind: hosted.kind,
        value,
        rest,
        ...(entry === undefined ? {} : { entry }),
        own: [written],
      },
      read,
    );
    const index = folding.named(written.writer);
    if (index === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a hosted run's row its field's fold did not take");
    const restored = folded.kind === "folded" && folded.entered && !folded.shown;
    owed = Meter.plus(owed, patched.add({ ...patch, restored }, folded));
    out.push({
      folded:
        folded.kind === "folded" && folded.shown && folding.unmoved()
          ? Folder.kept(folded)
          : folded,
      row: { writer: written.writer, index, records: written.records },
      ...(owing === undefined && folding.outweighed ? { outweighed: true as const } : {}),
    });
  }
  if (owing === undefined) await Folder.leave(folders);
  else await Folder.close(folders, owed);
  return out;
};

/** {@link Hold}; {@link HostedLaw}; {@link HostedReset}; docs/spec/sync/reset.md, Minted */
export const hosted = mutation({
  get args() {
    return {
      fields: v.array(hostingFieldValidator()),
      handles: v.optional(handlesValidator()),
    };
  },
  get returns() {
    return v.union(
      v.literal("reset"),
      v.object({ reminting: v.number() }),
      v.array(hostedFieldValidator()),
    );
  },
  handler: async (
    ctx,
    { fields, handles },
  ): Promise<"reset" | { reminting: number } | HostedField[]> => {
    if (!(await Stamp.stands(ctx, handles))) {
      const reminting = await Stamp.reminting(ctx.db);
      return reminting === undefined ? "reset" : { reminting: reminting.index ?? 0 };
    }
    return await hostedFields(ctx, fields);
  },
});

const answered = () =>
  v.union(
    v.object({ kind: v.literal("unstarted") }),
    shippedValidator().extend({ adopted: v.boolean() }),
    followedValidator(),
    refusedFollowValidator(),
    renewedFollowValidator(),
  );

const wired = (answer: Chunks): Infer<ReturnType<typeof answered>> => {
  if (answer.kind === "unstarted") return answer;
  if (answer.kind === "followed")
    return {
      ...answer,
      members: answer.members === undefined ? undefined : [...answer.members],
      status: answer.status ?? null,
      folds: answer.folds.map((fold) => ({
        counter: fold.counter,
        nonce: fold.nonce,
        next: fold.next,
        records: stored(fold.records),
        entries: stored(fold.entries),
      })),
    };
  return { ...shipped(answer), adopted: answer.adopted };
};

/** {@link Follow}, {@link Wait}, {@link Renewed} */
export const follow = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      writer: v.optional(v.string()),
      rows: v.array(
        v.object({
          owner: v.object({ table: v.string(), rowId: v.string() }),
          fields: v.array(
            v.object({
              field: v.string(),
              name: v.string(),
              upTo: v.optional(v.int64()),
              cap: v.optional(v.string()),
              kind: kindValidator(),
              value: v.any(),
              entry: v.optional(versionValidator()),
              version: v.optional(versionValidator()),
              /** docs/spec/sync/peers.yaml, Placed */
              members: v.optional(v.array(v.string())),
            }),
          ),
        }),
      ),
    };
  },
  get returns() {
    return v.object({ rows: v.array(v.array(answered())), costliest: readValidator() });
  },
  handler: async (ctx, args) => {
    const capabilities = await Capabilities.open(ctx.db);
    const meter = new Meter(ctx);
    const db = new Reserved(ctx.db, meter);
    const reads = new ConvexReads(
      { ...ctx, db },
      new Map(
        args.rows.flatMap(({ owner, fields }) =>
          fields.map(({ field }) => [field, owner.rowId] as const),
        ),
      ),
    );
    const answers = new Answers(reads);
    const rows = [];
    let costliest: Partial<Usage> = {};
    for (const row of args.rows) {
      const metrics = await meter.metrics();
      const out = [];
      try {
        for (const asked of row.fields) {
          const owner = { ...row.owner, name: asked.name };
          const bound = await capabilities.bound(reads, args.identity, owner, asked);
          if (bound.kind !== "read") {
            out.push(bound);
            continue;
          }
          out.push(
            wired(
              await answers.chunks(
                asked.field,
                ensureKind(asked.kind),
                asked.value,
                asked.entry,
                asked.version,
                args.writer,
                [],
                undefined,
                asked.members,
              ),
            ),
          );
        }
      } catch (error) {
        Reserved.spent(error);
        break;
      }
      rows.push(out);
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
      db.passed();
    }
    return {
      rows,
      costliest: {
        databaseQueries: costliest.databaseQueries ?? 0,
        documentsRead: costliest.documentsRead ?? 0,
        bytesRead: costliest.bytesRead ?? 0,
      },
    };
  },
});

/** {@link Indexed}, {@link Moved}, {@link Status} */
export const status = query({
  get args() {
    return { writer: v.string(), field: v.string(), record: v.optional(v.number()) };
  },
  get returns() {
    return statusAnswerValidator();
  },
  handler: async (ctx, args) => {
    const answers = new Answers(new ConvexReads(ctx));
    const status = (await answers.status(args.writer, args.field)) ?? null;
    if (args.record === undefined) return { status };
    const dictionary = await answers.dictionary(args.field);
    const index = (await dictionary.read(args.writer))?.index;
    const next = await succeeded(ctx.db, answers, args.writer, args.field, dictionary);
    return {
      status,
      ...(index === undefined ? {} : { index }),
      ...(next === undefined ? {} : { next }),
    };
  },
});

/** {@link Ahead}, {@link Wait}, {@link Markers} */
export const markers = query({
  get args() {
    return {
      writer: v.union(v.object({ current: v.string() }), v.object({ member: v.string() })),
    };
  },
  get returns() {
    return markersValidator({ _id: v.id("chunkMarkers") });
  },
  handler: async (ctx, args) => {
    const answers = new Answers(new ConvexReads(ctx));
    const writer = "current" in args.writer ? args.writer.current : args.writer.member;
    const markers = (await answers.markers(writer)).map((marker) => ({
      _id: marker._id,
      field: marker.field,
      flipped: marker.flipped,
    }));
    // docs/spec/sync/reclaim.yaml, Ahead
    if ("current" in args.writer) return { markers };
    return { markers, ...(await answers.standing(writer)) };
  },
});
