import {
  componentsGeneric,
  defineSchema,
  makeFunctionReference,
  type GenericDataModel,
  type GenericMutationCtx,
} from "convex/server";
import { v, type GenericId } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";
import { vi } from "vitest";

import componentSchema from "../../src/component/schema";
import { Edit, type Anchors } from "../../src/component/merge/edit";
import { FieldEngine } from "../../src/component/merge/engine";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Editor } from "../../src/merge/editor";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Nested } from "../../src/merge/nested";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Structure } from "../../src/merge/structure";
import { documentShape } from "../../src/schema/shape";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import type { Cost } from "./hosted";
import { child, component } from "./component";
import { finalLineage } from "./merge/lineage";
import { forged } from "./value";

/**
 * A document of every ordered kind as a device writes one: a list of items, a tree of nodes and a
 * rich text, each written whole with a plain `patch`, so the device authors the group and the
 * deployment's replay of the same handler compiles it again from the cut the group names.
 */
export const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    plan: e.doc(
      v.object({
        items: v.optional(e.list(v.object({ label: v.string() }))),
        nodes: v.optional(e.tree(v.object({ label: v.string() }))),
        content: v.optional(e.text({ marks: true })),
      }),
    ),
  }),
});

const hosted = defineSchema(schema.tables);
const embedded = defineEmbedded({ component: component(componentsGeneric()["embedded"]), schema });

export const create = embedded.replicated.mutation({
  args: {},
  handler: async (ctx) => await ctx.db.insert("docs", { plan: {} }),
});

export const write = embedded.replicated.mutation({
  args: { id: v.id("docs"), plan: v.any() },
  handler: async (ctx, { id, plan }) => {
    await ctx.db.patch(id, { plan });
    return null;
  },
});

const SHAPE = documentShape(
  {
    mergeFields:
      schema.analysis.storeSchema.tables.find((table) => table.name === "docs")?.mergeFields ?? [],
  },
  "plan",
);

const REPLICA = "0123456789abcdef0123456789abcdef";

/** A replay's plan names every anchor it reads, from the cut, so compiling it reads no order. */
const UNREAD: Anchors = {
  last: () => Promise.reject(new Error("a replay's plan reads no order")),
  preceding: () => Promise.reject(new Error("a replay's plan reads no order")),
};

/** The field at a carried group's cut, as `protocol.cut` answers a replay. */
export type Cut = {
  readonly value: unknown;
  readonly structure?: unknown;
  readonly stale?: boolean;
};

/** One device writing the document: its actor, its next counter and the groups it has seen. */
export class Device {
  #counter = 0n;
  readonly clock: Clock;
  readonly #seen = new Set<string>();

  constructor(
    readonly actor: Uint8Array,
    readonly lineage: Uint8Array,
  ) {
    this.clock = new Clock(lineage);
  }

  /** Takes `frames` into what this device has seen, in the order the deployment placed them. */
  see(frames: readonly Frame[]): void {
    for (const frame of frames) {
      if (this.#seen.has(frame.group.id)) continue;
      this.#seen.add(frame.group.id);
      this.clock.advance(frame.group, frame.root, frame.witness);
    }
  }

  /** A group of `operations` standing on what this device has seen, at its next counter. */
  frame(operations: readonly AuthoredOperation[]): Frame {
    return FieldEngine.frame(this.clock, this.lineage, this.actor, this.#counter, operations);
  }

  /**
   * The device's next group as its mutation opens it, before it knows its operations: a frame
   * holds at least one, and the cut it names reads only its context.
   */
  probe(): Frame {
    return this.frame([{ type: "mapRetract", address: null, key: new TextEncoder().encode("_") }]);
  }

  /** The group placed: the device's counter moves past it and it has seen it. */
  placed(frame: Frame): void {
    this.#counter += 1n;
    this.see([frame]);
  }
}

/** The app under convex-test with the embedded component, replayed one device write at a time. */
export class Carried {
  readonly convex: TestConvex<typeof hosted> = convexTest({
    schema: hosted,
    modules: {
      "./_generated/api.ts": async () => ({}),
      "./carried.ts": () => import("./carried"),
    },
    transactionLimits: true,
  });
  #sequence = 0n;
  #effects = 0;

  constructor() {
    this.convex.registerComponent("embedded", componentSchema, {
      "./_generated/api.ts": () => import("../../src/component/_generated/api"),
      "./protocol.ts": () => import("../../src/component/protocol"),
      "./rows.ts": () => import("../../src/component/rows"),
      "./rev.ts": () => import("../../src/component/rev"),
    });
  }

  /** A document the deployment created, and the lineage its groups name. */
  async document(): Promise<{ id: string; lineage: Uint8Array }> {
    const id = forged<string>(
      await this.convex.mutation(makeFunctionReference<"mutation">("carried:create"), {}),
    );
    return { id, lineage: await finalLineage("docs", id, "plan") };
  }

  /** The field at the cut `frame`'s context names, and what reading it spent. */
  async cut(id: string, frame: Frame): Promise<{ cut: Cut; cost: Cost }> {
    return await this.#measured(async (ctx) =>
      forged<Cut>(
        await ctx.runQuery(child<"query">("protocol/cut"), {
          table: "docs",
          rowId: id,
          field: "plan",
          kind: "doc",
          update: frame.bytes.slice().buffer,
          indexes: [],
          shape: SHAPE,
        }),
      ),
    );
  }

  /** `body` run in one transaction, with what it read and wrote. */
  async #measured<T>(
    body: (ctx: GenericMutationCtx<GenericDataModel>) => Promise<T>,
  ): Promise<{ cut: T; cost: Cost }> {
    return await this.convex.run(async (ctx) => {
      const cut = await body(ctx);
      const used = await ctx.meta.getTransactionMetrics();
      const cost: Cost = {
        queries: used.databaseQueries.used,
        documentsRead: used.documentsRead.used,
        bytesRead: used.bytesRead.used,
        documentsWritten: used.documentsWritten.used,
        bytesWritten: used.bytesWritten.used,
      };
      return { cut, cost };
    });
  }

  /**
   * The operations `written` authors over `cut` as the group `frame` names: the device's diff of
   * the value it wrote against the field as its mutation found it.
   */
  async author(frame: Frame, cut: Cut, written: unknown): Promise<AuthoredOperation[]> {
    const scope = { lineage: frame.lineage };
    const editor = new Editor("doc", {
      open: () => Promise.resolve({ group: frame.groupId, scope }),
      read: () => Promise.reject(new Error("a document's cut answers its diff's reads")),
    });
    await new Nested(editor, Structure.decode(cut.structure, scope)).write(
      SHAPE,
      cut.value,
      written,
    );
    return await Edit.compile(editor.plan(), frame.groupId, "map", scope, UNREAD);
  }

  /**
   * Replays the device's write of `written` carrying `frame`, as a push does: the handler's run
   * on the deployment, with what its transaction read and wrote. A refused replay writes nothing.
   */
  async replay(id: string, written: unknown, frame: Frame) {
    this.#sequence += 1n;
    this.#effects += 1;
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    const sequence = this.#sequence;
    const mutationId = `mutation-${sequence}`;
    const replay = {
      replicaId: REPLICA,
      commitSeq: sequence,
      consumedSeq: sequence - 1n,
      mutationId,
      replayId: mutationId,
      logicalFingerprint: mutationId,
      runtime: {
        schemaHash: "schema",
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
      mutationTime: 1,
      randomSeed: "seed",
      reads: [],
      inserts: [],
      schedules: [],
      uploads: [],
      merge: [
        {
          effectId: `effect:${this.#effects}`,
          actorId: hex(frame.groupId.subarray(0, 16)),
          table: "docs",
          rowId: id,
          field: "plan",
          kind: "doc",
          payload,
          hash,
          intent: { op: "merge", updateHash: hash },
        },
      ],
      revisionCheckpoints: [],
      afterImages: [],
    };
    try {
      const { cost } = await this.#measured(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("carried:write"), {
          id,
          plan: written,
          embeddedReplay: replay,
        });
      });
      return cost;
    } catch (error) {
      this.#sequence -= 1n;
      throw error;
    }
  }

  /** Runs every fold, image and collection the writes so far scheduled, as a deployment does. */
  async settle(): Promise<void> {
    await this.convex.finishAllScheduledFunctions(vi.runAllTimers);
  }

  /** The document as the deployment renders it now: the copy its row keeps. */
  async value(id: string): Promise<unknown> {
    return await this.convex.run(async (ctx) => {
      const row: Record<string, unknown> | null = await ctx.db.get(forged<GenericId<"docs">>(id));
      return row?.["plan"];
    });
  }
}

export const DEVICES = [
  unhex("aabbccddeeff00112233445566778899"),
  unhex("99887766554433221100ffeeddccbbaa"),
] as const;
