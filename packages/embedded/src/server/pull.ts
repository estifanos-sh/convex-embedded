import { ConvexError, v, type Infer } from "convex/values";
import {
  queryGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type RegisteredQuery,
} from "convex/server";

import {
  CURRENT_LINK_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  RELEASE,
  selectWireContractId,
} from "../contract/wire";
import { ReplicaWriter } from "../component/replicawriter";
import { tailsValidator } from "../component/sequenced/answers";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import { homeValidator, listedValidator } from "../component/listed";
import { memberValidator, statusAnswerValidator } from "../component/status";
import { errorMessage, hostedError } from "../lib/error";
import { Limit } from "../lib/limit";
import { type PullRequest, pullRequestValidator } from "../lib/envelopes";
import { Roots } from "./roots";
import type { Installation } from "./installation";
import { Principal } from "./principal";
import { Relays } from "./relays";
import { record } from "../lib/record";
import type { Said, Wire } from "../../../../docs/spec/sync/contracts.yaml";
import type { Envelope, Serves } from "../../../../docs/spec/sync/upgrade.yaml";
import type { Diverged } from "../../../../docs/spec/sync/drift.yaml";
import type { Homes, Members } from "../../../../docs/spec/sync/peers.yaml";
import type { Split } from "../../../../docs/spec/queries/pagination.yaml";
import type { Echo, Watch } from "../../../../docs/spec/sync/pages.yaml";
import type { Looked } from "../../../../docs/spec/fields/sealed.yaml";
import type { Owed, Spent } from "../../../../docs/spec/fields/log.yaml";
import type { Principal as PrincipalRule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type {
  Epoch,
  Refused,
  Identity as ResetIdentity,
} from "../../../../docs/spec/sync/reset.md";

/**
 * {@link Watch}, {@link Split}, {@link Diverged}, {@link Echo}, {@link Owed}, {@link Spent},
 * {@link Looked}, {@link Tail}, {@link Ahead}, {@link Members}, {@link Homes}, {@link Said},
 * {@link Envelope}
 */
/** {@link ResetIdentity}, {@link Epoch}, {@link PrincipalRule}, {@link Wire} */
export const pullReturnsValidator = () =>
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
      gone: v.optional(v.array(v.string())),
      through: v.optional(v.int64()),
      done: v.optional(v.boolean()),
      relays: v.array(v.string()),
    }),
    /** {@link Homes} */
    v.object({ homes: v.array(homeValidator()) }),
    /** {@link Owed} */
    v.object({
      owed: v.array(v.number()),
      wedged: v.optional(v.string()),
    }),
    /** {@link Tail} */
    v.object({ tails: tailsValidator() }),
    statusAnswerValidator(),
    memberValidator(),
  );

export class Pull {
  readonly query: RegisteredQuery<
    "public",
    { request: PullRequest },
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
  static #whole(this: void, error: unknown): boolean {
    return (
      Limit.named(errorMessage(error)) !== undefined ||
      (error instanceof ConvexError && record(error.data)?.code === EMBEDDED_PROTOCOL_MISMATCH)
    );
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
      try {
        const seated = await ctx.runQuery(component.keyrings.find, {
          principal: principal.name,
          name: { table, row: lineage ?? rowId },
        });
        return lineage === undefined || seated.length === 0 ? null : lineage;
      } catch (error) {
        if (Pull.#whole(error)) throw error;
        return null;
      }
    };
    return {
      looked: await Promise.all(
        rows.map(async ({ table, rowId }) => {
          try {
            return await looked(table, rowId);
          } catch (error) {
            if (Pull.#whole(error)) throw error;
            return { refused: errorMessage(error) };
          }
        }),
      ),
    };
  }

  /** {@link Refused} */
  private async read(
    ctx: GenericQueryCtx<GenericDataModel>,
    args: PullRequest,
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
      const { standing, epoch, diverged } = await ctx.runQuery(
        component.contracts.identity,
        answered === undefined
          ? {}
          : {
              answered: {
                writer: answered.writer,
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
      // docs/spec/sync/peers.yaml, Members
      const room =
        LIMITS.functionResultBytes -
        DocumentSize.value({ principal, directory: [], gone: [], through: 0n, done: true, relays });
      const { rows, gone, through, done } = await ctx.runQuery(component.directory.read, {
        principal,
        room,
        ...(args.after === undefined ? {} : { after: args.after }),
      });
      return { principal, directory: rows, gone, through, done, relays };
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
    if (args.kind === "owed") return { owed: [] };
    if (args.kind === "tail") return { tails: [] };
    if (args.kind === "lookup") return await this.lookup(ctx, args.rows);
    if (args.kind === "status") {
      if (ReplicaWriter.decode(args.writer) === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a status read names no replica's writer");
      const identity = (await Principal.open(ctx))?.key;
      return await ctx.runQuery(component.chunks.status, {
        ...(identity === undefined ? {} : { identity }),
        writer: args.writer,
        field: args.field,
        ...(args.record === undefined ? {} : { record: args.record }),
      });
    }
    const identity = (await Principal.open(ctx))?.key;
    return await ctx.runQuery(component.chunks.member, {
      ...(identity === undefined ? {} : { identity }),
      writer: args.member,
    });
  }
}
