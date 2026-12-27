import { ConvexError, v } from "convex/values";
import { queryGeneric, type GenericDataModel, type GenericQueryCtx } from "convex/server";

import {
  CURRENT_LINK_CONTRACT_ID,
  CURRENT_WIRE_CONTRACT_ID,
  EMBEDDED_PROTOCOL_MISMATCH,
  RELEASE,
  selectWireContractId,
} from "../contract/wire";
import { ReplicaWriter } from "../component/replicawriter";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { homeValidator, listedValidator } from "../component/listed";
import { memberValidator, statusAnswerValidator } from "../component/status";
import { errorMessage, hostedError } from "../lib/error";
import { Limit } from "../lib/limit";
import { type PullRequest, pullRequestValidator } from "../lib/envelopes";
import { Roots } from "./roots";
import type { EmbeddedComponent } from "./define";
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
import type { Spent } from "../../../../docs/spec/fields/log.yaml";
import type { Principal as PrincipalRule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type {
  Epoch,
  Refused,
  Identity as ResetIdentity,
} from "../../../../docs/spec/sync/reset.md";

const [identity, contract, lookup, status, markers, directory, homes] =
  pullRequestValidator().members;

/**
 * {@link Watch}, {@link Split}, {@link Diverged}, {@link Echo}, {@link Spent},
 * {@link Looked}, {@link Ahead}, {@link Members}, {@link Homes}, {@link Said},
 * {@link Envelope}
 */
export class Pull {
  constructor(private readonly component: EmbeddedComponent) {}

  /** {@link ResetIdentity}, {@link Epoch}, {@link PrincipalRule}, {@link Wire}, {@link Refused} */
  readonly identity = queryGeneric({
    get args() {
      return identity.fields;
    },
    get returns() {
      return v.object({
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
      });
    },
    handler: async (ctx, { contractIds, answered }) => {
      const contractId = selectWireContractId(contractIds);
      if (contractId === undefined) {
        throw new ConvexError({
          code: EMBEDDED_PROTOCOL_MISMATCH,
          expected: [CURRENT_WIRE_CONTRACT_ID],
          message: "Embedded identity request has no supported wire contract.",
          received: contractIds,
        });
      }
      const principal = await Principal.open(ctx);
      const { name, region, class: deploymentClass } = await ctx.meta.getDeploymentMetadata();
      /** {@link Epoch} */
      const { standing, epoch, diverged } = await ctx.runQuery(
        this.component.contracts.identity,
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
        ...(standing === "current"
          ? {}
          : { reset: standing === "stalled" ? ("stalled" as const) : (true as const) }),
        epoch,
        ...(diverged ? { diverged } : {}),
        deployment: { name, region, class: deploymentClass },
      };
    },
  });

  /** {@link Serves} */
  readonly contract = queryGeneric({
    get args() {
      return contract.fields;
    },
    get returns() {
      return v.object({ contracts: v.record(v.string(), v.string()), release: v.string() });
    },
    handler: () => ({
      contracts: { wire: CURRENT_WIRE_CONTRACT_ID, link: CURRENT_LINK_CONTRACT_ID },
      release: RELEASE,
    }),
  });

  /** {@link Looked} */
  readonly lookup = queryGeneric({
    get args() {
      return lookup.fields;
    },
    get returns() {
      return v.object({
        looked: v.array(v.union(v.string(), v.null(), v.object({ refused: v.string() }))),
      });
    },
    handler: async (ctx, { rows }) => await this.#looked(ctx, rows),
  });

  readonly status = queryGeneric({
    get args() {
      return status.fields;
    },
    get returns() {
      return statusAnswerValidator();
    },
    handler: async (ctx, args) => {
      if (ReplicaWriter.decode(args.writer) === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a status read names no replica's writer");
      const identity = (await Principal.open(ctx))?.key;
      return await ctx.runQuery(this.component.chunks.status, {
        ...(identity === undefined ? {} : { identity }),
        writer: args.writer,
        field: args.field,
        ...(args.record === undefined ? {} : { record: args.record }),
      });
    },
  });

  readonly markers = queryGeneric({
    get args() {
      return markers.fields;
    },
    get returns() {
      return memberValidator();
    },
    handler: async (ctx, { member }) => {
      const identity = (await Principal.open(ctx))?.key;
      return await ctx.runQuery(this.component.chunks.member, {
        ...(identity === undefined ? {} : { identity }),
        writer: member,
      });
    },
  });

  /** {@link Members} */
  readonly directory = queryGeneric({
    get args() {
      return directory.fields;
    },
    get returns() {
      return v.object({
        principal: v.union(v.string(), v.null()),
        directory: v.array(listedValidator()),
        gone: v.optional(v.array(v.string())),
        through: v.optional(v.int64()),
        done: v.optional(v.boolean()),
        relays: v.array(v.string()),
      });
    },
    handler: async (ctx, { after }) => {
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
      const { rows, gone, through, done } = await ctx.runQuery(this.component.directory.read, {
        principal,
        room,
        ...(after === undefined ? {} : { after }),
      });
      return { principal, directory: rows, gone, through, done, relays };
    },
  });

  /** {@link Homes} */
  readonly homes = queryGeneric({
    get args() {
      return homes.fields;
    },
    get returns() {
      return v.object({ homes: v.array(homeValidator()) });
    },
    handler: async (ctx, { root, keys }) => {
      /** {@link PrincipalRule} */
      const caller = await Principal.open(ctx);
      if (caller === undefined) return { homes: [] };
      const principal = caller.user ?? caller.identity.tokenIdentifier;
      return {
        homes: await ctx.runQuery(this.component.directory.homes, { principal, root, keys }),
      };
    },
  });

  /** {@link Looked} */
  static #whole(this: void, error: unknown): boolean {
    return (
      Limit.named(errorMessage(error)) !== undefined ||
      (error instanceof ConvexError && record(error.data)?.code === EMBEDDED_PROTOCOL_MISMATCH)
    );
  }

  /** {@link Looked} */
  async #looked(
    ctx: GenericQueryCtx<GenericDataModel>,
    rows: Extract<PullRequest, { rows: unknown }>["rows"],
  ): Promise<{ looked: (string | null | { refused: string })[] }> {
    const principal = await Principal.open(ctx);
    if (principal === undefined) return { looked: rows.map(() => null) };
    const { component } = this;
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
}
