import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import {
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  wireContractId,
  selectWireContractId,
} from "../contract/wire";
import { ReplicaWriter } from "../component/replicawriter";
import { digest, versionValidator } from "../component/chunked/version";
import { Lineage } from "../component/sequenced/lineage";
import { homeValidator, listedValidator } from "../component/listed";
import type { Follow } from "../../../../docs/spec/fields/log.yaml";
import { statusAnswerValidator } from "../component/status";
import { Hex } from "../lib/digest";
import { hostedError } from "../lib/error";
import {
  contractValidator,
  followedValidator,
  startedValidator,
  unstartedValidator,
} from "./batch";
import { entryOf, valueOf } from "./settles";
import { HeldKind } from "./held";
import type { Installation } from "./installation";
import {
  Page,
  openValidator,
  readValidator,
  rerunValidator,
  rowsAnsweredValidator,
  rowsRequestValidator,
} from "./page";
import { Principal } from "./principal";
import { Relays } from "./relays";
import type { Said } from "../../../../docs/spec/sync/contracts.yaml";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";
import type { Homes, Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Echo, Watch } from "../../../../docs/spec/sync/pages.yaml";
import type { Collected, Hold, Owed, Spent, Wedged } from "../../../../docs/spec/fields/log.yaml";
import type { Principal as PrincipalRule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type {
  Denied,
  Epoch,
  Refused,
  Identity as ResetIdentity,
} from "../../../../docs/spec/sync/reset.md";

/**
 * {@link Watch}, {@link Split}, {@link Diverged}, {@link Echo}, {@link Owed}, {@link Spent},
 * {@link Members}, {@link Homes}, {@link Said}
 */
const pullRequestValidator = () =>
  v.union(
    v.object({
      kind: v.literal("identity"),
      contractIds: v.array(v.string()),
      /** The store's writer and the newest counter whose answer it holds, absent while it holds
       * none ({@link Diverged}), and
       * each writer a fresh writer at an open retired whose records a field holds yet
       * ({@link Denied}). */
      answered: v.optional(
        v.object({
          writer: v.bytes(),
          through: v.optional(v.number()),
          retired: v.optional(v.array(v.bytes())),
        }),
      ),
    }),
    /** {@link Said} */
    v.object({ kind: v.literal("contract"), contract: contractValidator() }),
    v.object({
      kind: v.literal("resolve"),
      rows: v.array(v.object({ table: v.string(), lineage: v.string() })),
    }),
    /** {@link Owed}: `row`, a `held` record's row and the bound its settle passes
     * ({@link Hold}). */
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
    rowsRequestValidator(),
    openValidator(),
    rerunValidator(),
    v.object({
      kind: v.literal("follow"),
      table: v.string(),
      rowId: v.string(),
      writer: v.string(),
      fields: v.array(
        v.object({
          name: v.string(),
          field: v.string(),
          version: v.optional(versionValidator()),
          cap: v.optional(v.string()),
          upTo: v.optional(v.int64()),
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
    /** {@link Homes}: the audience's keyring root and the co-members' device keys its logs name. */
    v.object({ kind: v.literal("homes"), root: v.string(), keys: v.array(v.string()) }),
  );

/**
 * What `embedded:pull` answers; an identity read answers `reset` ({@link ResetIdentity}), the
 * state's epoch ({@link Epoch}), the asking writer's writes a reset denied ({@link Denied}), and the user the identity's Convex Auth session belongs to
 * ({@link PrincipalRule}).
 */
const pullReturnsValidator = () =>
  v.union(
    v.object({
      identity: v.any(),
      identityKey: v.string().optional(),
      userId: v.string().optional(),
      contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
      /**
       * The component's state is another contract's, or being reset to this one, or holds no secret
       * yet, `stalled` once the reset's slice ended without scheduling the next.
       */
      reset: v.optional(v.union(v.literal(true), v.literal("stalled"))),
      /**
       * The component state's epoch, `first` while no reset began one; `null` before its first stamp
       * and while a reset runs.
       */
      epoch: v.union(v.object({ id: v.string(), first: v.boolean() }), v.null()),
      /**
       * The asking writers' answered records resets cleared untold, by writer (hex), field and
       * counter, each with its code ({@link Denied}); absent for none.
       */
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
    v.null(),
    v.object({ named: v.array(v.union(v.string(), v.null())) }),
    /** {@link Members}: the caller's principal, signed out none, and its devices' rows alone. */
    v.object({
      principal: v.union(v.string(), v.null()),
      directory: v.array(listedValidator()),
      relays: v.array(v.string()),
    }),
    /** {@link Homes}: the asked keys' home relays, of the listed devices the audience seats. */
    v.object({ homes: v.array(homeValidator()) }),
    /** {@link Owed}: `row`, where a `held` record's row no longer waits: its settle passed the
     * bound, the row is gone, or its control records a failure ({@link Hold}). */
    v.object({
      owed: v.array(v.number()),
      wedged: v.optional(v.string()),
      row: v.optional(v.union(v.literal("through"), v.literal("gone"), v.literal("wedged"))),
    }),
    v.object({ unlogged: v.array(v.number()) }),
    rowsAnsweredValidator(),
    readValidator(),
    v.object({
      follow: v.array(v.union(unstartedValidator(), startedValidator(), followedValidator())),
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
      /** The push through which the writer's admission is decided and the least clock its next
       * record may mint from, both absent where the deployment admitted none of its pushes. */
      ready: v.optional(v.number()),
      clock: v.optional(v.number()),
      /** The deployment sealed the writer, admitting nothing more of it. */
      sealed: v.optional(v.literal(true)),
    }),
  );

export class Pull {
  readonly query: RegisteredQuery<
    "public",
    { request: Infer<ReturnType<typeof pullRequestValidator>> },
    Infer<ReturnType<typeof pullReturnsValidator>>
  >;

  readonly #page: Page;

  constructor(private readonly installation: Installation) {
    this.#page = new Page(installation);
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
      // A device answers `ctx.meta.getDeploymentMetadata()` with what its deployment answers here.
      const { name, region, class: deploymentClass } = await ctx.meta.getDeploymentMetadata();
      const standing = await ctx.runQuery(component.contracts.read, {});
      // Named only once no reset runs: a reset's begin would otherwise move the answer a device
      // waits on and send it to begin the reset again.
      const epoch =
        standing === "current" ? await ctx.runQuery(component.contracts.epoch, {}) : null;
      const denied =
        epoch === null || args.answered === undefined
          ? []
          : await ctx.runQuery(component.contracts.denied, {
              writers: [args.answered.writer, ...(args.answered.retired ?? [])].map((writer) =>
                Hex.encode(writer),
              ),
            });
      const through = args.answered?.through;
      const diverged =
        standing === "current" &&
        args.answered !== undefined &&
        through !== undefined &&
        (await ctx.runQuery(component.receipts.below, {
          writer: args.answered.writer,
          through,
        }));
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
      // The keyrings name an account by its user, or its token's identifier, as
      // `_embedded/keyrings` names its caller: never by the partition's key.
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
    if (args.kind === "contract") {
      wireContractId(args.contract);
      return null;
    }
    if (args.kind === "rows") return await this.#page.rows(ctx, args);
    if (args.kind === "open" || args.kind === "rerun") return await this.#page.read(ctx, args);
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
    if (args.kind === "follow") return await this.follow(ctx, args);
    if (args.kind === "status") {
      if (ReplicaWriter.decode(args.writer) === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a status read names no replica's writer");
      return await ctx.runQuery(component.chunks.status, {
        writer: args.writer,
        field: args.field,
        ...(args.record === undefined ? {} : { record: args.record }),
      });
    }
    if (args.kind === "markers") {
      const { markers, ...admitted } = await ctx.runQuery(component.chunks.markers, {
        writer: args.writer,
      });
      return {
        markers: markers.map(({ _id, field, flipped }) => ({ id: _id, field, flipped })),
        ...admitted,
      };
    }
    return { named: await ctx.runQuery(component.fields.named, { rows: args.rows }) };
  }

  /** {@link Follow} */
  private async follow(
    ctx: GenericQueryCtx<GenericDataModel>,
    args: Extract<Infer<ReturnType<typeof pullRequestValidator>>, { kind: "follow" }>,
  ): Promise<Infer<ReturnType<typeof pullReturnsValidator>>> {
    const { table, rowId } = args;
    const identity = (await Principal.open(ctx))?.key;
    const id = ctx.db.normalizeId(table, rowId);
    const row = id === null ? null : await ctx.db.get(table, id);
    const fields = args.fields.map(({ name, field, version, cap, upTo }) => {
      const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(name));
      if (kind === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${table}.${name} is not held as chunks`);
      if (Lineage.ref(table, rowId, name) !== field)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field ${field} is not ${table}.${name}`);
      const entry = entryOf(row, name);
      return {
        field,
        ...(upTo === undefined ? {} : { upTo }),
        ...(cap === undefined ? {} : { cap }),
        kind,
        value: valueOf(row, name, kind),
        ...(entry === undefined ? {} : { entry }),
        ...(version === undefined ? {} : { version }),
      };
    });
    const answers = await ctx.runQuery(this.installation.component.chunks.follow, {
      ...(identity === undefined ? {} : { identity }),
      writer: args.writer,
      fields,
    });
    return {
      follow: answers.map((answer, at) => {
        const asked = fields[at];
        const version = {
          ...(asked?.entry === undefined ? {} : { version: asked.entry }),
          digest: digest(asked?.value),
        };
        if (answer.kind === "unstarted") return { kind: "unstarted" as const, row: version };
        if (answer.kind === "followed")
          return {
            kind: "followed" as const,
            control: answer.control,
            seed: answer.seed,
            ...(answer.seeded === undefined ? {} : { seeded: answer.seeded }),
            row: answer.row,
            ...(answer.own === undefined ? {} : { own: answer.own }),
            status: answer.status,
            folds: answer.folds,
          };
        return {
          kind: "started" as const,
          control: answer.control,
          seed: answer.seed,
          ...(answer.seeded === undefined ? {} : { seeded: answer.seeded }),
          row: answer.row,
          router: answer.router,
          ...(answer.directory === undefined ? {} : { directory: answer.directory }),
          nested: answer.nested,
          chunks: answer.chunks,
          maps: answer.maps,
          ...(answer.own === undefined ? {} : { own: answer.own }),
          status: answer.status,
          ...(answer.raw === undefined ? {} : { raw: answer.raw }),
        };
      }),
    };
  }

  /** {@link Owed}, {@link Hold}: a row the application no longer holds is gone, its
   * documents collected or about to be ({@link Collected}). */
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
