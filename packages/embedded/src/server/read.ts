import type { GenericDataModel, GenericQueryCtx } from "convex/server";
import type { GenericId } from "convex/values";

import { validateJson, worded } from "../client/validate";
import { valueText } from "../client/shown";
import { Value } from "../client/value";
import { Meter } from "../component/meter";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import {
  builtData,
  EMBEDDED_ERROR_CODES,
  EmbeddedInvalidArgumentError,
  hostedError,
  inadmissible,
  redacted,
  uncaught,
} from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import type { Read as ReadRequest, ReadAnswer } from "../lib/read";
import { record } from "../lib/record";
import { refusal } from "../runtime/context/values";
import { Rows } from "../lib/rows";
import { DocumentSize } from "../lib/size";
import { Abreast, type Text } from "./abreast";
import { Bounds } from "./bounds";
import type { Disclosed } from "./asked";
import { Files } from "./files";
import { Lineages } from "./lineage";
import { Paged } from "./paged";
import { applicationName, componentPath } from "./hosted";
import { queryCall, type QueryRun, replicatedRunQuery, unplaced } from "./query";
import { type Held, Reader } from "./reader";
import { Syscalls } from "./syscalls";
import type { Disclosed as DisclosedLaw } from "../../../../docs/spec/queries.yaml";
import type { Reduced, Transport, Withheld } from "../../../../docs/spec/sync/pages.yaml";
import type { Replaced } from "../../../../docs/spec/errors/redaction.yaml";
import type { Results } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** docs/spec/runtime/limits/transactions.yaml, Query */
const PAGE_HELD: Partial<Usage> = {
  documentsRead: LIMITS.pageDocumentsRead,
  bytesRead: LIMITS.pageBytesRead,
  databaseQueries: LIMITS.pageIndexRanges,
};

type Ctx = GenericQueryCtx<GenericDataModel>;
type Result = Extract<ReadAnswer, { kind: "result" }>;
/** {@link Transport} */
type Beside = Pick<Result, "rows" | "files" | "stand">;

interface Ran {
  readonly text: string;
  readonly withheld: Result["withheld"];
  readonly beside: Beside;
  readonly disclosed: readonly Disclosed[];
  readonly held: readonly Held[];
}

/** {@link Reduced} */
export class Read {
  constructor(
    private readonly ctx: Ctx,
    private readonly query: QueryRun,
    private readonly request: ReadRequest,
    private readonly name: string,
  ) {}

  /** {@link Reduced} */
  async run(authored: unknown): Promise<ReadAnswer> {
    if (this.request.contract !== CURRENT_WIRE_CONTRACT_ID)
      throw hostedError("EMBEDDED_PROTOCOL_MISMATCH", "A read's wire is not this deployment's.");
    const missing = unplaced(this.query.installation.manifest, this.name, "query");
    if (missing !== undefined) {
      const { message, ...typed } = missing;
      return { kind: "refused", refused: message, ...typed };
    }
    const bounds = new Bounds();
    const syscalls = new Syscalls();
    syscalls.open();
    try {
      let ran: Ran;
      try {
        ran = await this.#ran(authored);
      } catch (thrown) {
        const error = uncaught(thrown);
        /** {@link Replaced} */
        return this.#refused((await new Meter(this.ctx).refuse(error)) ?? error);
      }
      return await this.#answered(bounds, ran);
    } finally {
      syscalls.close();
    }
  }

  /** {@link Reduced}, {@link DisclosedLaw} */
  async #ran(authored: unknown): Promise<Ran> {
    const { installation, declared } = this.query;
    const { ctx } = this;
    const lineages: Lineages = new Lineages(ctx, installation, {
      get: async (table, id) => await ctx.db.get(table, id),
    });
    const scoped = new Rows<true>();
    for (const { table, rowId } of this.request.scoped ?? []) scoped.set(table, rowId, true);
    const reader = new Reader(ctx.db, installation, () => lineages, scoped);
    const run: Parameters<typeof replicatedRunQuery>[2] = async (reference, args, options) => {
      if (applicationName(reference) !== undefined) reader.missed("scan");
      const result: unknown = await ctx.runQuery(reference, args, options);
      const component = componentPath(reference);
      if (component !== undefined) reader.revised(component, result);
      return result;
    };
    const runQuery = queryCall(
      "query",
      undefined,
      replicatedRunQuery(installation, lineages, run, run),
    );
    const { bound } = await lineages.bind({ bound: authored });
    if (this.query.args !== undefined && Value.plain(bound) === undefined)
      throw new EmbeddedInvalidArgumentError(
        worded.argument(
          `Expected to receive an object as the function's argument. Instead received: ${valueText(bound)}`,
        ),
      );
    validateJson(bound, declared.authored, worded.argument, lineages);
    const meter = new Meter(ctx);
    const app: Ctx = {
      ...ctx,
      db: reader,
      runQuery,
      meta: {
        ...ctx.meta,
        getTransactionMetrics: async () =>
          Meter.shown(Meter.less(await meter.metrics(), PAGE_HELD)),
      },
      storage: {
        ...ctx.storage,
        getUrl: async (id: GenericId<"_storage">) => {
          const url = await ctx.storage.getUrl(id);
          reader.asked.url(id, url);
          return url;
        },
        getMetadata: async (id: GenericId<"_storage">) => {
          const metadata = await ctx.storage.getMetadata(id);
          reader.asked.document(id, metadata);
          return metadata;
        },
      },
    };
    const from = await meter.used();
    const value = (await this.query.handler(app, bound)) ?? null;
    Read.#held(from, await meter.used(), reader.paged);
    const text = Read.#spelled(value);
    /** docs/spec/fields/disclosure.yaml, Returned */
    const copy = Value.convex(Value.parse(text));
    const crossed = Limit.crossed(copy);
    if (crossed !== undefined) {
      const { name } = await ctx.meta.getFunctionMetadata();
      throw inadmissible("limitExceeded", Limit.returned(name, crossed));
    }
    if (declared.returns !== undefined)
      validateJson(copy, declared.returns, worded.returned, lineages);
    const { rows, withheld, held, stand } = reader.returned(copy);
    return {
      disclosed: reader.asked.disclosed(copy),
      text,
      withheld,
      held,
      beside: {
        ...(rows.length === 0 ? {} : { rows: Paged.encode(rows) }),
        ...(stand.length === 0 ? {} : { stand }),
      },
    };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Query, Text */
  static #held(this: void, from: Usage, to: Usage, paged: Partial<Usage>): void {
    for (const metric of Limit.METRICS) {
      const held = PAGE_HELD[metric];
      if (held === undefined) continue;
      if (to[metric] - from[metric] - (paged[metric] ?? 0) > Limit.OF[metric] - held)
        throw inadmissible("limitExceeded", Limit.text(metric));
    }
  }

  /** {@link Replaced} */
  static #spelled(this: void, value: unknown): string {
    try {
      return JSON.stringify(Value.convexJson(value));
    } catch (error) {
      throw refusal(value) ?? error;
    }
  }

  /** {@link Transport}, {@link Results} */
  async #answered(
    bounds: Bounds,
    { text, withheld, beside, disclosed, held }: Ran,
  ): Promise<ReadAnswer> {
    const { named } = this.request;
    let brought: Text[];
    let files: Awaited<ReturnType<Files["read"]>>;
    try {
      files = await new Files(this.ctx, this.query.installation, bounds).read(disclosed);
      brought =
        named === undefined
          ? []
          : await new Abreast(this.query.installation, this.ctx).read(held, named);
    } catch (thrown) {
      const error = (await new Meter(this.ctx).refuse(thrown)) ?? thrown;
      const answer = Read.#withheld(error);
      if (answer === undefined) throw error;
      return answer;
    }
    const answer: ReadAnswer = {
      kind: "result",
      text,
      ...(withheld === undefined ? {} : { withheld }),
      ...beside,
      ...(files.length === 0 ? {} : { files }),
      ...(brought.length === 0 ? {} : { texts: Paged.encode<unknown>(brought) }),
    };
    const bytes = DocumentSize.value(answer);
    if (bytes <= LIMITS.functionResultBytes) return answer;
    return {
      kind: "refused",
      refused: Limit.result(this.name, bytes),
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "limitExceeded",
    };
  }

  /** {@link Replaced}, {@link Results} */
  #refused(error: unknown): ReadAnswer {
    const disclosed = redacted(error);
    const message = disclosed.message;
    let embedded = builtData(error) !== undefined;
    let data = "data" in disclosed ? Read.#data(disclosed.data) : undefined;
    const bytes = data === undefined ? 0 : DocumentSize.value(data);
    if (bytes > LIMITS.functionResultBytes) {
      embedded = true;
      data = Read.#data({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: Limit.result(this.name, bytes),
      });
    }
    if (data === undefined) return { kind: "refused", refused: message };
    const fields = record(Value.parse(data));
    const code = fields?.code;
    if (!embedded || typeof code !== "string" || !Object.hasOwn(EMBEDDED_ERROR_CODES, code))
      return { kind: "refused", refused: message, data };
    return {
      kind: "refused",
      refused: typeof fields?.message === "string" ? fields.message : message,
      code,
      ...(typeof fields?.refusal === "string" ? { refusal: fields.refusal } : {}),
    };
  }

  static #data(this: void, data: unknown): string | undefined {
    try {
      return JSON.stringify(Value.json(data));
    } catch {
      return undefined;
    }
  }

  /** {@link Withheld} */
  static #withheld(this: void, error: unknown): ReadAnswer | undefined {
    const data = record(builtData(error));
    const code = data?.code;
    if (
      typeof code !== "string" ||
      !Object.hasOwn(EMBEDDED_ERROR_CODES, code) ||
      code === "EMBEDDED_PROTOCOL_MISMATCH"
    )
      return undefined;
    return {
      kind: "withheld",
      withheld: typeof data?.message === "string" ? data.message : "Server Error",
      code,
      ...(typeof data?.refusal === "string" ? { refusal: data.refusal } : {}),
    };
  }
}
