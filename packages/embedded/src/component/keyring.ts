import { ConvexError, v, type Infer, type Value } from "convex/values";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedError, hostedError, removedRefused, senderRefused, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { Suite, SUITES } from "../lib/suite";
import type { Decision } from "./carrier";
import { Joined, type Role } from "./joined";
import { Standings } from "./standings";
import { Named, type Seat } from "./named";
import { Filings } from "./filings";
import { Reaper } from "./reaper";
import { type Signed, Staged } from "./staged";
import { Roots } from "./roots";
import { Stamp } from "./stamp";
import {
  type Anchor,
  type Entry,
  type Member,
  type Op,
  readEntry,
  readSender,
  readWrap,
} from "../lib/sealed";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Named as NamedLaw, Rooted, Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Homes } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Anchored,
  Appended,
  Approved,
  Attributed,
  Borne,
  Generation,
  Headed,
  Hosted,
  Invited,
  Keyring as Log,
  Declined,
  Filed,
  Ordered,
  Paged,
  Reappended,
  Retained,
  Sealer,
  Sender,
  Staged as Staging,
  Strict,
  Succeeded,
  Resealed,
} from "../../../../docs/spec/sync/keys.yaml";
import type { Requested } from "../../../../docs/spec/sync/seal.yaml";

/** docs/spec/sync/keys.yaml, Recipient */
export const recipientValidator = () =>
  v.object({
    kind: v.union(
      v.literal("device"),
      v.literal("link"),
      v.literal("recovery"),
      v.literal("account"),
    ),
    member: v.string(),
    recipient: v.bytes(),
  });

/** {@link Staging} */
export const wrapValidator = () =>
  v.object({
    key: v.string(),
    ...recipientValidator().fields,
    bytes: v.bytes(),
    filed: v.optional(v.literal(true)),
  });
export const senderValidator = () =>
  v.object({ key: v.string(), sender: v.string(), bytes: v.bytes() });
/** {@link Staging} */
export const stageValidator = () =>
  v.object({
    key: v.string(),
    device: v.string(),
    entries: v.array(v.bytes()),
  });
/** {@link Invited} */
export const inviteValidator = () =>
  v.object({
    token: v.string(),
    escrow: v.optional(v.object({ key: v.string(), bytes: v.bytes() })),
  });
/** {@link Invited} */
export const escrowValidator = () =>
  v.object({ invite: v.string(), key: v.string(), bytes: v.bytes() });
export const appendedValidator = () =>
  v.object({
    root: v.optional(v.string()),
    /** docs/spec/sync/keys.yaml, Appended */
    replaces: v.optional(v.string()),
    entries: v.array(v.bytes()),
    wraps: v.array(wrapValidator()),
    senders: v.array(senderValidator()),
    stage: v.optional(stageValidator()),
    invite: v.optional(inviteValidator()),
    escrows: v.optional(v.array(escrowValidator())),
  });
/** {@link Invited} */
export const joinValidator = () =>
  v.object({ token: v.string(), account: v.string(), proof: v.bytes() });
/** {@link Invited} */
export const joinedValidator = () =>
  v.object({
    root: v.string(),
    invite: v.string(),
    table: v.optional(v.string()),
    row: v.optional(v.string()),
    admitted: v.optional(v.boolean()),
    escrow: v.optional(v.object({ key: v.string(), bytes: v.bytes() })),
  });
export const appendValidator = () =>
  v.object({
    principal: v.string(),
    /** docs/spec/sync/keys.yaml, Borne */
    unlineaged: v.optional(v.literal(true)),
    ...appendedValidator().fields,
  });
export const headValidator = () =>
  v.object({ root: v.string(), head: v.string(), length: v.number() });
/** {@link Appended}, {@link Ordered}, {@link Filed} */
export const orderedValidator = () =>
  v.union(headValidator(), v.object({ filed: v.literal(true) }));
export const entryValidator = () => v.object({ at: v.number(), bytes: v.bytes() });
export const entriesValidator = () =>
  v.object({
    length: v.number(),
    entries: v.array(entryValidator()),
    successor: v.optional(v.string()),
  });
export const recipientsValidator = () =>
  v.object({
    recipients: v.array(recipientValidator()),
    done: v.boolean(),
  });

/** docs/spec/sync/remote.yaml, Keyrings */
export const keyringReadValidator = () =>
  v.union(
    v.object({
      kind: v.literal("entries"),
      args: v.object({
        root: v.string(),
        from: v.number(),
        count: v.number(),
        via: v.optional(v.string()),
        token: v.optional(v.string()),
      }),
    }),
    v.object({ kind: v.literal("wrap"), args: v.object({ root: v.string(), member: v.string() }) }),
    v.object({
      kind: v.literal("recipients"),
      args: v.object({
        root: v.string(),
        key: v.string(),
        after: v.string(),
        count: v.number(),
        token: v.optional(v.string()),
      }),
    }),
    v.object({
      kind: v.literal("senders"),
      args: v.object({ root: v.string(), key: v.string(), after: v.string(), count: v.number() }),
    }),
    v.object({
      kind: v.literal("find"),
      args: v.object({
        name: v.optional(v.object({ table: v.string(), row: v.string() })),
        user: v.optional(v.string()),
      }),
    }),
    v.object({ kind: v.literal("published"), args: v.object({ name: v.string() }) }),
    v.object({ kind: v.literal("escrow"), args: v.object({ token: v.string() }) }),
    v.object({
      kind: v.literal("ring"),
      args: v.object({
        name: v.object({ table: v.string(), row: v.string() }),
        from: v.number(),
        count: v.number(),
        member: v.optional(v.string()),
      }),
    }),
  );

/** docs/spec/sync/remote.yaml, Keyrings */
export const keyringAnswerValidator = () =>
  v.union(
    v.object({ key: v.string(), value: v.any() }),
    v.object({
      key: v.string(),
      refused: v.object({ message: v.string(), data: v.optional(v.any()) }),
    }),
  );

export type Append = Infer<ReturnType<typeof appendValidator>>;
type Head = Doc<"keyrings">;
/** {@link Paged} */
type Known = {
  members: Map<string, boolean>;
  roles: Map<string, Role | undefined>;
  signers: Map<string, Head | undefined>;
  anchors: Map<string, boolean>;
  fresh: Set<string>;
  wrapped: Set<string>;
};
/** {@link Appended} */
type Draft = {
  readonly ctx: MutationCtx;
  readonly call: Append;
  readonly head: Head;
  readonly joining: boolean;
  readonly named: Named;
  readonly staged: Staged;
  readonly joined: Joined;
  readonly known: Known;
  readonly readded: ReadonlySet<string>;
  readonly voids: Entry | undefined;
  readonly deferred: Map<string, string | undefined>;
  readonly unwrapped: Array<{ key: string; member: string }>;
  readonly outrun: Array<Id<"keyrings">>;
  key: string | undefined;
  rooted: Entry | undefined;
  members: number;
  reappended: number;
};
type Fields = Pick<Doc<"entries">, "member" | "removed" | "sealer" | "key">;

const ZERO = "0".repeat(64);
const HANDLE_DIGITS = 16;
const SENDER_DIGITS = 32;
const SENDER_ID = /^[0-9a-f]{32}$/;
/** docs/spec/sync/keys.yaml, Borne */
export const DENIED = "a keyring call its caller may not make";
/** {@link Strict} */
export const SIGNED_ENTRY = new TextEncoder().encode("convex-embedded/seal/signed-entry\0");
/** {@link Invited} */
const INVITED = new TextEncoder().encode("convex-embedded/seal/invited\0");
const TOKEN = /^[0-9a-f]{32}$/;
const SIGNATURE = 64;
/** {@link Strict} */
const SMALL = [
  "0".repeat(64),
  `01${"00".repeat(31)}`,
  "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
  "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
  `ec${"ff".repeat(30)}7f`,
  `ed${"ff".repeat(30)}7f`,
  `ee${"ff".repeat(30)}7f`,
];

/** {@link Log}, {@link Strict}, {@link Attributed}, {@link Appended}, {@link Retained}, {@link Approved} */
export class Keyrings {
  /** {@link Rooted} */
  static readonly ROOTED = 2;

  /** {@link Succeeded} */
  readonly #prefixes = new Map<Id<"keyrings">, { old: Head; length: number; logged: Named }>();

  constructor(private readonly ctx: QueryCtx) {}

  /** docs/spec/sync/reset.md, Kept */
  static async open(this: void, ctx: QueryCtx): Promise<Keyrings> {
    await new Stamp(ctx.db).ensure();
    return new Keyrings(ctx);
  }

  /** {@link Borne} */
  async unfiled(calls: readonly Append[]): Promise<Append[]> {
    const roots = calls.map((call) => {
      const [first] = call.entries;
      if (first === undefined) return call.root;
      const { entry, digest } = Keyrings.entry(first);
      return entry.body.op.op === "root" ? digest : call.root;
    });
    const filed = new Set<string>();
    for (const root of new Set(roots))
      if (root !== undefined && (await this.#head(root)) !== null) filed.add(root);
    return calls.filter((_, at) => {
      const root = roots[at];
      return root === undefined || !filed.has(root);
    });
  }

  /** {@link Appended}, {@link Staging}, {@link Paged} */
  async append(
    ctx: MutationCtx,
    call: Append,
    decided?: Decision,
  ): Promise<Infer<ReturnType<typeof orderedValidator>>> {
    const borne = decided?.kind === "rooted" && decided.calls.includes(call);
    if (call.stage !== undefined && call.stage.entries.length > 0 && call.entries.length > 0)
      throw refused("a staged run beside entries its call appends");
    const entries = call.entries.map((bytes) => Keyrings.entry(bytes));
    for (const { bytes, entry } of entries)
      if (!(await Keyrings.#verifies(new Uint8Array(bytes), entry.body.signer)))
        throw refused("an entry whose signature does not verify");
    const first = entries[0];
    const rooting = first?.entry.body.op.op === "root";
    // {@link Invited}
    const joining = first?.entry.body.op.op === "invited";
    if (joining && (entries.length !== 1 || call.stage !== undefined))
      throw refused("an `Invited` beside other entries of its call");
    // {@link Filed}
    const sending =
      entries.length === 0 &&
      call.wraps.length === 0 &&
      call.stage === undefined &&
      call.senders.length > 0;
    const refuse = sending ? senderRefused : refused;
    const admitted = rooting
      ? {
          head: await this.#root(ctx, call, first.entry, first.digest, borne),
          seat: "member" as const,
          named: undefined,
        }
      : joining
        ? { head: await this.#audience(call.root), seat: "member" as const, named: undefined }
        : await this.#stood(call.principal, call.root, refuse);
    const { head, seat } = admitted;
    // {@link Filed}
    if (
      sending &&
      (seat === undefined || head.status.kind === "reaped") &&
      (await this.#refiled(call, head))
    )
      return { filed: true };
    if (seat === undefined) throw refuse(DENIED);
    if (
      call.invite !== undefined &&
      entries.filter(({ entry }) => entry.body.op.op === "invite").length !== 1
    )
      throw refused("an invite's token beside no one `Invite`");
    if (
      seat === "sealer" &&
      (entries.length > 0 || call.wraps.length > 0 || call.stage !== undefined)
    )
      throw refused(`keyring ${head.root} takes only sender records from its sealer`);
    // {@link Appended}
    if (rooting && (head.root !== first.digest || head.length > 0))
      return { root: head.root, head: head.head, length: head.length };
    if (head.status.kind === "reaped")
      throw refuse(`keyring ${head.root} was outrun by another root of its row or its row is gone`);
    if (!rooting && head.status.kind === "succeeded" && entries.length > 0)
      throw refused(`keyring ${head.root} is succeeded by ${head.status.successor}`);
    const audience = head.user === undefined;
    const named = admitted.named ?? new Named(ctx, head, rooting);
    const standings = new Standings(ctx);
    const staged = new Staged(ctx, head, named, standings);
    let { length, generations, removals } = head;
    let tip = head.head;
    const run =
      audience && first !== undefined && !rooting && call.stage !== undefined
        ? await staged.run(call.stage.key, Hex.encode(first.entry.body.prev))
        : undefined;
    if (run !== undefined) {
      length += run.count;
      removals += run.count;
      tip = run.tip;
    }
    // {@link Staging}
    if (
      first?.entry.body.op.op === "add" &&
      (audience
        ? (await named.seat(Hex.encode(first.entry.body.op.member.key))) ===
          Keyrings.#seated(first.entry.body.op.member)
        : (await this.#added(head._id, first.entry.body.op.member.key)) !== undefined)
    )
      return { root: head.root, head: head.head, length: head.length };
    // {@link Approved}
    if (
      first?.entry.body.op.op === "approved" &&
      !audience &&
      (await this.#added(head._id, first.entry.body.op.member)) !== undefined
    )
      return { root: head.root, head: head.head, length: head.length };
    if (run !== undefined && run.count > (run.sealers ?? 0)) await this.#void(ctx, head._id);
    const superseded = new Set<string>();
    let keyed: string | undefined;
    const draft: Draft = {
      ctx,
      call,
      head,
      joining,
      named,
      staged,
      joined: new Joined(ctx, head.user),
      known: {
        members: new Map(),
        roles: new Map(),
        signers: new Map(),
        anchors: new Map(),
        fresh: new Set(),
        wrapped: new Set(),
      },
      readded: Keyrings.#readded(entries),
      voids: entries.findLast(
        ({ entry: { body } }) => body.op.op === "remove" && body.op.member.kind === "account",
      )?.entry,
      deferred: new Map(),
      unwrapped: [],
      outrun: [],
      key: Keyrings.key(head),
      rooted: rooting ? first.entry : undefined,
      members: (head.members ?? 0) - (run === undefined ? 0 : run.count - (run.sealers ?? 0)),
      reappended: head.reappended ?? 0,
    };
    for (const signed of entries) {
      const { entry, bytes, digest } = signed;
      if (Hex.encode(entry.body.prev) !== tip)
        throw refused(`an entry whose prev is not the head of keyring ${head.root}`);
      const { op } = entry.body;
      if (op.op === "root" && tip !== ZERO) throw refused("a root after another entry");
      const fields = await this.#entry(draft, signed, length);
      const generation = fields.key;
      if (generation !== undefined) {
        draft.known.fresh.add(generation);
        if (draft.key !== undefined) superseded.add(draft.key);
        generations += 1;
        if (audience) keyed = generation;
      }
      if (op.op === "remove") removals += 1;
      await ctx.db.insert("entries", {
        keyring: head._id,
        at: length,
        bytes,
        generations,
        removals,
        ...(run !== undefined && length === run.from + run.count
          ? { after: { staged: run.key, run: run.run } }
          : {}),
        ...fields,
        ...(run !== undefined && generation === run.key ? { run: run.run } : {}),
      });
      named.appended(length);
      if (fields.member !== undefined)
        await standings.append(named, head._id, fields.member, length, Named.seated(fields));
      const moved = op.op === "invite" ? entry.body.from : undefined;
      if (moved !== undefined) await this.#moved(ctx, head, Hex.encode(moved.tip), length);
      else if (op.op === "invite")
        await this.#invite(ctx, head, call, { at: length, digest, op, key: draft.key });
      if (op.op === "invited") await this.#spent(ctx, head, Hex.encode(op.invite));
      draft.key = generation ?? draft.key;
      tip = digest;
      length += 1;
    }
    if (run !== undefined && keyed !== run.key)
      throw refused(`a staged run of ${head.root} its call's entries do not key`);
    if (call.escrows !== undefined && call.escrows.length > 0) {
      if (!audience || keyed === undefined)
        throw refused(`escrows beside no \`Key\` of audience ${head.root}`);
      for (const escrow of call.escrows) await this.#escrow(ctx, head, keyed, escrow);
    }
    if (keyed !== undefined && call.stage !== undefined && call.stage.key !== keyed)
      throw refused(
        `a staging of ${call.stage.key} beside the \`Key\` of ${keyed} in ${head.root}`,
      );
    for (const [member, held] of draft.deferred) await this.#release(draft, member, held);
    const { joined, known, unwrapped, outrun, key, members, reappended } = draft;
    for (const { key: held, member } of unwrapped) {
      if (superseded.has(held) || known.fresh.has(held)) continue;
      const wrap = await ctx.db
        .query("wraps")
        .withIndex("by_keyring_and_key_and_member", (q) =>
          q.eq("keyring", head._id).eq("key", held).eq("member", member),
        )
        .unique();
      if (wrap !== null) await ctx.db.delete("wraps", wrap._id);
    }
    if (audience) {
      const staging = keyed === undefined ? call.stage : undefined;
      for (const wrap of call.wraps) {
        if (wrap.key === keyed || wrap.key === staging?.key) continue;
        if (await named.holds(wrap.member))
          await this.#wrap(ctx, head, { key, generations }, wrap, known);
      }
      if (staging !== undefined)
        await this.#stage(head, call, staging, { known, joined, named, staged });
    } else {
      if (call.stage !== undefined) throw refused("a staging of an account's log");
      for (const old of superseded) await this.#drop(ctx, head._id, old);
      for (const wrap of await this.#present(head, key, call.wraps, known, joined))
        await this.#wrap(ctx, head, { key, generations }, wrap, known);
    }
    for (const sender of call.senders) await this.#sender(ctx, head._id, sender, refuse);
    if (entries.length > 0 || run !== undefined)
      await ctx.db.patch("keyrings", head._id, {
        head: tip,
        length,
        generations,
        removals,
        ...(key === undefined
          ? {}
          : {
              status:
                head.status.kind === "succeeded"
                  ? { ...head.status, key }
                  : { kind: "keyed" as const, key },
            }),
        ...(audience ? { members } : {}),
        ...(reappended > (head.reappended ?? 0) ? { reappended } : {}),
      });
    await this.#filed(ctx, call, head);
    const reaper = new Reaper(ctx);
    if (staged.reaping) await reaper.start(head._id);
    for (const each of outrun) await reaper.start(each);
    return sending ? { filed: true } : { root: head.root, head: tip, length };
  }

  /** {@link Appended}, {@link Sealer} */
  async #entry(draft: Draft, { entry }: Signed, at: number): Promise<Fields> {
    const { op } = entry.body;
    if (
      (op.op === "add" || op.op === "remove") &&
      op.member.kind === "sealer" &&
      draft.head.user !== undefined
    )
      throw refused("a sealer in an account's log, which only an audience seats");
    if (op.op === "root") return await this.#rootEntry(draft, entry, op);
    if (op.op === "add") return await this.#addEntry(draft, entry, op);
    if (op.op === "remove") return await this.#removeEntry(draft, entry, op);
    if (op.op === "key") return await this.#keyEntry(draft, entry, op);
    if (op.op === "succeeds") return await this.#succeedsEntry(draft, entry, at);
    return await this.#otherEntry(draft, entry, op);
  }

  /** {@link Rooted} */
  async #rootEntry(draft: Draft, entry: Entry, op: Extract<Op, { op: "root" }>): Promise<Fields> {
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    if (draft.head.user === undefined) await this.#enroll(draft, entry, member);
    else await this.#join(draft, member, "device");
    return { member };
  }

  /** {@link Sealer}, {@link Attributed} */
  async #addEntry(draft: Draft, entry: Entry, op: Extract<Op, { op: "add" }>): Promise<Fields> {
    const { head, named, joined, known, key } = draft;
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    if (head.user === undefined && op.member.kind === "sealer") {
      if (key === undefined || op.recipient === undefined)
        throw refused(`a sealer's \`Add\` before the first \`Key\` of keyring ${head.root}`);
      if ((await named.seat(member)) !== undefined)
        throw refused(`an \`Add\` of sealer ${member}, which keyring ${head.root} names`);
      await named.add(member, "sealer");
      return { member, sealer: true };
    }
    if (head.user === undefined) await this.#enroll(draft, entry, member);
    else {
      await this.#join(draft, member, op.member.kind === "recovery" ? "recovery" : "device");
      const signer = Hex.encode(entry.body.signer);
      if (known.roles.get(signer) === "link") {
        await joined.spend(head._id, signer);
        known.roles.set(signer, "spent");
      }
    }
    return { member };
  }

  /** {@link Retained}, {@link Invited} */
  async #removeEntry(
    draft: Draft,
    entry: Entry,
    op: Extract<Op, { op: "remove" }>,
  ): Promise<Fields> {
    const { ctx, head, named, joined, known, key } = draft;
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    if (head.user === undefined) {
      if (entry === draft.voids) await this.#void(ctx, head._id);
      if (draft.readded.has(member) && (await named.holds(member))) draft.deferred.set(member, key);
      else await this.#release(draft, member, key);
      return { member, removed: true };
    }
    await joined.leave(head._id, op.member.key);
    known.roles.set(member, undefined);
    if (key !== undefined) draft.unwrapped.push({ key, member });
    known.members.set(member, false);
    return { member };
  }

  /** {@link Generation}, {@link Staging} */
  async #keyEntry(draft: Draft, entry: Entry, op: Extract<Op, { op: "key" }>): Promise<Fields> {
    const { ctx, call, head, named, key } = draft;
    if (head.user === undefined) {
      draft.rooted ??= await this.#opened(head);
      if (Keyrings.#keyless(draft.rooted))
        throw refused(`a \`Key\` in keyless audience ${head.root}`);
    }
    const signs = await this.#attributed(draft, entry);
    const generation = Hex.encode(op.id);
    if (head.user !== undefined) return { key: generation };
    for (const [removed, held] of draft.deferred) await this.#release(draft, removed, held);
    draft.deferred.clear();
    if (key === undefined && head.succeeds !== undefined)
      await this.#derived(head, named, draft.members);
    if (key === undefined) draft.outrun.push(...(await this.#first(ctx, head)));
    await draft.staged.key(
      generation,
      Hex.encode(entry.body.signer),
      signs.root,
      call.wraps.filter((wrap) => wrap.key === generation),
      draft.members,
      key,
    );
    return { key: generation };
  }

  /** {@link Succeeded} */
  async #succeedsEntry(draft: Draft, entry: Entry, at: number): Promise<Fields> {
    if (at !== 1) throw refused("a `Succeeds` entry that is not its keyring's second");
    await this.#attributed(draft, entry);
    return {};
  }

  /** {@link Attributed}, {@link Invited}, {@link Approved} */
  async #otherEntry(
    draft: Draft,
    entry: Entry,
    op: Exclude<Op, { op: "root" | "add" | "remove" | "key" | "succeeds" }>,
  ): Promise<Fields> {
    const { head, joined, known } = draft;
    const audience = head.user === undefined;
    if (
      (op.op === "linked" ||
        op.op === "labeled" ||
        op.op === "reset" ||
        op.op === "approved" ||
        op.op === "joined") &&
      audience
    )
      throw refused(`a \`${op.op}\` entry in an audience, which only an account's log holds`);
    if ((op.op === "invite" || op.op === "invited" || op.op === "anchor") && !audience)
      throw refused(`a \`${op.op}\` entry in an account's log, which only an audience holds`);
    if (op.op === "invited" && !draft.joining)
      throw refused("an `Invited` its call does not join by");
    if (op.op === "approved" && draft.key === undefined)
      throw refused(`an \`Approved\` before the first \`Key\` of keyring ${head.root}`);
    await this.#attributed(draft, entry);
    if (op.op === "invited") {
      const invited = Hex.encode(op.member);
      await this.#enroll(draft, entry, invited);
      return { member: invited };
    }
    if (op.op === "reset") {
      await joined.dismiss(head._id, entry.body.signer);
      known.members.clear();
      known.roles.clear();
    }
    const subject =
      op.op === "approved"
        ? op.member
        : op.op === "linked"
          ? op.key
          : op.op === "reset"
            ? op.keep
            : undefined;
    if (subject === undefined) return {};
    const member = Hex.encode(subject);
    await this.#join(draft, member, op.op === "linked" ? "link" : "device");
    return { member };
  }

  /** {@link Attributed}, {@link Anchored}, {@link Reappended} */
  async #attributed(draft: Draft, entry: Entry): Promise<Head> {
    const { call, head, named, known, joined } = draft;
    const { anchor, op, signer } = entry.body;
    const audience = head.user === undefined;
    const carried = await this.#reappended(head, entry, draft.reappended, named);
    if (carried !== undefined) draft.reappended = carried;
    if (audience !== (anchor !== undefined))
      throw refused(
        audience ? "an audience entry with no anchor" : "an account entry with an anchor",
      );
    const signs =
      op.op === "root"
        ? await this.#rooted(head, op.member, signer)
        : await this.#signs(head, call.principal, signer, known, joined);
    if (signs === undefined)
      throw refused(`an entry of keyring ${head.root} signed by no member the caller signs as`);
    if (!audience && op.op !== "root") {
      const role = await this.#role(head, Hex.encode(signer), known, joined);
      const removed =
        op.op === "remove"
          ? await this.#role(head, Hex.encode(op.member.key), known, joined)
          : undefined;
      if (!Keyrings.#permits(role, op, signer, removed))
        throw refused(
          `an \`${op.op}\` entry of keyring ${head.root}, which its signer may not make`,
        );
    }
    if (op.op === "invited") await this.#invited(head, op, signs.root);
    if (anchor !== undefined && !(await this.#anchors(signs, anchor, known)))
      throw refused(`an entry anchored where account ${signs.root} holds no such entry`);
    return signs;
  }

  /** {@link Succeeded} */
  async #enroll(draft: Draft, { body }: Entry, member: string): Promise<void> {
    const { head, named, known, key } = draft;
    if ((await named.seat(member)) === "sealer")
      throw refused(`an \`Add\` of ${member}, which keyring ${head.root} names a sealer`);
    if (
      body.op.op === "add" &&
      head.succeeds !== undefined &&
      key === undefined &&
      body.from === undefined
    ) {
      const prefix = await this.#prefix(head);
      if (!(await this.#named(prefix, member)))
        throw refused(
          `an \`Add\` of ${member} to a successor of ${prefix.old.root}, which it did not name at ${prefix.length}`,
        );
    }
    // docs/spec/sync/keys.yaml, Once
    if (!draft.deferred.delete(member) && (await named.add(member))) draft.members += 1;
    known.members.set(member, true);
  }

  /** {@link Attributed} */
  async #join({ head, joined, known }: Draft, member: string, role: Role): Promise<void> {
    known.roles.set(member, await joined.join(head._id, member, role));
    known.members.set(member, true);
  }

  /** {@link Retained} */
  async #release(draft: Draft, member: string, held: string | undefined): Promise<void> {
    if ((await draft.named.remove(member)) === "member") {
      draft.members -= 1;
      await draft.staged.removed(member);
      if (held !== undefined) draft.unwrapped.push({ key: held, member });
    }
    draft.known.members.set(member, false);
  }

  /** {@link Invited} */
  async join(
    ctx: MutationCtx,
    principal: string,
    join: Infer<ReturnType<typeof joinValidator>>,
  ): Promise<Infer<ReturnType<typeof joinedValidator>>> {
    const invite = await this.#token(join.token);
    const head = await ctx.db.get("keyrings", invite.keyring);
    if (head === null) throw refused(`no keyring of invite ${join.token}`);
    if (!(await this.#owns(principal, join.account)))
      throw refused(`a join for account ${join.account}, which is not the caller's`);
    if (invite.state === "void" || invite.state === "joined")
      throw refused(`invite ${join.token} is spent or voided`);
    if (invite.state !== "open") {
      if (invite.account !== join.account)
        throw refused(`invite ${join.token} holds another account's join`);
      return { root: head.root, invite: invite.invite };
    }
    if (!(await Keyrings.#proves(invite.key, join.proof, invite.invite, join.account)))
      throw refused(`a join of invite ${join.token} whose proof does not verify`);
    await ctx.db.patch("invites", invite._id, {
      state: "filed",
      account: join.account,
      user: principal,
    });
    return { root: head.root, invite: invite.invite };
  }

  /** {@link Invited} */
  async admit(ctx: MutationCtx, principal: string, table: string, row: string): Promise<boolean> {
    const head = await this.#newest(table, row);
    if (head === null) return false;
    let admitted = false;
    for await (const invite of ctx.db
      .query("invites")
      .withIndex("by_keyring_and_user_and_state", (q) =>
        q.eq("keyring", head._id).eq("user", principal).eq("state", "filed"),
      )) {
      await ctx.db.patch("invites", invite._id, { state: "admitted" });
      admitted = true;
    }
    return admitted;
  }

  /** docs/spec/sync/keys.yaml, Told */
  async names(table: string, row: string, user: string): Promise<boolean> {
    const head = await this.#newest(table, row);
    return head !== null && (await this.seats(user, head));
  }

  /** docs/spec/sync/remote.yaml, Keyrings */
  async read(
    { principal, key }: { principal: string; key: string },
    read: Infer<ReturnType<typeof keyringReadValidator>>,
  ): Promise<Value> {
    switch (read.kind) {
      case "entries": {
        const { root, from, count, via, token } = read.args;
        return await this.entries(principal, root, from, count, via, token);
      }
      case "wrap":
        return await this.wrap(principal, read.args.root, read.args.member);
      case "recipients": {
        const { root, key: wrapped, after, count, token } = read.args;
        return await this.recipients(principal, root, wrapped, after, count, token);
      }
      case "senders": {
        const { root, key: generation, after, count } = read.args;
        return await this.senders(principal, root, generation, after, count);
      }
      case "find":
        return await this.find(principal, read.args.name, read.args.user);
      case "published":
        return await this.published(key, read.args.name);
      case "escrow":
        return await this.escrow(principal, read.args.token);
      case "ring": {
        const { name, from, count, member } = read.args;
        return await this.ring(principal, name, from, count, member);
      }
    }
  }

  /** docs/spec/sync/sealer.yaml, Asked */
  async ring(
    principal: string,
    name: { table: string; row: string },
    from: number,
    count: number,
    member: string | undefined,
  ): Promise<Value> {
    const head = await this.#found(principal, name);
    if (head === undefined) return { roots: [] };
    const roots = [head.root];
    const key = Keyrings.key(head);
    const ring: Record<string, Value> = {
      roots,
      from,
      entries: await this.#log(head, from, count),
    };
    const refusals: Record<string, Value> = {};
    const part = async (name: string, read: () => Promise<Value>): Promise<void> => {
      try {
        ring[name] = await read();
      } catch (error) {
        if (!(error instanceof ConvexError)) throw error;
        refusals[name] = { message: error.message, data: error.data };
      }
    };
    if (member !== undefined) await part("wrap", () => this.#wrapTo(principal, head, member));
    if (key !== undefined) {
      await part("recipients", async () => ({
        key,
        ...(await this.#recipientsOf(head, key, "", count)),
      }));
      await part("senders", async () => ({
        key,
        records: await this.sendersOf(head, key, "", count),
      }));
      if (refusals["recipients"] !== undefined) refusals["key"] = key;
    }
    if (Object.keys(refusals).length > 0) ring["refusals"] = refusals;
    return ring;
  }

  /** {@link Requested} */
  async published(principal: string, name: string): Promise<{ public: ArrayBuffer } | null> {
    const held = await this.ctx.db
      .query("published")
      .withIndex("by_principal_and_name", (q) => q.eq("principal", principal).eq("name", name))
      .unique();
    return held === null ? null : { public: held.public };
  }

  /** {@link Invited} */
  async escrow(
    principal: string,
    token: string,
  ): Promise<Infer<ReturnType<typeof joinedValidator>> | null> {
    if (!TOKEN.test(token)) throw refused(`no invite ${token}`);
    const invite = await this.#registered(token);
    if (invite === null) return null;
    const head = await this.ctx.db.get("keyrings", invite.keyring);
    if (head === null) throw refused(`no keyring of invite ${token}`);
    const joined =
      invite.state === "joined" &&
      invite.user === principal &&
      (await this.#joined(principal, head));
    if (!joined && !Keyrings.#live(principal, invite))
      throw refused(`invite ${token} is spent, voided or holds another account's join`);
    const admitted = invite.state === "admitted";
    return {
      root: head.root,
      invite: invite.invite,
      ...(head.table === undefined ? {} : { table: head.table }),
      ...(head.row === undefined ? {} : { row: head.row }),
      ...(joined || admitted ? { admitted: true } : {}),
      ...(admitted && invite.escrow !== undefined ? { escrow: invite.escrow } : {}),
    };
  }

  async #token(token: string): Promise<Doc<"invites">> {
    const invite = TOKEN.test(token) ? await this.#registered(token) : null;
    if (invite === null) throw refused(`no invite ${token}`);
    return invite;
  }

  #registered(token: string): Promise<Doc<"invites"> | null> {
    return this.ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", token))
      .unique();
  }

  /** {@link Invited} */
  async #audience(root: string | undefined): Promise<Head> {
    const head = root === undefined ? null : await this.#head(root);
    if (head === null || head.user !== undefined) throw refused(DENIED);
    return head;
  }

  /** {@link Attributed} */
  async #invited(
    head: Head,
    op: Extract<Entry["body"]["op"], { op: "invited" }>,
    account: string,
  ): Promise<void> {
    const member = Hex.encode(op.member);
    if (account !== member) throw refused(`an \`Invited\` of ${member} signed for ${account}`);
    const invite = await this.ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) =>
        q.eq("keyring", head._id).eq("invite", Hex.encode(op.invite)),
      )
      .unique();
    if (invite?.state !== "admitted" || invite.account !== member)
      throw refused(`an \`Invited\` of ${member} under no admitted join`);
    if (!(await Keyrings.#proves(invite.key, op.proof.slice().buffer, invite.invite, member)))
      throw refused(`an \`Invited\` of ${member} whose proof does not verify`);
  }

  /** {@link Reappended} */
  async #reappended(
    head: Head,
    entry: Entry,
    reappended: number,
    named: Named,
  ): Promise<number | undefined> {
    const { from, op } = entry.body;
    if (from === undefined) return undefined;
    const old = head.succeeds === undefined ? null : await this.#head(head.succeeds);
    if (old === null) throw refused(`a re-appended entry in ${head.root}, which succeeds no log`);
    const stated = await this.#logged(head, 1);
    const succeeds = stated === undefined ? undefined : Keyrings.entry(stated.bytes).entry.body.op;
    if (succeeds?.op !== "succeeds" || from.length <= succeeds.length || from.length <= reappended)
      throw refused(`a re-append of entry ${from.length} of ${old.root} out of place`);
    const cursor = Math.max(succeeds.length, reappended);
    const logged = new Named(this.ctx, old, false);
    for (let at = cursor; ;) {
      const candidate = await this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_removed_and_at", (q) =>
          q
            .eq("keyring", old._id)
            .eq("removed", true)
            .gte("at", at)
            .lt("at", from.length - 1),
        )
        .first();
      if (candidate === null) break;
      const row = candidate.staged === undefined ? candidate : await logged.row(candidate.at);
      if (
        row?.removed === true &&
        row.member !== undefined &&
        (await named.seat(row.member)) !== undefined
      )
        throw refused(
          `a re-append of entry ${from.length} of ${old.root} past its \`Remove\` of ${row.member} at ${row.at + 1}, which ${head.root} names`,
        );
      at = candidate.at + 1;
    }
    const held = await this.#logged(old, from.length - 1);
    const original = held === undefined ? undefined : Keyrings.entry(held.bytes);
    if (original === undefined || original.digest !== Hex.encode(from.tip))
      throw refused(`a re-append naming no entry ${from.length} of ${old.root}`);
    const was = original.entry.body.op;
    const same = (left: Uint8Array, right: Uint8Array) => Hex.encode(left) === Hex.encode(right);
    const carried =
      (op.op === "add" &&
        ((was.op === "add" &&
          was.member.kind === op.member.kind &&
          same(was.member.key, op.member.key)) ||
          (was.op === "invited" &&
            op.member.kind === "account" &&
            same(was.member, op.member.key)))) ||
      (op.op === "remove" &&
        was.op === "remove" &&
        was.member.kind === op.member.kind &&
        same(was.member.key, op.member.key)) ||
      (op.op === "key" && was.op === "key") ||
      (op.op === "invite" &&
        was.op === "invite" &&
        same(was.key, op.key) &&
        was.recipient.suite === op.recipient.suite &&
        same(was.recipient.key, op.recipient.key));
    if (!carried)
      throw refused(`a re-append of entry ${from.length} of ${old.root} as another \`${op.op}\``);
    return from.length;
  }

  /** {@link Reappended} */
  async #moved(ctx: MutationCtx, head: Head, digest: string, at: number): Promise<void> {
    const old = head.succeeds === undefined ? null : await this.#head(head.succeeds);
    const invite =
      old === null
        ? null
        : await ctx.db
            .query("invites")
            .withIndex("by_keyring_and_invite", (q) =>
              q.eq("keyring", old._id).eq("invite", digest),
            )
            .unique();
    if (invite === null || invite.state === "void" || invite.state === "joined")
      throw refused(`a re-append of invite ${digest}, which is not live`);
    await ctx.db.patch("invites", invite._id, { keyring: head._id, at });
  }

  /** {@link Invited} */
  async #invite(
    ctx: MutationCtx,
    head: Head,
    call: Append,
    entry: {
      at: number;
      digest: string;
      op: Extract<Entry["body"]["op"], { op: "invite" }>;
      key: string | undefined;
    },
  ): Promise<void> {
    const registered = call.invite;
    if (registered === undefined || !TOKEN.test(registered.token))
      throw refused("an `Invite` registering no token");
    const { escrow } = registered;
    if (
      (escrow === undefined) !== (entry.key === undefined) ||
      (escrow !== undefined && escrow.key !== entry.key)
    )
      throw refused(`an \`Invite\` of ${head.root} escrowing other than its newest generation`);
    if (escrow !== undefined) Keyrings.decoded(escrow.bytes, readWrap, "an escrow");
    const taken = await ctx.db
      .query("invites")
      .withIndex("by_token", (q) => q.eq("token", registered.token))
      .first();
    if (taken !== null) throw refused(`a second invite of token ${registered.token}`);
    await ctx.db.insert("invites", {
      keyring: head._id,
      invite: entry.digest,
      at: entry.at,
      key: Hex.encode(entry.op.key),
      token: registered.token,
      ...(escrow === undefined ? {} : { escrow }),
      state: "open",
    });
  }

  /** {@link Invited} */
  async #escrow(
    ctx: MutationCtx,
    head: Head,
    keyed: string,
    escrow: Infer<ReturnType<typeof escrowValidator>>,
  ): Promise<void> {
    if (escrow.key !== keyed)
      throw refused(`an escrow of ${head.root} other than the generation its call keys`);
    Keyrings.decoded(escrow.bytes, readWrap, "an escrow");
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) =>
        q.eq("keyring", head._id).eq("invite", escrow.invite),
      )
      .unique();
    if (invite === null) throw refused(`an escrow of no invite ${escrow.invite} of ${head.root}`);
    if (invite.state === "void" || invite.state === "joined") return;
    await ctx.db.patch("invites", invite._id, {
      escrow: { key: escrow.key, bytes: escrow.bytes },
    });
  }

  /** {@link Invited} */
  async #spent(ctx: MutationCtx, head: Head, digest: string): Promise<void> {
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) => q.eq("keyring", head._id).eq("invite", digest))
      .unique();
    if (invite !== null) await ctx.db.patch("invites", invite._id, { state: "joined" });
  }

  /** {@link Invited} */
  async #void(ctx: MutationCtx, keyring: Id<"keyrings">): Promise<void> {
    for (const state of ["open", "filed", "admitted"] as const)
      for await (const invite of ctx.db
        .query("invites")
        .withIndex("by_keyring_and_state", (q) => q.eq("keyring", keyring).eq("state", state)))
        await ctx.db.patch("invites", invite._id, { state: "void" });
  }

  /** {@link Staging} */
  async #stage(
    head: Head,
    call: Append,
    stage: Infer<ReturnType<typeof stageValidator>>,
    held: { known: Known; joined: Joined; named: Named; staged: Staged },
  ): Promise<void> {
    const device = Hex.decode(stage.device);
    const signs =
      device?.length === 32
        ? await this.#signs(head, call.principal, device, held.known, held.joined)
        : undefined;
    if (signs === undefined)
      throw refused(`a staging of keyring ${head.root} by no device the caller signs as`);
    const removes: Signed[] = [];
    for (const bytes of stage.entries) {
      const signed = Keyrings.entry(bytes);
      const { anchor, signer } = signed.entry.body;
      if (
        Hex.encode(signer) !== stage.device ||
        !(await Keyrings.#verifies(new Uint8Array(bytes), signer))
      )
        throw refused("a staged entry its stager's device does not sign");
      if (anchor === undefined || !(await this.#anchors(signs, anchor, held.known)))
        throw refused(`a staged entry anchored where account ${signs.root} holds no such entry`);
      removes.push(signed);
    }
    await held.staged.stage(
      stage.key,
      stage.device,
      signs.root,
      call.wraps.filter((wrap) => wrap.key === stage.key),
      removes,
    );
  }

  /** {@link Succeeded} */
  async #first(ctx: MutationCtx, head: Head): Promise<Array<Id<"keyrings">>> {
    const { table, row } = head;
    if (table === undefined || row === undefined) return [];
    if (head.succeeds === undefined) {
      if ((await this.#newest(table, row)) !== null)
        throw refused(`row ${row} of ${table} has a keyring`);
    } else {
      const succeeded = await this.#head(head.succeeds);
      if (succeeded === null) throw refused(`no keyring ${head.succeeds} to succeed`);
      if (succeeded.status.kind === "succeeded")
        throw refused(`keyring ${succeeded.root} is succeeded by ${succeeded.status.successor}`);
      if (succeeded.status.kind !== "keyed")
        throw refused(`a successor of no keyed root of row ${row}`);
      await ctx.db.patch("keyrings", succeeded._id, {
        status: { kind: "succeeded", key: succeeded.status.key, successor: head.root },
      });
    }
    const others = await ctx.db
      .query("keyrings")
      .withIndex("by_table_and_row_and_status", (q) =>
        q.eq("table", table).eq("row", row).eq("status.kind", "staged"),
      )
      .collect();
    const outrun = others.filter(
      (other) => other._id !== head._id && other.succeeds === head.succeeds,
    );
    for (const other of outrun)
      await ctx.db.patch("keyrings", other._id, { status: { kind: "reaped" } });
    return outrun.map((other) => other._id);
  }

  /** {@link Retained} */
  async #present(
    head: Head,
    key: string | undefined,
    wraps: Array<Infer<ReturnType<typeof wrapValidator>>>,
    known: Known,
    joined: Joined,
  ): Promise<Array<Infer<ReturnType<typeof wrapValidator>>>> {
    const present = [];
    for (const wrap of wraps) {
      if (wrap.key !== key) {
        present.push(wrap);
        continue;
      }
      const member = Hex.decode(wrap.member);
      if (member !== undefined && (await this.#holds(head, Hex.encode(member), known, joined)))
        present.push(wrap);
    }
    return present;
  }

  /** {@link Appended} */
  async entries(
    principal: string,
    root: string,
    from: number,
    count: number,
    via: string | undefined,
    token?: string,
  ): Promise<Infer<ReturnType<typeof entriesValidator>>> {
    return await this.#log(
      await this.#reader(principal, root, via, token, { from, count }),
      from,
      count,
    );
  }

  /** {@link Appended} */
  async #log(
    head: Head,
    from: number,
    count: number,
  ): Promise<Infer<ReturnType<typeof entriesValidator>>> {
    return {
      length: head.length,
      ...(head.status.kind === "succeeded" ? { successor: head.status.successor } : {}),
      entries: await this.#page(new Named(this.ctx, head, false), { from, count }, head.length),
    };
  }

  /** {@link Retained} */
  async recipients(
    principal: string,
    root: string,
    key: string,
    after: string,
    count: number,
    token?: string,
  ): Promise<Infer<ReturnType<typeof recipientsValidator>>> {
    return await this.#recipientsOf(
      await this.#readable(principal, root, token),
      key,
      after,
      count,
    );
  }

  /** {@link Retained} */
  async #recipientsOf(
    head: Head,
    key: string,
    after: string,
    count: number,
  ): Promise<Infer<ReturnType<typeof recipientsValidator>>> {
    const logged = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", head._id).eq("key", key))
      .first();
    if (logged === null) throw refused(`no generation ${key} in keyring ${head.root}`);
    const rows = await this.ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_filed_and_member", (q) =>
        q.eq("keyring", head._id).eq("key", key).eq("filed", true).gt("member", after),
      )
      .take(count + 1);
    return {
      recipients: rows
        .slice(0, count)
        .map(({ kind, member, recipient }) => ({ kind, member, recipient })),
      done: rows.length <= count,
    };
  }

  /** {@link Retained} */
  async wrap(
    principal: string,
    root: string,
    member: string,
  ): Promise<{ key: string; recipient: ArrayBuffer; bytes: ArrayBuffer } | null> {
    return await this.#wrapTo(principal, await this.#member(principal, root), member);
  }

  /** {@link Retained} */
  async #wrapTo(
    principal: string,
    head: Head,
    member: string,
  ): Promise<{ key: string; recipient: ArrayBuffer; bytes: ArrayBuffer } | null> {
    if (head.user === undefined && !(await this.#owns(principal, member)))
      throw refused(`a wrap of keyring ${head.root} to a member not the caller's`);
    const key = Keyrings.key(head);
    if (key === undefined) return null;
    const wrap = await this.ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) =>
        q.eq("keyring", head._id).eq("key", key).eq("member", member),
      )
      .unique();
    return wrap === null ? null : { key, recipient: wrap.recipient, bytes: wrap.bytes };
  }

  /** {@link Sender} */
  async senders(
    principal: string,
    root: string,
    key: string,
    after: string,
    count: number,
  ): Promise<Array<{ sender: string; bytes: ArrayBuffer }>> {
    return await this.sendersOf(await this.#member(principal, root), key, after, count);
  }

  /** {@link Sender} */
  async sendersOf(
    head: Head,
    key: string,
    after: string,
    count: number,
  ): Promise<Array<{ sender: string; bytes: ArrayBuffer }>> {
    const handle = after.slice(0, HANDLE_DIGITS);
    const rows = await this.ctx.db
      .query("senders")
      .withIndex("by_keyring_and_key_and_sender", (q) =>
        q
          .eq("keyring", head._id)
          .eq("key", key)
          .gt("sender", after)
          .lte("sender", handle.padEnd(SENDER_DIGITS, "f")),
      )
      .take(count);
    return rows.map(({ sender, bytes }) => ({ sender, bytes }));
  }

  /** {@link Homes}, {@link Paged} */
  async homes(
    principal: string,
    root: string,
    keys: readonly string[],
  ): Promise<Array<{ key: string; relay?: string }>> {
    const { head, seat, named } = await this.#admitted(principal, root);
    if (head.user !== undefined || seat !== "member") throw refused(DENIED);
    const homes: Array<{ key: string; relay?: string }> = [];
    for (const key of new Set(keys)) {
      const listed = await this.ctx.db
        .query("directory")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (listed === null) continue;
      for await (const account of this.#seating(key)) {
        if (!(await named.holds(account.root))) continue;
        homes.push(listed.relay === undefined ? { key } : { key, relay: listed.relay });
        break;
      }
    }
    return homes;
  }

  /** {@link Succeeded} */
  async find(
    principal: string,
    name: { table: string; row: string } | undefined,
    user: string | undefined,
  ): Promise<string[]> {
    if (name === undefined) {
      const roots: string[] = [];
      for await (const account of this.#accounts(user ?? principal).order("desc"))
        roots.push(account.root);
      return roots;
    }
    const head = await this.#found(principal, name);
    return head === undefined ? [] : [head.root];
  }

  /** {@link Succeeded} */
  async #found(principal: string, name: { table: string; row: string }): Promise<Head | undefined> {
    const head = await this.#newest(name.table, name.row);
    return head !== null && (await this.#seat(principal, head)) !== undefined ? head : undefined;
  }

  /** {@link Rooted} */
  async rooted(table: string, row: string): Promise<"keyed" | "keyless" | "unrooted"> {
    return await new Roots(this.ctx.db).rooted(table, row);
  }

  /** {@link Succeeded}, {@link Hosted} */
  async #newest(table: string, row: string): Promise<Head | null> {
    // docs/spec/fields/sealed.yaml, Audience
    return (
      (await new Roots(this.ctx.db).status(table, row, "keyed")) ??
      (await new Roots(this.ctx.db).status(table, row, "keyless"))
    );
  }

  /** {@link Succeeded} */
  async #root(
    ctx: MutationCtx,
    call: Append,
    entry: Entry,
    digest: string,
    borne: boolean,
  ): Promise<Head> {
    const { op, prev } = entry.body;
    if (op.op !== "root" || Hex.encode(prev) !== ZERO) throw refused("a root after another entry");
    const root = digest;
    if (call.root !== undefined && call.root !== root)
      throw refused(`a root that is not ${call.root}`);
    const { name, member } = op;
    let succeeds: string | undefined;
    if (name.kind === "account") {
      if (name.user !== call.principal) throw refused(DENIED);
      const held = await this.#head(root);
      if (held?.user === name.user) return held;
      const newest = await this.#accounts(name.user).order("desc").first();
      if (held === null && newest?.root !== call.replaces)
        throw hostedError(
          "EMBEDDED_UNHELD",
          `an account root replacing ${call.replaces ?? "none"} where ${newest?.root ?? "none"} is its user's newest`,
        );
    } else {
      if (member.kind !== "account" || !(await this.#owns(call.principal, Hex.encode(member.key))))
        throw refused(DENIED);
      // docs/spec/sync/keys.yaml, Borne; docs/spec/fields/sealed.yaml, Looked
      if (
        call.unlineaged === true ||
        (!borne && (!name.keyed || (await this.rooted(name.table, name.row)) === "unrooted")) ||
        (!name.keyed && (await this.rooted(name.table, name.row)) !== "unrooted")
      )
        throw refused(DENIED);
      const newest = await this.#newest(name.table, name.row);
      if (newest !== null) {
        const second = call.entries[1];
        const op = second === undefined ? undefined : Keyrings.entry(second).entry.body.op;
        if (op?.op !== "succeeds" || !(await this.#joined(call.principal, newest)))
          throw refused(DENIED);
        const named = Hex.encode(op.root);
        if (named !== newest.root) {
          const other = await this.#head(named);
          if (other?.table !== name.table || other.row !== name.row) throw refused(DENIED);
          return newest;
        }
        await this.#succeeds(newest, op);
        succeeds = newest.root;
      } else if (call.entries[1] !== undefined) {
        const op = Keyrings.entry(call.entries[1]).entry.body.op;
        if (op.op === "succeeds") throw refused(DENIED);
      }
    }
    if ((await this.#head(root)) !== null) throw refused(`keyring ${root} exists`);
    const id = await ctx.db.insert("keyrings", {
      root,
      ...(name.kind === "account"
        ? { user: name.user }
        : {
            table: name.table,
            row: name.row,
            members: 0,
            ...(succeeds === undefined ? {} : { succeeds }),
          }),
      head: ZERO,
      length: 0,
      generations: 0,
      removals: 0,
      // docs/spec/fields/sealed.yaml, Audience
      status: name.kind === "row" && !name.keyed ? { kind: "keyless" } : { kind: "staged" },
    });
    if (name.kind === "account")
      await ctx.db.insert("accounts", { user: name.user, root, keyring: id });
    const head = await ctx.db.get("keyrings", id);
    if (head === null) throw refused(`keyring ${root} was not written`);
    return head;
  }

  /** {@link Succeeded} */
  async #succeeds(head: Head, op: Extract<Op, { op: "succeeds" }>): Promise<void> {
    const before = head.succeeds === undefined ? undefined : await this.#logged(head, 1);
    const stated = before === undefined ? undefined : Keyrings.entry(before.bytes).entry.body.op;
    const { successions, generations } =
      stated?.op === "succeeds" ? stated : { successions: 0, generations: 0 };
    const at =
      op.length >= 1 && op.length <= head.length
        ? await this.#logged(head, op.length - 1)
        : undefined;
    const tip = at === undefined ? undefined : Keyrings.entry(at.bytes).digest;
    const root = Hex.encode(op.root);
    if (op.successions !== successions + 1)
      throw refused(
        `a successor of ${root} stating ${op.successions} successions, not ${successions + 1}`,
      );
    if (at === undefined || tip !== Hex.encode(op.tip))
      throw refused(`a successor of ${root} stating a length and tip its log does not hold`);
    if (op.generations !== generations + at.generations)
      throw refused(
        `a successor of ${root} stating ${op.generations} generations, not ${generations + at.generations}`,
      );
  }

  /** {@link Succeeded} */
  async #prefix(head: Head): Promise<{ old: Head; length: number; logged: Named }> {
    const held = this.#prefixes.get(head._id);
    if (held !== undefined) return held;
    const old = head.succeeds === undefined ? null : await this.#head(head.succeeds);
    const stated = await this.#logged(head, 1);
    const op = stated === undefined ? undefined : Keyrings.entry(stated.bytes).entry.body.op;
    if (old === null || op?.op !== "succeeds")
      throw refused(`keyring ${head.root} states no log it succeeds`);
    const prefix = { old, length: op.length, logged: new Named(this.ctx, old, false) };
    this.#prefixes.set(head._id, prefix);
    return prefix;
  }

  /** {@link Succeeded} */
  async #named(
    { logged, length }: { logged: Named; length: number },
    member: string,
  ): Promise<boolean> {
    return (await logged.standing(member, length))?.seat === "member";
  }

  /** {@link Succeeded} */
  async #derived(head: Head, named: Named, members: number): Promise<void> {
    const prefix = await this.#prefix(head);
    const { old, length, logged } = prefix;
    const rooted = await this.#logged(head, 0);
    const root = rooted === undefined ? undefined : Keyrings.entry(rooted.bytes).entry.body.op;
    if (root?.op !== "root" || !(await this.#named(prefix, Hex.encode(root.member.key))))
      throw refused(`a successor of ${old.root} rooted by an account it did not name at ${length}`);
    const touched = new Set<string>();
    const signers = new Set<string>();
    for await (const row of logged.rows(length, old.length)) {
      const { op, signer } = Keyrings.entry(row.bytes).entry.body;
      signers.add(Hex.encode(signer));
      const sealer = row.sealer === true || (op.op === "remove" && op.member.kind === "sealer");
      if (row.member !== undefined && !sealer) touched.add(row.member);
    }
    let count = old.members ?? 0;
    for (const member of touched) {
      if (await this.#named(prefix, member)) count += 1;
      if (await logged.holds(member)) count -= 1;
    }
    const left = new Set<string>();
    for (const signer of signers)
      for await (const account of this.#seating(signer)) {
        if (
          !left.has(account.root) &&
          !(await named.holds(account.root)) &&
          (await this.#named(prefix, account.root))
        )
          left.add(account.root);
      }
    if (members + left.size !== count)
      throw refused(
        `a successor of ${old.root} naming ${members} of the ${count} members it named at ${length}, ${left.size} of them signers past it`,
      );
  }

  /** {@link Staging} */
  async #logged(head: Head, at: number): Promise<Doc<"entries"> | undefined> {
    return await new Named(this.ctx, head, false).row(at);
  }

  /** {@link Resealed} */
  async seats(principal: string, head: Head): Promise<boolean> {
    return (await this.#seat(principal, head)) === "member";
  }

  /** {@link Resealed}, {@link Succeeded} */
  async newest(head: Head): Promise<number> {
    const first = head.succeeds === undefined ? undefined : await this.#logged(head, 1);
    const stated = first === undefined ? undefined : Keyrings.entry(first.bytes).entry.body.op;
    return (stated?.op === "succeeds" ? stated.generations : 0) + head.generations - 1;
  }

  async #member(principal: string, root: string | undefined): Promise<Head> {
    return (await this.#admitted(principal, root)).head;
  }

  /** {@link Sealer} */
  async #admitted(
    principal: string,
    root: string | undefined,
  ): Promise<{ head: Head; seat: Seat; named: Named }> {
    const { head, seat, named } = await this.#stood(principal, root, refused);
    if (seat === undefined) throw refused(DENIED);
    return { head, seat, named };
  }

  /** {@link Appended} */
  async #stood(
    principal: string,
    root: string | undefined,
    refuse: Refuse,
  ): Promise<{ head: Head; seat: Seat | undefined; named: Named }> {
    const head = root === undefined ? null : await this.#head(root);
    if (head === null) throw refuse(DENIED);
    const named = new Named(this.ctx, head, false);
    return { head, seat: await this.#seat(principal, head, named), named };
  }

  /** {@link Invited} */
  async #reader(
    principal: string,
    root: string,
    via: string | undefined,
    token: string | undefined,
    page: { from: number; count: number },
  ): Promise<Head> {
    if (via === undefined) {
      const head = await this.#head(root);
      if (head === null) throw refused(DENIED);
      if (head.user !== undefined || (await this.#opens(principal, head, token))) return head;
      const named = new Named(this.ctx, head, false);
      if ((await this.#seat(principal, head, named)) === undefined)
        throw await this.#departed(principal, named, page);
      return head;
    }
    const audience = await this.#through(principal, via, token);
    const head = await this.#head(root);
    const named =
      head === null
        ? null
        : await this.ctx.db
            .query("entries")
            .withIndex("by_keyring_and_member_and_staged_and_at", (q) =>
              q.eq("keyring", audience._id).eq("member", root).eq("staged", undefined),
            )
            .first();
    if (head === null || named === null)
      throw refused(`keyring ${via} never named account ${root}`);
    return head;
  }

  /** {@link Appended} */
  async #through(principal: string, via: string, token: string | undefined): Promise<Head> {
    const head = await this.#head(via);
    if (head === null) throw refused(DENIED);
    if (await this.#opens(principal, head, token)) return head;
    const named = new Named(this.ctx, head, false);
    if (
      (await this.#seat(principal, head, named)) === undefined &&
      (await this.#removal(principal, named)) === undefined
    )
      throw refused(DENIED);
    return head;
  }

  /** {@link Appended} */
  async #removal(principal: string, named: Named): Promise<number | undefined> {
    let removal: number | undefined;
    for await (const account of this.#accounts(principal)) {
      const departed = await named.departed(account.root);
      if (departed !== undefined) removal = Math.max(removal ?? departed, departed);
    }
    return removal;
  }

  /** {@link Appended} */
  async #departed(
    principal: string,
    named: Named,
    { from, count }: { from: number; count: number },
  ) {
    const removal = await this.#removal(principal, named);
    if (removal === undefined) return refused(DENIED);
    const entries = await this.#page(named, { from, count }, removal + 1);
    return removedRefused(DENIED, { length: removal + 1, entries });
  }

  /** {@link Appended} */
  async #page(
    named: Named,
    { from, count }: { from: number; count: number },
    end: number,
  ): Promise<Array<Infer<ReturnType<typeof entryValidator>>>> {
    const entries: Array<Infer<ReturnType<typeof entryValidator>>> = [];
    for await (const row of named.rows(from, end)) {
      if (entries.length === count) break;
      entries.push({ at: row.at, bytes: row.bytes });
    }
    return entries;
  }

  /** {@link Invited} */
  async #readable(principal: string, root: string, token: string | undefined): Promise<Head> {
    const head = await this.#head(root);
    if (head !== null && (await this.#opens(principal, head, token))) return head;
    return this.#member(principal, root);
  }

  /** {@link Invited} */
  async #opens(principal: string, head: Head, token: string | undefined): Promise<boolean> {
    if (token === undefined || !TOKEN.test(token)) return false;
    const invite = await this.#registered(token);
    return invite !== null && invite.keyring === head._id && Keyrings.#live(principal, invite);
  }

  /** {@link Invited} */
  static #live(principal: string, invite: Doc<"invites">): boolean {
    switch (invite.state) {
      case "open":
        return true;
      case "filed":
      case "admitted":
        return invite.user === principal;
      case "joined":
      case "void":
        return false;
    }
  }

  /** {@link NamedLaw} */
  async seated(principal: string, table: string, row: string): Promise<Seat | undefined> {
    const head = await new Roots(this.ctx.db).status(table, row, "keyed");
    return head === null ? undefined : await this.#seat(principal, head);
  }

  async #joined(principal: string, head: Head): Promise<boolean> {
    return (await this.#seat(principal, head)) === "member";
  }

  /** {@link Sealer} */
  async #seat(
    principal: string,
    head: Head,
    named = new Named(this.ctx, head, false),
  ): Promise<Seat | undefined> {
    if (head.user !== undefined) return head.user === principal ? "member" : undefined;
    let seat: Seat | undefined;
    for await (const account of this.#accounts(principal)) {
      const held = await named.seat(account.root);
      if (held === "member") return held;
      seat ??= held;
    }
    return seat;
  }

  /** {@link Paged} */
  async #holds(head: Head, member: string, known: Known, joined: Joined): Promise<boolean> {
    const moved = known.members.get(member);
    if (moved !== undefined) return moved;
    const held = await joined.holds(head._id, member);
    known.members.set(member, held);
    return held;
  }

  async #added(keyring: Id<"keyrings">, member: Uint8Array): Promise<Role | undefined> {
    const seat = await this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_member", (q) =>
        q.eq("keyring", keyring).eq("member", Hex.encode(member)),
      )
      .first();
    return seat?.joined === true ? seat.role : undefined;
  }

  /** {@link Headed} */
  #accounts(user: string) {
    return this.ctx.db.query("accounts").withIndex("by_user", (q) => q.eq("user", user));
  }

  /** {@link Headed} */
  async *#seating(member: string) {
    for await (const seat of this.ctx.db
      .query("seats")
      .withIndex("by_member_and_joined", (q) => q.eq("member", member).eq("joined", true))) {
      const account = await this.ctx.db
        .query("accounts")
        .withIndex("by_keyring", (q) => q.eq("keyring", seat.keyring))
        .unique();
      if (account !== null) yield account;
    }
  }

  /** {@link Attributed} */
  async #signs(
    head: Head,
    principal: string,
    signer: Uint8Array,
    known: Known,
    joined: Joined,
  ): Promise<Head | undefined> {
    const device = Hex.encode(signer);
    if (head.user !== undefined)
      return (await this.#role(head, device, known, joined)) === undefined ? undefined : head;
    if (known.signers.has(device)) return known.signers.get(device);
    let signs: Head | undefined;
    for await (const account of this.#accounts(principal))
      if ((await this.#added(account.keyring, signer)) === "device") {
        signs = (await this.ctx.db.get("keyrings", account.keyring)) ?? undefined;
        break;
      }
    known.signers.set(device, signs);
    return signs;
  }

  async #role(head: Head, member: string, known: Known, joined: Joined): Promise<Role | undefined> {
    if (known.roles.has(member)) return known.roles.get(member);
    const role = await joined.role(head._id, member);
    known.roles.set(member, role);
    known.members.set(member, role !== undefined);
    return role;
  }

  /** {@link Attributed} */
  static #permits(
    this: void,
    role: Role | undefined,
    op: Entry["body"]["op"],
    signer: Uint8Array,
    removed: Role | undefined,
  ): boolean {
    const removes = (kind: Member["kind"]) =>
      op.op === "remove" &&
      op.member.kind === kind &&
      (removed === kind || (kind === "link" && removed === "spent"));
    const added = (kind: Member["kind"]) =>
      op.op === "add" &&
      op.member.kind === kind &&
      op.recipient === undefined &&
      op.via.length === 0 &&
      op.public !== undefined;
    switch (role) {
      case "device":
        return (
          added("recovery") ||
          removes("device") ||
          removes("link") ||
          op.op === "linked" ||
          op.op === "approved" ||
          op.op === "labeled" ||
          op.op === "key" ||
          op.op === "pin" ||
          op.op === "joined"
        );
      case "link":
        return added("device");
      case "recovery":
        return (
          (op.op === "reset" && Hex.encode(op.keep) !== Hex.encode(signer)) ||
          (op.op === "remove" &&
            removes("recovery") &&
            Hex.encode(op.member.key) === Hex.encode(signer))
        );
      case "spent":
      case undefined:
        return false;
    }
  }

  /** {@link Hosted} {@link Generation} */
  async #opened(head: Head): Promise<Entry> {
    const row = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", head._id).eq("at", 0))
      .unique();
    if (row === null) throw refused(`keyring ${head.root} holds no root`);
    return Keyrings.entry(row.bytes).entry;
  }

  /** {@link Generation} */
  static #keyless(this: void, root: Entry): boolean {
    const { op } = root.body;
    return op.op === "root" && op.name.kind === "row" && !op.name.keyed;
  }

  /** {@link Attributed} */
  async #rooted(head: Head, member: Member, signer: Uint8Array): Promise<Head | undefined> {
    if (head.user !== undefined)
      return member.kind === "device" && Hex.encode(member.key) === Hex.encode(signer)
        ? head
        : undefined;
    const account = await this.#head(Hex.encode(member.key));
    return account !== null && (await this.#added(account._id, signer)) === "device"
      ? account
      : undefined;
  }

  /** {@link Anchored} */
  async #anchors(account: Head, anchor: Anchor, known: Known): Promise<boolean> {
    const tip = Hex.encode(anchor.tip);
    if (anchor.length < 1 || anchor.length > account.length) return false;
    if (anchor.length === account.length) return tip === account.head;
    const key = `${account.root}:${anchor.length}:${tip}`;
    const held = known.anchors.get(key);
    if (held !== undefined) return held;
    const row = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) =>
        q.eq("keyring", account._id).eq("at", anchor.length - 1),
      )
      .unique();
    const anchors =
      row !== null &&
      Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(row.bytes)).finish()) === tip;
    known.anchors.set(key, anchors);
    return anchors;
  }

  async #owns(principal: string, root: string): Promise<boolean> {
    return (await this.#head(root))?.user === principal;
  }

  async #head(root: string): Promise<Head | null> {
    return this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", root))
      .unique();
  }

  /** {@link Retained} */
  async #drop(ctx: MutationCtx, keyring: Id<"keyrings">, key: string): Promise<void> {
    for await (const wrap of ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) => q.eq("keyring", keyring).eq("key", key)))
      await ctx.db.delete("wraps", wrap._id);
  }

  /** {@link Retained} */
  async #wrap(
    ctx: MutationCtx,
    head: Head,
    { key, generations }: { key: string | undefined; generations: number },
    wrap: Infer<ReturnType<typeof wrapValidator>>,
    known: Known,
  ): Promise<void> {
    if (wrap.key !== key) throw refused(`a wrap of a generation not the newest of ${head.root}`);
    if (wrap.filed === true)
      throw refused(`a filed wrap of ${head.root} outside its generation's staging`);
    Keyrings.decoded(wrap.bytes, readWrap, "a wrap");
    if (Hex.decode(wrap.member)?.length !== 32 || wrap.recipient.byteLength !== 32)
      throw refused("a wrap's member or recipient is not 32 bytes");
    const second = known.fresh.has(wrap.key)
      ? known.wrapped.has(wrap.member)
      : (await ctx.db
          .query("wraps")
          .withIndex("by_keyring_and_key_and_member", (q) =>
            q.eq("keyring", head._id).eq("key", wrap.key).eq("member", wrap.member),
          )
          .unique()) !== null;
    if (second) throw refused(`a second wrap to ${wrap.member} of ${head.root}`);
    known.wrapped.add(wrap.member);
    await ctx.db.insert("wraps", { keyring: head._id, ...wrap, generations });
  }

  async #filed(
    ctx: MutationCtx,
    { principal: user, senders }: Pick<Append, "principal" | "senders">,
    { table, row }: Head,
  ): Promise<void> {
    if (table === undefined || row === undefined || senders.length === 0) return;
    const seated = (await this.seated(user, table, row)) !== undefined;
    for (const handle of Keyrings.#handles(senders))
      await Filings.file(ctx.db, { user, handle, table, row, seated });
  }

  /** {@link Filed} */
  async #refiled(
    { principal: user, senders }: Pick<Append, "principal" | "senders">,
    { _id: keyring, table, row }: Head,
  ): Promise<boolean> {
    if (table === undefined || row === undefined) return false;
    const filings = new Filings(this.ctx.db);
    for (const handle of Keyrings.#handles(senders))
      if ((await filings.held({ user, handle, table, row })) === null) return false;
    for (const sender of senders) {
      const held = await this.#record(keyring, sender);
      if (held === null || !Keyrings.#same(held, sender)) return false;
    }
    return true;
  }

  static #handles(senders: Append["senders"]): Set<string> {
    return new Set(senders.map(({ sender }) => sender.slice(0, HANDLE_DIGITS)));
  }

  static #same(held: Doc<"senders">, sender: Append["senders"][number]): boolean {
    return Hex.encode(held.bytes) === Hex.encode(sender.bytes);
  }

  async #record(
    keyring: Id<"keyrings">,
    { key, sender }: Append["senders"][number],
  ): Promise<Doc<"senders"> | null> {
    return await this.ctx.db
      .query("senders")
      .withIndex("by_keyring_and_key_and_sender", (q) =>
        q.eq("keyring", keyring).eq("key", key).eq("sender", sender),
      )
      .unique();
  }

  async #sender(
    ctx: MutationCtx,
    keyring: Id<"keyrings">,
    sender: Infer<ReturnType<typeof senderValidator>>,
    refuse: Refuse,
  ): Promise<void> {
    if (!SENDER_ID.test(sender.sender)) throw refuse(`a sender record under no sender id`);
    Keyrings.decoded(sender.bytes, readSender, "a sender record", refuse);
    const generation = await ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", sender.key))
      .first();
    if (generation === null) throw refuse(`a sender record of no generation ${sender.key}`);
    const held = await this.#record(keyring, sender);
    if (held === null) {
      await ctx.db.insert("senders", { keyring, ...sender });
      return;
    }
    // docs/spec/sync/keys.yaml, Declined
    if (!Keyrings.#same(held, sender)) throw refuse(`a second sender record ${sender.sender}`);
  }

  /** {@link Sealer} */
  /** {@link Retained} */
  static key(this: void, head: Head): string | undefined {
    return head.status.kind === "keyed" || head.status.kind === "succeeded"
      ? head.status.key
      : undefined;
  }

  static #seated(this: void, member: Member): Seat {
    return member.kind === "sealer" ? "sealer" : "member";
  }

  /** docs/spec/sync/keys.yaml, Readded */
  static #readded(this: void, entries: Array<{ entry: Entry }>): Set<string> {
    const removed = new Set<string>();
    const again = new Set<string>();
    for (const { entry } of entries) {
      const { op } = entry.body;
      if (op.op === "remove") removed.add(Hex.encode(op.member.key));
      else if (op.op === "add" && removed.has(Hex.encode(op.member.key)))
        again.add(Hex.encode(op.member.key));
    }
    return again;
  }

  /** {@link Strict} */
  static async #verifies(
    this: void,
    bytes: Uint8Array<ArrayBuffer>,
    named: Uint8Array,
  ): Promise<boolean> {
    const body = bytes.subarray(0, bytes.length - SIGNATURE);
    const signature = bytes.slice(bytes.length - SIGNATURE);
    const signer = named.slice();
    if (Keyrings.#small(signer) || Keyrings.#small(signature.subarray(0, 32))) return false;
    const message = new Uint8Array(SIGNED_ENTRY.length + body.length);
    message.set(SIGNED_ENTRY);
    message.set(body, SIGNED_ENTRY.length);
    const ed25519 = { name: "Ed25519" } as const;
    try {
      const key = await crypto.subtle.importKey("raw", signer, ed25519, false, ["verify"]);
      return await crypto.subtle.verify(ed25519, key, signature, message);
    } catch {
      // {@link Strict}
      return false;
    }
  }

  /** {@link Invited}, {@link Strict} */
  static async #proves(
    this: void,
    key: string,
    proof: ArrayBuffer,
    invite: string,
    account: string,
  ): Promise<boolean> {
    const signer = Hex.decode(key);
    const digest = Hex.decode(invite);
    const joining = Hex.decode(account);
    const signature = new Uint8Array(proof);
    if (
      signer?.length !== 32 ||
      digest?.length !== 32 ||
      joining?.length !== 32 ||
      signature.length !== SIGNATURE ||
      Keyrings.#small(signer) ||
      Keyrings.#small(signature.subarray(0, 32))
    )
      return false;
    const message = new Uint8Array(INVITED.length + 64);
    message.set(INVITED);
    message.set(digest, INVITED.length);
    message.set(joining, INVITED.length + 32);
    const ed25519 = { name: "Ed25519" } as const;
    try {
      const imported = await crypto.subtle.importKey("raw", signer.slice(), ed25519, false, [
        "verify",
      ]);
      return await crypto.subtle.verify(ed25519, imported, signature, message);
    } catch {
      // {@link Strict}
      return false;
    }
  }

  static #small(this: void, point: Uint8Array): boolean {
    const masked = point.slice();
    masked[31] = (masked[31] ?? 0) & 0x7f;
    const hex = Hex.encode(masked);
    return SMALL.includes(hex);
  }

  /** {@link Suited} */
  static entry(
    this: void,
    buffer: ArrayBuffer,
  ): { entry: Entry; bytes: ArrayBuffer; digest: string } {
    const bytes = new Uint8Array(buffer);
    const entry = Keyrings.decoded(buffer, readEntry, "an entry");
    const { op } = entry.body;
    const named =
      op.op === "key" || op.op === "invite"
        ? op.recipient
        : op.op === "root" ||
            op.op === "add" ||
            op.op === "reset" ||
            op.op === "linked" ||
            op.op === "approved"
          ? op.public
          : undefined;
    if (named !== undefined && SUITES.get(named.suite) !== named.key.length)
      throw unsuited(
        `an entry names a public of suite ${named.suite} this version does not read, or not of its length.`,
      );
    return {
      entry,
      bytes: buffer,
      digest: Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish()),
    };
  }

  static decoded<T>(
    this: void,
    bytes: ArrayBuffer,
    read: (input: Reader) => T,
    what: string,
    refuse: Refuse = refused,
  ): T {
    try {
      if (Suite.decode(new Uint8Array(bytes)) === undefined)
        throw unsuited(`${what} names a suite this version does not read.`);
      const input = new Reader(new Uint8Array(bytes));
      const value = read(input);
      input.finish();
      return value;
    } catch (error) {
      if (error instanceof EmbeddedError)
        throw refuse(`${what} the layout refuses: ${error.message}`);
      throw error;
    }
  }
}

/** {@link Declined} */
type Refuse = typeof refused | typeof senderRefused;

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
