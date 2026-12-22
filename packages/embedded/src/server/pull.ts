import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
  type FunctionArgs,
} from "convex/server";

import {
  CURRENT_LINK_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  RELEASE,
  selectWireContractId,
} from "../contract/wire";
import { ReplicaWriter } from "../component/replicawriter";
import { digest, versionValidator } from "../component/chunked/version";
import { Lineage } from "../component/sequenced/lineage";
import { cursorValidator, tailsValidator } from "../component/sequenced/answers";
import { LOG_FIELD } from "../component/sequenced/log";
import { LIMITS } from "../lib/limits";
import type { CapabilityRefused, Tail } from "../../../../docs/spec/fields/feeds.yaml";
import { homeValidator, listedValidator } from "../component/listed";
import type { Follow } from "../../../../docs/spec/fields/log.yaml";
import { statusAnswerValidator } from "../component/status";
import { errorMessage, hostedError } from "../lib/error";
import { Limit, type Usage } from "../lib/limit";
import { Meter, readValidator as costValidator } from "../component/meter";
import {
  followedValidator,
  refusedFollowValidator,
  renewedFollowValidator,
  startedValidator,
  unstartedValidator,
} from "./batch";
import { entryOf, valueOf } from "./settles";
import { HeldKind } from "./held";
import { Roots } from "./roots";
import type { Installation } from "./installation";
import { Principal } from "./principal";
import { Relays } from "./relays";
import type { Said } from "../../../../docs/spec/sync/contracts.yaml";
import type { Envelope, Serves } from "../../../../docs/spec/sync/upgrade.yaml";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";
import type { Homes, Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Echo, Watch } from "../../../../docs/spec/sync/pages.yaml";
import type { Looked } from "../../../../docs/spec/fields/sealed.yaml";
import type { Named } from "../../../../docs/spec/storage/outbox.md";
import type {
  Collected,
  Hold,
  Owed,
  Spent,
  Unlanded,
  Wedged,
} from "../../../../docs/spec/fields/log.yaml";
import type { Principal as PrincipalRule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type {
  Denied,
  Epoch,
  Refused,
  Identity as ResetIdentity,
} from "../../../../docs/spec/sync/reset.md";

/**
 * {@link Watch}, {@link Split}, {@link Diverged}, {@link Echo}, {@link Owed}, {@link Spent},
 * {@link Members}, {@link Homes}, {@link Said}, {@link Envelope}, {@link Named}
 */
const pullRequestValidator = () =>
  v.union(
    v.object({
      kind: v.literal("identity"),
      contractIds: v.array(v.string()),
      /** {@link Diverged}, {@link Denied} */
      answered: v.optional(
        v.object({
          writer: v.bytes(),
          through: v.optional(v.number()),
          retired: v.optional(v.array(v.bytes())),
        }),
      ),
    }),
    v.object({ kind: v.literal("contract") }),
    /** {@link Looked} */
    v.object({
      kind: v.literal("lookup"),
      rows: v.array(v.object({ table: v.string(), rowId: v.string() })),
    }),
    /** {@link Owed}, {@link Hold} */
    v.object({
      kind: v.literal("owed"),
      rows: v.array(v.object({ field: v.string(), replica: v.string(), counter: v.number() })),
      row: v.optional(
        v.object({ table: v.string(), rowId: v.string(), ts: v.int64(), seq: v.number() }),
      ),
    }),
    v.object({
      kind: v.literal("unlogged"),
      rows: v.array(v.object({ field: v.string(), writer: v.string(), counter: v.number() })),
    }),
    /** {@link Follow} */
    v.object({
      kind: v.literal("follow"),
      writer: v.string(),
      cost: v.optional(costValidator()),
      rows: v.array(
        v.object({
          table: v.string(),
          rowId: v.string(),
          fields: v.array(
            v.object({
              name: v.string(),
              field: v.string(),
              version: v.optional(versionValidator()),
              cap: v.optional(v.string()),
              upTo: v.optional(v.int64()),
              seed: v.optional(v.string()),
              /** docs/spec/sync/peers.yaml, Placed */
              members: v.optional(v.array(v.string())),
            }),
          ),
        }),
      ),
    }),
    /** {@link Tail} */
    v.object({
      kind: v.literal("tail"),
      follows: v.array(
        v.object({
          table: v.string(),
          rowId: v.string(),
          name: v.string(),
          field: v.string(),
          cap: v.optional(v.string()),
          upTo: v.optional(v.int64()),
          cursor: v.union(cursorValidator(), v.null()),
          own: v.optional(v.string()),
          bound: v.optional(v.int64()),
        }),
      ),
    }),
    v.object({
      kind: v.literal("status"),
      writer: v.string(),
      field: v.string(),
      record: v.optional(v.number()),
    }),
    v.object({
      kind: v.literal("markers"),
      writer: v.string(),
    }),
    /** {@link Members} */
    v.object({ kind: v.literal("directory") }),
    /** {@link Homes} */
    v.object({ kind: v.literal("homes"), root: v.string(), keys: v.array(v.string()) }),
    /** {@link Named} */
    v.object({ kind: v.literal("admitted"), replicas: v.array(v.string()) }),
  );

/** {@link ResetIdentity}, {@link Epoch}, {@link Denied}, {@link PrincipalRule} */
const pullReturnsValidator = () =>
  v.union(
    v.object({
      identity: v.any(),
      identityKey: v.string().optional(),
      userId: v.string().optional(),
      contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
      /** {@link ResetIdentity} */
      reset: v.optional(v.union(v.literal(true), v.literal("stalled"))),
      /** {@link Epoch} */
      epoch: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
      /** {@link Denied} */
      denied: v.optional(
        v.array(
          v.object({
            writer: v.string(),
            field: v.string(),
            counter: v.number(),
            code: v.string(),
          }),
        ),
      ),
      diverged: v.optional(v.literal(true)),
      deployment: v.object({
        name: v.string(),
        region: v.union(v.string(), v.null()),
        class: v.string(),
      }),
    }),
    v.object({ contracts: v.record(v.string(), v.string()), release: v.string() }),
    /** {@link Looked} */
    v.object({
      looked: v.array(v.union(v.string(), v.null(), v.object({ refused: v.string() }))),
    }),
    /** {@link Members} */
    v.object({
      principal: v.union(v.string(), v.null()),
      directory: v.array(listedValidator()),
      relays: v.array(v.string()),
    }),
    /** {@link Homes} */
    v.object({ homes: v.array(homeValidator()) }),
    /** {@link Owed}, {@link Hold} */
    v.object({
      owed: v.array(v.number()),
      wedged: v.optional(v.string()),
      row: v.optional(v.union(v.literal("through"), v.literal("gone"), v.literal("wedged"))),
    }),
    v.object({ unlogged: v.array(v.number()) }),
    /** {@link Named} */
    v.object({
      admitted: v.array(
        v.union(
          v.null(),
          v.object({ key: v.union(v.null(), v.string()) }),
          v.object({ other: v.literal(true) }),
        ),
      ),
    }),
    /** {@link Tail} */
    v.object({ tails: tailsValidator() }),
    v.object({
      cost: costValidator(),
      follow: v.array(
        v.union(
          v.null(),
          v.array(
            v.union(
              unstartedValidator(),
              startedValidator(),
              followedValidator(),
              refusedFollowValidator(),
              renewedFollowValidator(),
            ),
          ),
        ),
      ),
    }),
    statusAnswerValidator(),
    v.object({
      markers: v.array(
        v.object({
          id: v.string(),
          field: v.string(),
          flipped: v.array(v.object({ counter: v.number(), code: v.string() })),
        }),
      ),
      ready: v.optional(v.number()),
      clock: v.optional(v.number()),
      sealed: v.optional(v.literal(true)),
    }),
  );

export class Pull {
  readonly query: RegisteredQuery<
    "public",
    { request: Infer<ReturnType<typeof pullRequestValidator>> },
    Infer<ReturnType<typeof pullReturnsValidator>>
  >;

  constructor(private readonly installation: Installation) {
    this.query = queryGeneric({
      get args() {
        return { request: pullRequestValidator() };
      },
      get returns() {
        return pullReturnsValidator();
      },
      handler: async (ctx, { request }) => await this.read(ctx, request),
    });
  }

  /** {@link Looked} */
  private async lookup(
    ctx: GenericQueryCtx<GenericDataModel>,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<{ looked: (string | null | { refused: string })[] }> {
    const principal = await Principal.open(ctx);
    if (principal === undefined) return { looked: rows.map(() => null) };
    const { component } = this.installation;
    const roots = new Roots(ctx.db);
    const looked = async (table: string, rowId: string): Promise<string | null> => {
      const lineage = await roots.lineage(table, rowId);
      if (lineage === undefined) return null;
      try {
        const seated = await ctx.runQuery(component.keyrings.find, {
          principal: principal.name,
          name: { table, row: lineage },
        });
        return seated.length === 0 ? null : lineage;
      } catch (error) {
        if (Limit.named(errorMessage(error)) !== undefined) throw error;
        return null;
      }
    };
    return {
      looked: await Promise.all(
        rows.map(async ({ table, rowId }) => {
          try {
            return await looked(table, rowId);
          } catch (error) {
            const words = errorMessage(error);
            if (Limit.named(words) !== undefined) throw error;
            return { refused: words };
          }
        }),
      ),
    };
  }

  /** {@link Refused} */
  private async read(
    ctx: GenericQueryCtx<GenericDataModel>,
    args: Infer<ReturnType<typeof pullRequestValidator>>,
  ): Promise<Infer<ReturnType<typeof pullReturnsValidator>>> {
    const { component } = this.installation;
    if (args.kind === "identity") {
      const contractId = selectWireContractId(args.contractIds);
      if (contractId === undefined) {
        throw new ConvexError({
          code: EMBEDDED_PROTOCOL_MISMATCH,
          expected: [CURRENT_WIRE_CONTRACT_ID],
          message: "Embedded identity request has no supported wire contract.",
          received: args.contractIds,
        });
      }
      const principal = await Principal.open(ctx);
      const { name, region, class: deploymentClass } = await ctx.meta.getDeploymentMetadata();
      const { answered } = args;
      /** {@link Epoch} */
      const { standing, epoch, denied, diverged } = await ctx.runQuery(
        component.contracts.identity,
        answered === undefined
          ? {}
          : {
              answered: {
                writers: [answered.writer, ...(answered.retired ?? [])],
                ...(answered.through === undefined ? {} : { through: answered.through }),
              },
            },
      );
      return {
        identity: principal?.identity ?? null,
        ...(principal === undefined ? {} : { identityKey: principal.key }),
        ...(principal?.user === undefined ? {} : { userId: principal.user }),
        contractId,
        ...(standing === "current" ? {} : { reset: standing === "stalled" ? "stalled" : true }),
        epoch,
        ...(denied.length === 0 ? {} : { denied }),
        ...(diverged ? { diverged } : {}),
        deployment: { name, region, class: deploymentClass },
      };
    }
    if (args.kind === "directory") {
      const principal = (await Principal.open(ctx))?.key;
      const relays = Relays.decode(process.env.CONVEX_EMBEDDED_RELAYS);
      if (relays === undefined)
        throw hostedError(
          "EMBEDDED_DEFINITION",
          "CONVEX_EMBEDDED_RELAYS lists a relay that is no http or https URL.",
        );
      if (principal === undefined) return { principal: null, directory: [], relays };
      return {
        principal,
        directory: await ctx.runQuery(component.directory.read, { principal }),
        relays,
      };
    }
    if (args.kind === "homes") {
      /** {@link PrincipalRule} */
      const caller = await Principal.open(ctx);
      if (caller === undefined) return { homes: [] };
      const principal = caller.user ?? caller.identity.tokenIdentifier;
      return {
        homes: await ctx.runQuery(component.directory.homes, {
          principal,
          root: args.root,
          keys: args.keys,
        }),
      };
    }
    /** {@link Serves} */
    if (args.kind === "contract")
      return {
        contracts: { wire: CURRENT_WIRE_CONTRACT_ID, link: CURRENT_LINK_CONTRACT_ID },
        release: RELEASE,
      };
    if (args.kind === "owed") {
      const owed = await this.owed(ctx, args.rows);
      const row = args.row === undefined ? null : await this.#passed(ctx, args.row);
      return row === null ? owed : { ...owed, row };
    }
    if (args.kind === "unlogged") {
      const identity = (await Principal.open(ctx))?.key;
      return {
        unlogged: await ctx.runQuery(component.fields.unlogged, {
          ...(identity === undefined ? {} : { identity }),
          rows: args.rows,
        }),
      };
    }
    /** {@link Named} */
    if (args.kind === "admitted") {
      const identity = (await Principal.open(ctx))?.key;
      return {
        admitted: await ctx.runQuery(component.replicas.admitted, {
          ...(identity === undefined ? {} : { identity }),
          replicas: args.replicas,
        }),
      };
    }
    if (args.kind === "follow") return await this.follow(ctx, args);
    if (args.kind === "tail") return await this.tail(ctx, args.follows);
    if (args.kind === "lookup") return await this.lookup(ctx, args.rows);
    if (args.kind === "status") {
      if (ReplicaWriter.decode(args.writer) === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a status read names no replica's writer");
      return await ctx.runQuery(component.chunks.status, {
        writer: args.writer,
        field: args.field,
        ...(args.record === undefined ? {} : { record: args.record }),
      });
    }
    const { markers, ...admitted } = await ctx.runQuery(component.chunks.markers, {
      writer: args.writer,
    });
    return {
      markers: markers.map(({ _id, field, flipped }) => ({ id: _id, field, flipped })),
      ...admitted,
    };
  }

  /** {@link Tail}, {@link CapabilityRefused} */
  private async tail(
    ctx: GenericQueryCtx<GenericDataModel>,
    follows: Extract<Infer<ReturnType<typeof pullRequestValidator>>, { kind: "tail" }>["follows"],
  ): Promise<Infer<ReturnType<typeof pullReturnsValidator>>> {
    const identity = (await Principal.open(ctx))?.key;
    const named = new Set<string>();
    const fields = [];
    for (const { table, rowId, name, field, ...entry } of follows) {
      if (Lineage.ref(table, rowId, name) !== field)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field ${field} is not ${table}.${name}`);
      if (named.has(field)) continue;
      named.add(field);
      fields.push({ owner: { table, rowId, name }, field, ...entry });
    }
    const left = await new Meter(ctx).residual(
      Meter.plus(Meter.CALL, {
        documentsRead: LOG_FIELD.documents,
        databaseQueries: LOG_FIELD.ranges,
      }),
    );
    const room = {
      bytes: left.bytesRead - LIMITS.documentBytes,
      documents: left.documentsRead,
      ranges: left.databaseQueries,
    };
    return {
      tails: await ctx.runQuery(this.installation.component.fields.tails, {
        ...(identity === undefined ? {} : { identity }),
        fields,
        room,
      }),
    };
  }

  /** {@link Follow}, {@link Unlanded} */
  private async follow(
    ctx: GenericQueryCtx<GenericDataModel>,
    args: Extract<Infer<ReturnType<typeof pullRequestValidator>>, { kind: "follow" }>,
  ): Promise<Infer<ReturnType<typeof pullReturnsValidator>>> {
    const identity = (await Principal.open(ctx))?.key;
    const meter = new Meter(ctx);
    const reference = this.installation.component.chunks.follow;
    const load = this.installation.loads.of(reference);
    const asked: {
      spent: Partial<Usage>;
      owner: { table: string; rowId: string };
      fields: {
        seed: string | undefined;
        field: FunctionArgs<typeof reference>["rows"][number]["fields"][number];
      }[];
    }[] = [];
    let read: Partial<Usage> = {};
    for (const { table, rowId, fields } of args.rows) {
      const metrics = await meter.metrics();
      const row = Meter.max(args.cost ?? {}, Meter.times(read, 2));
      if (
        asked.length > 0 &&
        Meter.short(metrics, Meter.plus(load, Meter.times(row, asked.length + 1))) !== undefined
      )
        break;
      const id = ctx.db.normalizeId(table, rowId);
      const doc = id === null ? null : await ctx.db.get(table, id);
      const spent = Meter.most({}, Meter.usage(metrics), await meter.used());
      read = Meter.max(read, spent);
      asked.push({
        spent,
        owner: { table, rowId },
        fields: fields.map(({ name, field, version, cap, upTo, seed, members }) => {
          const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(name));
          if (kind === undefined)
            throw hostedError(
              "EMBEDDED_INVALID_ARGUMENT",
              `${table}.${name} is not held as chunks`,
            );
          if (Lineage.ref(table, rowId, name) !== field)
            throw hostedError(
              "EMBEDDED_INVALID_ARGUMENT",
              `field ${field} is not ${table}.${name}`,
            );
          const entry = entryOf(doc, name);
          return {
            seed,
            field: {
              field,
              name,
              ...(upTo === undefined ? {} : { upTo }),
              ...(cap === undefined ? {} : { cap }),
              kind,
              value: valueOf(doc, name, kind),
              ...(entry === undefined ? {} : { entry }),
              ...(version === undefined ? {} : { version }),
              ...(members === undefined ? {} : { members }),
            },
          };
        }),
      });
    }
    const answered = await ctx.runQuery(reference, {
      ...(identity === undefined ? {} : { identity }),
      writer: args.writer,
      rows: asked.map(({ owner, fields }) => ({ owner, fields: fields.map(({ field }) => field) })),
    });
    let costliest: Partial<Usage> = {};
    const follow = answered.rows.map((answers, at) => {
      const row = asked[at];
      costliest = Meter.max(costliest, Meter.plus(row?.spent ?? {}, answered.costliest));
      return answers.map((answer, index) => {
        const held = row?.fields[index]?.field;
        const seed = row?.fields[index]?.seed;
        const version = {
          ...(held?.entry === undefined ? {} : { version: held.entry }),
          digest: digest(held?.value),
        };
        if (answer.kind === "unstarted")
          return {
            kind: "unstarted" as const,
            row: version,
            ...(seed === undefined || seed === version.digest ? {} : { value: held?.value }),
          };
        if (answer.kind !== "started") return answer;
        const { adopted: _, ...started } = answer;
        return started;
      });
    });
    return {
      follow: [...follow, ...args.rows.slice(follow.length).map(() => null)],
      cost: {
        databaseQueries: costliest.databaseQueries ?? 0,
        documentsRead: costliest.documentsRead ?? 0,
        bytesRead: costliest.bytesRead ?? 0,
      },
    };
  }

  /** {@link Owed}, {@link Hold}, {@link Collected} */
  async #passed(
    ctx: GenericQueryCtx<GenericDataModel>,
    { table, rowId, ts, seq }: { table: string; rowId: string; ts: bigint; seq: number },
  ): Promise<"through" | "gone" | "wedged" | null> {
    const id = ctx.db.normalizeId(table, rowId);
    if (id === null || (await ctx.db.get(table, id)) === null) return "gone";
    return await ctx.runQuery(this.installation.component.chunks.passed, {
      table,
      rowId,
      ts,
      seq,
    });
  }

  /** {@link Owed}, {@link Wedged} */
  private async owed(
    ctx: GenericQueryCtx<GenericDataModel>,
    rows: { field: string; replica: string; counter: number }[],
  ): Promise<{ owed: number[]; wedged?: string }> {
    const identity = (await Principal.open(ctx))?.key;
    const answer = await ctx.runQuery(this.installation.component.fields.owed, {
      ...(identity === undefined ? {} : { identity }),
      rows,
    });
    const controls = new Map(answer.controls.map((control) => [control.field, control]));
    const owed = answer.owed.filter((at) => {
      const control = controls.get(rows[at]?.field ?? "");
      return (
        control === undefined ||
        this.installation.kinds.get(control.table)?.has(control.name) === true
      );
    });
    const first = owed[0] === undefined ? undefined : controls.get(rows[owed[0]]?.field ?? "");
    return first?.failure === undefined ? { owed } : { owed, wedged: first.failure };
  }
}
