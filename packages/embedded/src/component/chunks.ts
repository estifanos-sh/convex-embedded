import { type Infer, v } from "convex/values";

import { EmbeddedInadmissibleError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { stateRefused } from "../contract/wire";
import { Contract } from "./contract";
import { Secret } from "./sequenced/secret";
import { Reserved } from "./reserved";
import { query, type QueryCtx } from "./server";
import { Answers, type Chunks } from "./chunked/answer";
import { ConvexReads } from "./chunked/reads";
import { stored } from "./chunked/store";
import type { Dictionary } from "./chunked/dictionary";
import { ensureKind, kindValidator } from "./chunked/kind";
import { versionValidator } from "./chunked/version";
import { startedValidator } from "../server/batch";
import { Ancestry } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { Meter } from "./meter";
import { memberValidator, nextValidator, statusAnswerValidator } from "./status";
import type { Indexed, Moved, Status } from "../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Wait } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Abreast, Sealed } from "../../../../docs/spec/sync/pages.yaml";

export const experimental_reuseContext = true;

/** {@link Moved} */
const succeeded = async (
  db: QueryCtx["db"],
  answers: Answers,
  writer: string,
  dictionary: Dictionary,
): Promise<Infer<ReturnType<typeof nextValidator>> | undefined> => {
  const next = await Ancestry.next(db, writer);
  if (next === undefined) return undefined;
  const hex = next.writer.hex;
  const ready = await answers.ready(hex);
  const index = (await dictionary.read(hex))?.index;
  return {
    writer: hex,
    from: next.from,
    ...(ready === undefined ? {} : { ready }),
    ...(index === undefined ? {} : { index }),
  };
};

const shipped = (
  answer: Extract<Chunks, { kind: "started" }>,
): Infer<ReturnType<typeof startedValidator>> => ({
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
  ...(answer.floor === undefined ? {} : { floor: answer.floor }),
  ...(answer.own === undefined ? {} : { own: answer.own }),
  ...(answer.members === undefined ? {} : { members: [...answer.members] }),
  ...(answer.raw === undefined ? {} : { raw: answer.raw }),
});

const abreastValidator = () =>
  v.union(
    v.object({ kind: v.literal("unstarted") }),
    startedValidator().extend({ adopted: v.boolean() }),
    v.object({ kind: v.literal("left"), room: v.union(v.literal("limit"), v.literal("passed")) }),
  );

type Abreasted = Infer<ReturnType<typeof abreastValidator>>;

/** {@link Abreast} */
const RETURNED = LIMITS.functionResultBytes - LIMITS.documentBytes;

/** {@link Abreast}, {@link Sealed} */
export const abreast = query({
  get args() {
    return {
      writer: v.optional(v.string()),
      members: v.array(v.string()),
      texts: v.array(
        v.object({
          field: v.string(),
          rowId: v.string(),
          kind: kindValidator(),
          row: v.optional(v.object({ value: v.any(), digest: v.string() })),
          entry: v.optional(versionValidator()),
          named: v.optional(
            v.object({ version: v.optional(versionValidator()), adopted: v.boolean() }),
          ),
        }),
      ),
    };
  },
  get returns() {
    return v.object({ mac: v.bytes(), texts: v.array(abreastValidator()) });
  },
  handler: async (ctx, { writer, members, texts }) => {
    const contract = await Contract.open(ctx.db);
    if ((await contract.stance()) !== "current") throw stateRefused();
    const meter = new Meter(ctx);
    const db = new Reserved(ctx.db, meter);
    db.passed();
    const reads = new ConvexReads(
      { ...ctx, db },
      new Map(texts.map(({ field, rowId }) => [field, rowId] as const)),
    );
    const answers = new Answers(reads);
    let returned = 0;
    const read = async ({
      field,
      kind,
      row,
      entry,
      named,
    }: (typeof texts)[number]): Promise<Abreasted | undefined> => {
      if (row === undefined) return undefined;
      const head = await reads.head(field);
      if (head === null) return { kind: "unstarted" };
      const need = Answers.need(head) + LIMITS.documentBytes;
      if (Meter.short(await meter.metrics(), { bytesRead: need }) !== undefined) return undefined;
      const answer = await answers.abreast(
        field,
        ensureKind(kind),
        row,
        entry,
        named,
        writer,
        members,
        head,
      );
      if (answer.kind === "unstarted") return answer;
      const started = { ...shipped(answer), adopted: answer.adopted };
      const bytes = DocumentSize.value(started);
      if (returned + bytes > RETURNED) return undefined;
      returned += bytes;
      return started;
    };
    const out: Abreasted[] = [];
    let brought = false;
    for (const asked of texts) {
      const answer = await read(asked).catch((error: unknown) =>
        error instanceof EmbeddedInadmissibleError && error.data.refusal === "limitExceeded"
          ? undefined
          : Reserved.spent(error),
      );
      out.push(answer ?? { kind: "left", room: brought ? "passed" : "limit" });
      brought ||= answer?.kind === "started";
    }
    return { ...Secret.keys(contract.row), texts: out };
  },
});

/** {@link Indexed}, {@link Moved}, {@link Status} */
export const status = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      writer: v.string(),
      field: v.string(),
      record: v.optional(v.number()),
    };
  },
  get returns() {
    return statusAnswerValidator();
  },
  handler: async (ctx, args) => {
    if (
      args.record === undefined ||
      (await Replicas.owned(ctx.db, args.writer, args.identity)) === undefined
    )
      return {};
    const answers = new Answers(new ConvexReads(ctx));
    const dictionary = await answers.dictionary(args.field);
    const index = (await dictionary.read(args.writer))?.index;
    const next = await succeeded(ctx.db, answers, args.writer, dictionary);
    return {
      ...(index === undefined ? {} : { index }),
      ...(next === undefined ? {} : { next }),
    };
  },
});

/** {@link Ahead}, {@link Wait}, {@link Sealed} */
export const member = query({
  get args() {
    return { identity: v.optional(v.string()), writer: v.string() };
  },
  get returns() {
    return memberValidator();
  },
  handler: async (ctx, { identity, writer }) => {
    const admission = await Replicas.owned(ctx.db, writer, identity);
    return admission === undefined ? {} : Answers.standing(admission);
  },
});
