import { type Infer, v } from "convex/values";

import type { internal } from "./_generated/api";
import { Reference } from "../lib/reference";
import { Roots } from "./roots";
import { Standings } from "./standings";
import type { Work } from "./pass";
import type { Doc, Id, MutationCtx } from "./server";
import { Walk } from "./walk";
import type { Gone, Retained, Staged } from "../../../../docs/spec/sync/keys.yaml";

// docs/spec/runtime/modules.yaml, References
const REAP = Reference.encode<typeof internal.keyrings.reap>("keyrings:reap");

const created = { created: v.number() };

/** {@link Retained} */
const held = v.union(
  v.object({ part: v.literal("wraps"), past: v.object({ member: v.string(), ...created }) }),
  v.object({
    part: v.literal("entries"),
    past: v.object({ run: v.number(), at: v.number(), ...created }),
  }),
);

/** {@link Retained}, {@link Gone} */
export const reapValidator = v.union(
  v.object({
    kind: v.literal("swept"),
    state: v.union(
      v.literal("superseded"),
      v.literal("reaped"),
      v.literal("tainted"),
      v.literal("live"),
    ),
    past: v.optional(v.object({ device: v.string(), ...created })),
    held: v.optional(v.object({ staging: v.id("stagings"), at: held })),
  }),
  v.object({
    kind: v.literal("entries"),
    past: v.optional(v.object({ at: v.number(), ...created })),
  }),
  v.object({
    kind: v.literal("standings"),
    past: v.optional(v.object({ member: v.string(), ...created })),
  }),
  v.object({
    kind: v.literal("seats"),
    past: v.optional(v.object({ member: v.string(), ...created })),
  }),
  v.object({
    kind: v.literal("wraps"),
    past: v.optional(v.object({ key: v.string(), member: v.string(), ...created })),
  }),
  v.object({
    kind: v.literal("senders"),
    past: v.optional(v.object({ key: v.string(), sender: v.string(), ...created })),
  }),
  v.object({
    kind: v.literal("invites"),
    past: v.optional(v.object({ invite: v.string(), ...created })),
  }),
  v.object({
    kind: v.literal("stagings"),
    past: v.optional(v.object({ key: v.string(), ...created })),
  }),
  v.object({ kind: v.literal("accounts"), past: v.optional(v.number()) }),
  v.object({
    kind: v.literal("filings"),
    past: v.optional(v.object({ user: v.string(), handle: v.string() })),
  }),
);
export type Reap = Infer<typeof reapValidator>;
type Swept = Extract<Reap, { kind: "swept" }>;
type Held = Infer<typeof held>;
type State = Swept["state"];
type Dropped = Exclude<Reap, Swept>;
type Entered = Extract<Held, { part: "entries" }>["past"];
type Side = { readonly kind: "all" } | { readonly kind: "lt" | "gt"; readonly run: number };

const STATES: readonly State[] = ["superseded", "reaped", "tainted", "live"];

/** {@link Retained}, {@link Staged}, {@link Gone} */
export class Reaper {
  readonly #walk: Walk;

  constructor(private readonly ctx: MutationCtx) {
    this.#walk = new Walk(ctx);
  }

  async start(keyring: Id<"keyrings">, at?: Reap): Promise<void> {
    await this.ctx.scheduler.runAfter(0, REAP, {
      keyring,
      ...(at === undefined ? {} : { at }),
    });
  }

  /** {@link Gone} */
  async gone(table: string, row: string): Promise<void> {
    for await (const head of this.ctx.db
      .query("keyrings")
      .withIndex("by_table_and_row_and_status", (q) => q.eq("table", table).eq("row", row))) {
      if (head.status.kind !== "reaped")
        await this.ctx.db.patch("keyrings", head._id, { status: { kind: "reaped" } });
      await this.start(head._id);
    }
  }

  /** {@link Gone} */
  async pass(work: Work): Promise<Work> {
    if (work.pass !== "collect") return work;
    for (let at = work.gone ?? 0; at < work.rows.length; at += 1) {
      if (await this.#walk.spent()) return { ...work, gone: at };
      const row = work.rows[at];
      if (row !== undefined) await this.gone(row.table, row.rowId);
    }
    return { ...work, gone: work.rows.length };
  }

  /** {@link Retained} */
  async step(keyring: Id<"keyrings">, at?: Reap): Promise<void> {
    const head = await this.ctx.db.get("keyrings", keyring);
    if (head === null) return;
    const next =
      head.status.kind === "reaped"
        ? await this.#drop(head, at?.kind === "swept" ? undefined : at)
        : await this.#sweep(keyring, at?.kind === "swept" ? at : undefined);
    if (next !== undefined) await this.start(keyring, next);
  }

  /** {@link Retained} */
  async #sweep(keyring: Id<"keyrings">, at: Swept | undefined): Promise<Swept | undefined> {
    const from = at === undefined ? 0 : STATES.indexOf(at.state);
    for (const state of STATES.slice(from)) {
      const resumed = at?.state === state ? at : undefined;
      let past = resumed?.past;
      const held = resumed?.held;
      for await (const staging of this.#stagings(keyring, state, past)) {
        const inside = held?.staging === staging._id ? held.at : undefined;
        if (inside === undefined && (await this.#walk.spent()))
          return { kind: "swept", state, ...(past === undefined ? {} : { past }) };
        const stopped =
          state === "live"
            ? await this.#entries(staging, [{ kind: "lt", run: staging.run }], inside)
            : await this.#staging(staging, inside);
        if (stopped !== undefined)
          return {
            kind: "swept",
            state,
            ...(past === undefined ? {} : { past }),
            held: { staging: staging._id, at: stopped },
          };
        past = { device: staging.device, created: staging._creationTime };
      }
    }
    return undefined;
  }

  #stagings(
    keyring: Id<"keyrings">,
    state: State,
    past: Swept["past"],
  ): AsyncIterable<Doc<"stagings">> {
    return this.#walk.ranges("stagings", "by_keyring_and_state_and_device", [
      past &&
        ((q) =>
          q
            .eq("keyring", keyring)
            .eq("state", state)
            .eq("device", past.device)
            .gt("_creationTime", past.created)),
      (q) =>
        past
          ? q.eq("keyring", keyring).eq("state", state).gt("device", past.device)
          : q.eq("keyring", keyring).eq("state", state),
    ]);
  }

  /** {@link Retained} */
  async #entries(
    { keyring, key }: Doc<"stagings">,
    runs: readonly Side[],
    held: Held | undefined,
  ): Promise<Held | undefined> {
    const standings = new Standings(this.ctx);
    const past = held?.part === "entries" ? held.past : undefined;
    for (const side of runs) {
      const within =
        past === undefined || side.kind === "all"
          ? past
          : side.kind === "lt"
            ? past.run < side.run
              ? past
              : "done"
            : past.run > side.run
              ? past
              : undefined;
      if (within === "done") continue;
      const stopped = await this.#walk.delete(
        "entries",
        this.#staged(keyring, key, side, within),
        (row): Held => ({
          part: "entries",
          past: { run: row.run ?? 0, at: row.at, created: row._creationTime },
        }),
        async (row) => await standings.prune(row),
      );
      if (stopped !== undefined) return stopped;
    }
    return undefined;
  }

  #staged(
    keyring: Id<"keyrings">,
    key: string,
    side: Side,
    past: Entered | undefined,
  ): AsyncIterable<Doc<"entries">> {
    return this.#walk.ranges("entries", "by_keyring_and_staged_and_run", [
      past &&
        ((q) =>
          q
            .eq("keyring", keyring)
            .eq("staged", key)
            .eq("run", past.run)
            .eq("at", past.at)
            .gt("_creationTime", past.created)),
      past &&
        ((q) => q.eq("keyring", keyring).eq("staged", key).eq("run", past.run).gt("at", past.at)),
      (q) => {
        const staged = q.eq("keyring", keyring).eq("staged", key);
        const lower =
          past !== undefined
            ? staged.gt("run", past.run)
            : side.kind === "gt"
              ? staged.gt("run", side.run)
              : staged;
        return side.kind === "lt" ? lower.lt("run", side.run) : lower;
      },
    ]);
  }

  /** {@link Retained} */
  async #staging(staging: Doc<"stagings">, held: Held | undefined): Promise<Held | undefined> {
    const { keyring, key } = staging;
    const { db } = this.ctx;
    if (held?.part !== "entries") {
      const stopped = await this.#walk.delete(
        "wraps",
        this.#wraps(staging, held?.past),
        (wrap): Held => ({
          part: "wraps",
          past: { member: wrap.member, created: wrap._creationTime },
        }),
      );
      if (stopped !== undefined) return stopped;
    }
    const taken =
      staging.state === "superseded"
        ? (
            await db
              .query("entries")
              .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", key))
              .first()
          )?.run
        : undefined;
    const runs: readonly Side[] =
      taken === undefined
        ? [{ kind: "all" }]
        : [
            { kind: "lt", run: taken },
            { kind: "gt", run: taken },
          ];
    const stopped = await this.#entries(staging, runs, held);
    if (stopped !== undefined) return stopped;
    await db.delete("stagings", staging._id);
    return undefined;
  }

  #wraps(
    { keyring, key, state }: Doc<"stagings">,
    past: { readonly member: string; readonly created: number } | undefined,
  ): AsyncIterable<Doc<"wraps">> {
    if (state === "superseded")
      return this.#walk.ranges("wraps", "by_keyring_and_key_and_filed_and_member", [
        past &&
          ((q) =>
            q
              .eq("keyring", keyring)
              .eq("key", key)
              .eq("filed", undefined)
              .eq("member", past.member)
              .gt("_creationTime", past.created)),
        (q) => {
          const unfiled = q.eq("keyring", keyring).eq("key", key).eq("filed", undefined);
          return past === undefined ? unfiled : unfiled.gt("member", past.member);
        },
      ]);
    return this.#walk.ranges("wraps", "by_keyring_and_key_and_member", [
      past &&
        ((q) =>
          q
            .eq("keyring", keyring)
            .eq("key", key)
            .eq("member", past.member)
            .gt("_creationTime", past.created)),
      (q) =>
        past
          ? q.eq("keyring", keyring).eq("key", key).gt("member", past.member)
          : q.eq("keyring", keyring).eq("key", key),
    ]);
  }

  /** {@link Gone} */
  async #drop(
    { _id: keyring, table, row }: Doc<"keyrings">,
    at: Dropped | undefined,
  ): Promise<Dropped | undefined> {
    const walk = this.#walk;
    const drops: readonly [Dropped["kind"], () => Promise<Dropped | undefined>][] = [
      [
        "entries",
        async () => {
          const past = at?.kind === "entries" ? at.past : undefined;
          return await walk.delete(
            "entries",
            walk.ranges(
              "entries",
              "by_keyring_and_at",
              Walk.past(["keyring", keyring], "at", past && [past.at, past.created]),
            ),
            (row) => ({ kind: "entries", past: { at: row.at, created: row._creationTime } }),
          );
        },
      ],
      ...(["standings", "seats"] as const).map(
        (table): [Dropped["kind"], () => Promise<Dropped | undefined>] => [
          table,
          async () => {
            const past = at?.kind === table ? at.past : undefined;
            return await walk.delete(
              table,
              walk.ranges(
                table,
                "by_keyring_and_member",
                Walk.past(["keyring", keyring], "member", past && [past.member, past.created]),
              ),
              (row) => ({ kind: table, past: { member: row.member, created: row._creationTime } }),
            );
          },
        ],
      ),
      [
        "wraps",
        async () => {
          const past = at?.kind === "wraps" ? at.past : undefined;
          return await walk.delete(
            "wraps",
            walk.ranges(
              "wraps",
              "by_keyring_and_key_and_member",
              Walk.paired(
                ["keyring", keyring],
                ["key", "member"],
                past && [past.key, past.member, past.created],
              ),
            ),
            ({ key, member, _creationTime }) => ({
              kind: "wraps",
              past: { key, member, created: _creationTime },
            }),
          );
        },
      ],
      [
        "senders",
        async () => {
          const past = at?.kind === "senders" ? at.past : undefined;
          return await walk.delete(
            "senders",
            walk.ranges(
              "senders",
              "by_keyring_and_key_and_sender",
              Walk.paired(
                ["keyring", keyring],
                ["key", "sender"],
                past && [past.key, past.sender, past.created],
              ),
            ),
            ({ key, sender, _creationTime }) => ({
              kind: "senders",
              past: { key, sender, created: _creationTime },
            }),
          );
        },
      ],
      [
        "invites",
        async () => {
          const past = at?.kind === "invites" ? at.past : undefined;
          return await walk.delete(
            "invites",
            walk.ranges(
              "invites",
              "by_keyring_and_invite",
              Walk.past(["keyring", keyring], "invite", past && [past.invite, past.created]),
            ),
            (row) => ({
              kind: "invites",
              past: { invite: row.invite, created: row._creationTime },
            }),
          );
        },
      ],
      [
        "stagings",
        async () => {
          const past = at?.kind === "stagings" ? at.past : undefined;
          return await walk.delete(
            "stagings",
            walk.ranges(
              "stagings",
              "by_keyring_and_key",
              Walk.past(["keyring", keyring], "key", past && [past.key, past.created]),
            ),
            (row) => ({ kind: "stagings", past: { key: row.key, created: row._creationTime } }),
          );
        },
      ],
      [
        "accounts",
        async () => {
          const past = at?.kind === "accounts" ? at.past : undefined;
          return await walk.delete(
            "accounts",
            walk.ranges("accounts", "by_keyring", [
              (q) =>
                past === undefined
                  ? q.eq("keyring", keyring)
                  : q.eq("keyring", keyring).gt("_creationTime", past),
            ]),
            (row) => ({ kind: "accounts", past: row._creationTime }),
          );
        },
      ],
      [
        "filings",
        async () => {
          if (table === undefined || row === undefined) return undefined;
          // docs/spec/fields/sealed.yaml, Named
          if ((await new Roots(this.ctx.db).rooted(table, row)) !== "unrooted") return undefined;
          const past = at?.kind === "filings" ? at.past : undefined;
          return await walk.delete(
            "filings",
            walk.ranges(
              "filings",
              "by_table_and_row_and_user_and_handle",
              past === undefined
                ? [(q) => q.eq("table", table).eq("row", row)]
                : [
                    (q) =>
                      q
                        .eq("table", table)
                        .eq("row", row)
                        .eq("user", past.user)
                        .gt("handle", past.handle),
                    (q) => q.eq("table", table).eq("row", row).gt("user", past.user),
                  ],
            ),
            ({ user, handle }) => ({ kind: "filings", past: { user, handle } }),
          );
        },
      ],
    ];
    const from = at === undefined ? 0 : drops.findIndex(([kind]) => kind === at.kind);
    for (const [, drop] of drops.slice(from)) {
      const stopped = await drop();
      if (stopped !== undefined) return stopped;
    }
    await this.ctx.db.delete("keyrings", keyring);
    return undefined;
  }
}
