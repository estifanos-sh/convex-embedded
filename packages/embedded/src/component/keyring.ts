import { v, type Infer } from "convex/values";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedError, hostedError, removedRefused, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { Suite, SUITES } from "../lib/suite";
import { Joined } from "./joined";
import { Named, type Seat } from "./named";
import { Reaper } from "./reaper";
import { type Signed, Staged } from "./staged";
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
import type { Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Homes } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Anchored,
  Appended,
  Approved,
  Attributed,
  Invited,
  Keyring as Log,
  Paged,
  Reappended,
  Retained,
  Sealer,
  Sender,
  Staged as Staging,
  Strict,
  Succeeded,
} from "../../../../docs/spec/sync/keys.yaml";

/** One (member, recipient) a generation is wrapped to, as a `Key`'s members commitment covers it. */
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

/** A wrap of a generation to one member, `filed` when its `Key` files that member's recipient. */
export const wrapValidator = () =>
  v.object({
    key: v.string(),
    ...recipientValidator().fields,
    bytes: v.bytes(),
    filed: v.optional(v.literal(true)),
  });
export const senderValidator = () =>
  v.object({ key: v.string(), sender: v.string(), bytes: v.bytes() });
/**
 * A page of an audience generation's staging ({@link Staging}): its id, the device staging it,
 * and the signed `Remove`s its `Key` follows, staged in the order the log takes them.
 */
export const stageValidator = () =>
  v.object({
    key: v.string(),
    device: v.string(),
    entries: v.array(v.bytes()),
  });
/**
 * What an `Invite` registers beside it ({@link Invited}): the token the application keeps, and in
 * a keyed audience the escrow, the newest generation wrapped to the invite's recipient.
 */
export const inviteValidator = () =>
  v.object({
    token: v.string(),
    escrow: v.optional(v.object({ key: v.string(), bytes: v.bytes() })),
  });
/**
 * A `Key`'s escrow of one live invite ({@link Invited}): the invite's digest and the fresh
 * generation wrapped to its recipient, so an escrow never falls behind.
 */
export const escrowValidator = () =>
  v.object({ invite: v.string(), key: v.string(), bytes: v.bytes() });
/** What a device appends in one call. */
export const appendedValidator = () =>
  v.object({
    root: v.optional(v.string()),
    entries: v.array(v.bytes()),
    wraps: v.array(wrapValidator()),
    senders: v.array(senderValidator()),
    stage: v.optional(stageValidator()),
    invite: v.optional(inviteValidator()),
    escrows: v.optional(v.array(escrowValidator())),
  });
/** A join's filing ({@link Invited}): the invite's token, the joining account and its proof. */
export const joinValidator = () =>
  v.object({ token: v.string(), account: v.string(), proof: v.bytes() });
/**
 * The invite a join or an escrow read names: its keyring's root, the audience row it roots, its
 * `Invite`'s digest, and, to the caller whose join the application's join admitted, `admitted`
 * and the escrow.
 */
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
  v.object({ principal: v.string(), ...appendedValidator().fields });
export const headValidator = () =>
  v.object({ root: v.string(), head: v.string(), length: v.number() });
export const entryValidator = () => v.object({ at: v.number(), bytes: v.bytes() });
/** A read of a keyring's entries: its length, the entries read, and the root succeeding it. */
export const entriesValidator = () =>
  v.object({
    length: v.number(),
    entries: v.array(entryValidator()),
    successor: v.optional(v.string()),
  });
/** A page of a generation's recipients from the member `after`, and whether it ends them. */
export const recipientsValidator = () =>
  v.object({
    recipients: v.array(recipientValidator()),
    done: v.boolean(),
  });

type Append = Infer<ReturnType<typeof appendValidator>>;
type Head = Doc<"keyrings">;
/**
 * What one append wrote or read that its later checks would read again: each member its entries
 * moved, whether joined; an account log's joined members, read as one range the first time a
 * member the call did not move is asked of; whether each signer of an audience's entries signs for
 * the caller, read from account logs the call does not write; the generations it keys; the members
 * it filed a wrap of the newest to.
 */
type Known = {
  members: Map<string, boolean>;
  joined: Set<string> | undefined;
  signers: Map<string, Head | undefined>;
  anchors: Map<string, boolean>;
  fresh: Set<string>;
  wrapped: Set<string>;
};

const ZERO = "0".repeat(64);
const HANDLE_DIGITS = 16;
const SENDER_DIGITS = 32;
const SENDER_ID = /^[0-9a-f]{32}$/;
/** What an entry's signature covers before its body: `SIGNED_ENTRY` of `crates/seal/src/log.rs`. */
const SIGNED_ENTRY = new TextEncoder().encode("convex-embedded/seal/signed-entry\0");
/** What a join's proof is signed under: `INVITED` of `crates/seal/src/invite.rs`. */
const INVITED = new TextEncoder().encode("convex-embedded/seal/invited\0");
const TOKEN = /^[0-9a-f]{32}$/;
const SIGNATURE = 64;
/**
 * The encodings of Ed25519's points of small order, the sign bit aside, as libsodium's
 * `ge25519_has_small_order` lists them: `verify_strict` refuses a key or an `R` among them, which
 * a plain verify accepts.
 */
const SMALL = [
  "0".repeat(64),
  `01${"00".repeat(31)}`,
  "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
  "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
  `ec${"ff".repeat(30)}7f`,
  `ed${"ff".repeat(30)}7f`,
  `ee${"ff".repeat(30)}7f`,
];

/**
 * The keyrings the deployment stores and orders ({@link Log}): an entry is admitted only at its
 * keyring's head, its signature verified ({@link Strict}) and its signer a member the caller signs
 * as ({@link Attributed}), and members' devices verify every rule the log holds
 * ({@link Appended}). A keyring holds its newest generation's wraps alone ({@link Retained}). An
 * `Approved` seats the device it names in its account's log, as a device's `Add` does
 * ({@link Approved}).
 */
export class Keyrings {
  constructor(private readonly ctx: QueryCtx) {}

  /**
   * {@link Appended}: one call's entries, wraps, sender records and staging page, all of them or
   * none. An audience's generation lands only through its staging ({@link Staging}), and each
   * member a call touches costs one point read, whatever the audience's size ({@link Paged}).
   */
  async append(ctx: MutationCtx, call: Append): Promise<Infer<ReturnType<typeof headValidator>>> {
    if (call.stage !== undefined && call.stage.entries.length > 0 && call.entries.length > 0)
      throw refused("a staged run beside entries its call appends");
    const entries = call.entries.map((bytes) => Keyrings.#entry(bytes));
    for (const { bytes, entry } of entries)
      if (!(await Keyrings.#verifies(new Uint8Array(bytes), entry.body.signer)))
        throw refused("an entry whose signature does not verify");
    const first = entries[0];
    const rooting = first?.entry.body.op.op === "root";
    // {@link Invited}: the joining account's own add, by a caller the log names no member yet.
    const joining = first?.entry.body.op.op === "invited";
    if (joining && (entries.length !== 1 || call.stage !== undefined))
      throw refused("an `Invited` beside other entries of its call");
    const { head, seat } = rooting
      ? { head: await this.#root(ctx, call, first.entry, first.digest), seat: "member" as const }
      : joining
        ? { head: await this.#audience(call.root), seat: "member" as const }
        : await this.#admitted(call.principal, call.root);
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
    if (rooting && head.root !== first.digest)
      return { root: head.root, head: head.head, length: head.length };
    if (head.status.kind === "reaped")
      throw refused(
        `keyring ${head.root} was outrun by another root of its row or its row is gone`,
      );
    if (!rooting && head.status.kind === "succeeded" && entries.length > 0)
      throw refused(`keyring ${head.root} is succeeded by ${head.status.successor}`);
    const audience = head.user === undefined;
    const named = new Named(ctx, head._id, rooting);
    const staged = new Staged(ctx, head, named);
    let { length, generations } = head;
    let key = Keyrings.key(head);
    let reappended = head.reappended ?? 0;
    let members = head.members ?? 0;
    let tip = head.head;
    const run =
      audience && first !== undefined && !rooting && call.stage !== undefined
        ? await staged.run(call.stage.key, Hex.encode(first.entry.body.prev))
        : undefined;
    if (run !== undefined) {
      length += run.count;
      members -= run.count - (run.sealers ?? 0);
      tip = run.tip;
    }
    // Decided against the log as this call leaves it: a staged run's `Remove`s are already counted.
    if (
      first?.entry.body.op.op === "add" &&
      (audience
        ? (await named.seat(Hex.encode(first.entry.body.op.member.key))) ===
          Keyrings.#seated(first.entry.body.op.member)
        : await this.#added(head, first.entry.body.op.member.key))
    )
      return { root: head.root, head: head.head, length: head.length };
    // {@link Approved}: a device the log names already is answered as added, as an `Add` is.
    if (
      first?.entry.body.op.op === "approved" &&
      !audience &&
      (await this.#added(head, first.entry.body.op.member))
    )
      return { root: head.root, head: head.head, length: head.length };
    if (run !== undefined && run.count > (run.sealers ?? 0)) await this.#void(ctx, head._id);
    const superseded = new Set<string>();
    const unwrapped: Array<{ key: string; member: string }> = [];
    const joined = new Joined(ctx, head.user);
    const outrun: Array<Id<"keyrings">> = [];
    const deferred = new Map<string, string | undefined>();
    const readded = Keyrings.#readded(entries);
    let keyed: string | undefined;
    const known: Known = {
      members: new Map(),
      joined: undefined,
      signers: new Map(),
      anchors: new Map(),
      fresh: new Set(),
      wrapped: new Set(),
    };
    const release = async (member: string, held: string | undefined) => {
      if ((await named.remove(member)) === "member") {
        members -= 1;
        await staged.removed(member);
        if (held !== undefined) unwrapped.push({ key: held, member });
      }
      known.members.set(member, false);
    };
    for (const { entry, bytes, digest } of entries) {
      if (Hex.encode(entry.body.prev) !== tip)
        throw refused(`an entry whose prev is not the head of keyring ${head.root}`);
      const { op } = entry.body;
      if (op.op === "named") throw refused("a `Named` entry, which no device writes");
      if (
        (op.op === "linked" || op.op === "labeled" || op.op === "reset" || op.op === "approved") &&
        audience
      )
        throw refused(`a \`${op.op}\` entry in an audience, which only an account's log holds`);
      if ((op.op === "invite" || op.op === "invited" || op.op === "anchor") && !audience)
        throw refused(`a \`${op.op}\` entry in an account's log, which only an audience holds`);
      if (op.op === "invited" && !joining) throw refused("an `Invited` its call does not join by");
      if (op.op === "approved" && key === undefined)
        throw refused(`an \`Approved\` before the first \`Key\` of keyring ${head.root}`);
      if (op.op === "succeeds" && length !== 1)
        throw refused("a `Succeeds` entry that is not its keyring's second");
      if ((op.op === "add" || op.op === "remove") && op.member.kind === "sealer" && !audience)
        throw refused("a sealer in an account's log, which only an audience seats");
      const carried = await this.#reappended(head, entry, reappended, named);
      if (carried !== undefined) reappended = carried;
      const member =
        op.op === "root" || op.op === "add" || op.op === "remove"
          ? op.member.key
          : op.op === "linked"
            ? op.key
            : op.op === "reset"
              ? op.keep
              : op.op === "approved" || op.op === "invited"
                ? op.member
                : undefined;
      if (audience !== (entry.body.anchor !== undefined))
        throw refused(
          audience ? "an audience entry with no anchor" : "an account entry with an anchor",
        );
      const signs =
        op.op === "root"
          ? await this.#rooted(head, op.member, entry.body.signer)
          : await this.#signs(head, call.principal, entry.body.signer, known, joined);
      if (signs === undefined)
        throw refused(`an entry of keyring ${head.root} signed by no member the caller signs as`);
      if (op.op === "invited") await this.#invited(head, op, signs.root);
      const { anchor } = entry.body;
      if (anchor !== undefined && !(await this.#anchors(signs, anchor, known)))
        throw refused(`an entry anchored where account ${signs.root} holds no such entry`);
      const hex = member === undefined ? undefined : Hex.encode(member);
      let fields: { member?: string; removed?: true; sealer?: true } = {};
      if (hex !== undefined && audience && op.op === "add" && op.member.kind === "sealer") {
        if (key === undefined || op.recipient === undefined)
          throw refused(`a sealer's \`Add\` before the first \`Key\` of keyring ${head.root}`);
        if ((await named.seat(hex)) !== undefined)
          throw refused(`an \`Add\` of sealer ${hex}, which keyring ${head.root} names`);
        await named.add(hex, "sealer");
        fields = { member: hex, sealer: true };
      } else if (
        hex !== undefined &&
        audience &&
        (op.op === "root" || op.op === "add" || op.op === "invited")
      ) {
        if ((await named.seat(hex)) === "sealer")
          throw refused(`an \`Add\` of ${hex}, which keyring ${head.root} names a sealer`);
        if (
          op.op === "add" &&
          head.succeeds !== undefined &&
          key === undefined &&
          entry.body.from === undefined
        ) {
          const { old, length } = await this.#prefix(head);
          if (!(await this.#named(old, hex, length)))
            throw refused(
              `an \`Add\` of ${hex} to a successor of ${old.root}, which it did not name at ${length}`,
            );
        }
        fields = { member: hex };
        if (!deferred.delete(hex) && (await named.add(hex))) members += 1;
        known.members.set(hex, true);
      } else if (hex !== undefined && audience && op.op === "remove") {
        fields = { member: hex, removed: true };
        if (op.member.kind === "account") await this.#void(ctx, head._id);
        if (readded.has(hex) && (await named.holds(hex))) deferred.set(hex, key);
        else await release(hex, key);
      } else if (hex !== undefined) {
        if (op.op === "reset") {
          await joined.dismiss(head._id, entry.body.signer);
          known.members.clear();
          known.joined = undefined;
        }
        if (op.op === "remove") await joined.leave(head._id, op.member.key);
        else await joined.join(head._id, hex);
        if (op.op === "remove" && key !== undefined) unwrapped.push({ key, member: hex });
        known.members.set(hex, op.op !== "remove");
        fields = { member: hex };
      }
      const generation = op.op === "key" ? Hex.encode(op.id) : undefined;
      if (generation !== undefined && audience) {
        for (const [removed, held] of deferred) await release(removed, held);
        deferred.clear();
        if (key === undefined && head.succeeds !== undefined)
          await this.#derived(head, named, members);
        if (key === undefined) outrun.push(...(await this.#first(ctx, head)));
        await staged.key(
          generation,
          Hex.encode(entry.body.signer),
          signs.root,
          call.wraps.filter((wrap) => wrap.key === generation),
          members,
          key,
        );
        keyed = generation;
      }
      if (generation !== undefined) known.fresh.add(generation);
      if (generation !== undefined && key !== undefined) superseded.add(key);
      if (generation !== undefined) generations += 1;
      const committed = run !== undefined && generation === run.key ? { run: run.run } : {};
      await ctx.db.insert("entries", {
        keyring: head._id,
        at: length,
        bytes,
        generations,
        ...fields,
        ...(generation === undefined ? {} : { key: generation, ...committed }),
      });
      const moved = op.op === "invite" ? entry.body.from : undefined;
      if (moved !== undefined) await this.#moved(ctx, head, Hex.encode(moved.tip), length);
      else if (op.op === "invite")
        await this.#invite(ctx, head, call, { at: length, digest, op, key });
      if (op.op === "invited") await this.#spent(ctx, head, Hex.encode(op.invite));
      key = generation ?? key;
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
    for (const [member, held] of deferred) await release(member, held);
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
        if (await named.holds(wrap.member)) await this.#wrap(ctx, head, key, wrap, known);
      }
      if (staging !== undefined)
        await this.#stage(head, call, staging, { known, joined, named, staged });
    } else {
      if (call.stage !== undefined) throw refused("a staging of an account's log");
      for (const old of superseded) await this.#drop(ctx, head._id, old);
      for (const wrap of await this.#present(head, key, call.wraps, known, joined))
        await this.#wrap(ctx, head, key, wrap, known);
    }
    for (const sender of call.senders) await this.#sender(ctx, head._id, sender);
    if (entries.length > 0 || run !== undefined)
      await ctx.db.patch("keyrings", head._id, {
        head: tip,
        length,
        generations,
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
    const reaper = new Reaper(ctx);
    if (staged.reaping) await reaper.start(head._id);
    for (const each of outrun) await reaper.start(each);
    return { root: head.root, head: tip, length };
  }

  /**
   * {@link Invited}: files a join of the invite `token` names for the caller's account `account`,
   * its proof the invite key's over the `Invite`'s digest and that account. The first join filed
   * is the invite's one; another account's is refused, so a link spent by another answers its
   * holder at once, and the same join filed again is answered as filed.
   */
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

  /**
   * {@link Invited}: the application's join, a membership row the caller's own run inserted
   * naming its own user in the audience row `table`/`row`, marks the join it filed there
   * `admitted` in that transaction; one under no join it filed marks nothing.
   */
  async admit(ctx: MutationCtx, principal: string, table: string, row: string): Promise<boolean> {
    const head = await this.#newest(ctx, table, row);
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

  /**
   * {@link Invited}: the invite `token` names, answered to a caller naming its token while it is
   * open or holds that caller's join: its keyring and audience row, so the joiner reads the log
   * before it files; and the escrow to the caller whose join it holds only once the application's
   * join admitted it (`escrow_gated`). A spent, voided, or another's join answers refused; a token
   * no `Invite` registers yet answers `null`, which its `Invite`'s order answers again, since the
   * inviter's link is shared before its `Invite` reaches the deployment.
   */
  async escrow(
    principal: string,
    token: string,
  ): Promise<Infer<ReturnType<typeof joinedValidator>> | null> {
    if (!TOKEN.test(token)) throw refused(`no invite ${token}`);
    const invite = await this.#registered(token);
    if (invite === null) return null;
    const own = invite.user === principal;
    if (invite.state === "void" || (invite.state !== "open" && !own))
      throw refused(`invite ${token} is spent, voided or holds another account's join`);
    const head = await this.ctx.db.get("keyrings", invite.keyring);
    if (head === null) throw refused(`no keyring of invite ${token}`);
    const admitted = own && (invite.state === "admitted" || invite.state === "joined");
    return {
      root: head.root,
      invite: invite.invite,
      ...(head.table === undefined ? {} : { table: head.table }),
      ...(head.row === undefined ? {} : { row: head.row }),
      ...(admitted ? { admitted } : {}),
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

  /** {@link Invited}: an audience keyring a joining caller appends its `Invited` to. */
  async #audience(root: string | undefined): Promise<Head> {
    const head = root === undefined ? null : await this.#head(root);
    if (head === null || head.user !== undefined) throw refused(`no audience ${root ?? "named"}`);
    return head;
  }

  /**
   * {@link Attributed}: an `Invited` only on the join kept for its invite and account, admitted
   * by the application's join, signed by a device of that account, its proof the invite key's.
   */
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

  /**
   * {@link Reappended}: the length of the log `head` succeeds through the entry `entry`
   * re-appends, none for one that re-appends nothing. It is admitted only where that log holds the
   * entry its `from` names, past the prefix the successor's `Succeeds` states and past the one
   * re-appended before it, `reappended`, passing over no `Remove` there of a member `named` names,
   * and its op is what that entry's carries over: an `Add` of the member an `Add` or `Invited`
   * named, a `Remove` of the member a `Remove` named, a `Key` for a `Key`, the same `Invite`.
   */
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
    const succeeds = stated === undefined ? undefined : Keyrings.#entry(stated.bytes).entry.body.op;
    if (succeeds?.op !== "succeeds" || from.length <= succeeds.length || from.length <= reappended)
      throw refused(`a re-append of entry ${from.length} of ${old.root} out of place`);
    const cursor = Math.max(succeeds.length, reappended);
    const logged = new Named(this.ctx, old._id, false);
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_removed_and_at", (q) =>
        q
          .eq("keyring", old._id)
          .eq("removed", true)
          .gte("at", cursor)
          .lt("at", from.length - 1),
      ))
      if (
        row.member !== undefined &&
        (await logged.logged(row)) &&
        (await named.seat(row.member)) !== undefined
      )
        throw refused(
          `a re-append of entry ${from.length} of ${old.root} past its \`Remove\` of ${row.member} at ${row.at + 1}, which ${head.root} names`,
        );
    const held = await this.#logged(old, from.length - 1);
    const original = held === undefined ? undefined : Keyrings.#entry(held.bytes);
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

  /**
   * {@link Reappended}: a re-appended `Invite` takes the invite of the log the successor `head`
   * succeeds, its digest and token as they were, to the successor at `at`; one spent or voided
   * there is refused.
   */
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

  /** {@link Invited}: an `Invite` registers its token and, in a keyed audience, its escrow. */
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
    if (escrow !== undefined) Keyrings.#decoded(escrow.bytes, readWrap, "an escrow");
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

  /**
   * {@link Invited}: a `Key`'s escrow of a live invite of this keyring, the generation it keys
   * wrapped to the invite's recipient; an invite spent or voided keeps none.
   */
  async #escrow(
    ctx: MutationCtx,
    head: Head,
    keyed: string,
    escrow: Infer<ReturnType<typeof escrowValidator>>,
  ): Promise<void> {
    if (escrow.key !== keyed)
      throw refused(`an escrow of ${head.root} other than the generation its call keys`);
    Keyrings.#decoded(escrow.bytes, readWrap, "an escrow");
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

  /** {@link Invited}: an ordered `Invited` spends its invite. */
  async #spent(ctx: MutationCtx, head: Head, digest: string): Promise<void> {
    const invite = await ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) => q.eq("keyring", head._id).eq("invite", digest))
      .unique();
    if (invite !== null) await ctx.db.patch("invites", invite._id, { state: "joined" });
  }

  /** {@link Invited}: a `Remove` of an account voids every invite before it, spent or not. */
  async #void(ctx: MutationCtx, keyring: Id<"keyrings">): Promise<void> {
    for (const state of ["open", "filed", "admitted"] as const)
      for await (const invite of ctx.db
        .query("invites")
        .withIndex("by_keyring_and_state", (q) => q.eq("keyring", keyring).eq("state", state)))
        await ctx.db.patch("invites", invite._id, { state: "void" });
  }

  /** {@link Staging}: a staging page of the generation `stage` names, by a device of the caller's. */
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
      const signed = Keyrings.#entry(bytes);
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

  /**
   * {@link Succeeded}: an audience root's first `Key`. A successor's names it the successor of the
   * root it succeeds, while none has been named; a row's first root lands while no other root of
   * the row is keyed; and every other unkeyed root of its place is outrun, its rows reaped.
   */
  async #first(ctx: MutationCtx, head: Head): Promise<Array<Id<"keyrings">>> {
    const { table, row } = head;
    if (table === undefined || row === undefined) return [];
    if (head.succeeds === undefined) {
      if ((await this.#newest(ctx, table, row)) !== null)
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

  /**
   * {@link Retained}: the wraps of `key` to members an account's log holds at this place, the
   * entries before it in the call already written, those `known` read from the call itself; a
   * wrap to anyone else is filed nowhere.
   */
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

  /**
   * {@link Appended}: a keyring's entries from `from`, at most `count` of them; another user's
   * account log only `via` an audience the caller is a member of and that names the account.
   */
  async entries(
    principal: string,
    root: string,
    from: number,
    count: number,
    via: string | undefined,
    token?: string,
  ): Promise<Infer<ReturnType<typeof entriesValidator>>> {
    const head = await this.#reader(principal, root, via, token, { from, count });
    const named = new Named(this.ctx, head._id, false);
    const rows: Array<Infer<ReturnType<typeof entryValidator>>> = [];
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) =>
        q.eq("keyring", head._id).gte("at", from).lt("at", head.length),
      )) {
      if (rows.length === count) break;
      if (await named.logged(row)) rows.push({ at: row.at, bytes: row.bytes });
    }
    return {
      length: head.length,
      ...(head.status.kind === "succeeded" ? { successor: head.status.successor } : {}),
      entries: rows,
    };
  }

  /**
   * {@link Retained}: the recipients the `Key` of `key` filed beside its members commitment, from
   * the member `after`, at most `count`, to a member, and only for a generation the log holds.
   */
  async recipients(
    principal: string,
    root: string,
    key: string,
    after: string,
    count: number,
    token?: string,
  ): Promise<Infer<ReturnType<typeof recipientsValidator>>> {
    const head = await this.#readable(principal, root, token);
    const logged = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", head._id).eq("key", key))
      .first();
    if (logged === null) throw refused(`no generation ${key} in keyring ${root}`);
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

  /** {@link Retained}: the caller's own wrap of a keyring's newest generation, if one is held. */
  async wrap(
    principal: string,
    root: string,
    member: string,
  ): Promise<{ key: string; recipient: ArrayBuffer; bytes: ArrayBuffer } | null> {
    const head = await this.#member(principal, root);
    if (head.user === undefined && !(await this.#owns(principal, member)))
      throw refused(`a wrap of keyring ${root} to a member not the caller's`);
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

  /**
   * {@link Sender}: a generation's sender records under the handle `after` begins with (its first
   * 8 bytes, in hex), after the sender id `after`, at most `count`: the index range ends at the
   * handle's last id, so a flood of other handles' records never fills the page.
   */
  async senders(
    principal: string,
    root: string,
    key: string,
    after: string,
    count: number,
  ): Promise<Array<{ sender: string; bytes: ArrayBuffer }>> {
    const head = await this.#member(principal, root);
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

  /**
   * {@link Homes}: to a caller the audience `root` names a member, the home relay of each listed
   * device among `keys` that an account the audience names a member holds joined; any other key
   * is left out. A key costs one read of the directory's index and one of the seats naming it, an
   * account one of its head and one of the audience's entries naming it ({@link Paged}).
   */
  async homes(
    principal: string,
    root: string,
    keys: readonly string[],
  ): Promise<Array<{ key: string; relay?: string }>> {
    const { head, seat } = await this.#admitted(principal, root);
    if (head.user !== undefined || seat !== "member")
      throw refused(`keyring ${root} is no audience naming the caller a member`);
    const named = new Named(this.ctx, head._id, false);
    const homes: Array<{ key: string; relay?: string }> = [];
    for (const key of new Set(keys)) {
      const listed = await this.ctx.db
        .query("directory")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (listed === null) continue;
      for await (const seated of this.ctx.db
        .query("seats")
        .withIndex("by_member_and_joined", (q) => q.eq("member", key).eq("joined", true))) {
        const account = await this.ctx.db.get("keyrings", seated.keyring);
        if (account?.user === undefined || !(await named.holds(account.root))) continue;
        homes.push(listed.relay === undefined ? { key } : { key, relay: listed.relay });
        break;
      }
    }
    return homes;
  }

  /**
   * The roots naming the caller's own account or, as a directory, `user`'s, or the newest audience
   * root naming a row ({@link Succeeded}), disclosed only to a member.
   */
  async find(
    principal: string,
    name: { table: string; row: string } | undefined,
    user: string | undefined,
  ): Promise<string[]> {
    if (name === undefined) {
      const roots: string[] = [];
      for await (const head of this.ctx.db
        .query("keyrings")
        .withIndex("by_user", (q) => q.eq("user", user ?? principal)))
        roots.push(head.root);
      return roots;
    }
    const head = await this.#newest(this.ctx, name.table, name.row);
    return head !== null && (await this.#seat(principal, head)) !== undefined ? [head.root] : [];
  }

  /**
   * {@link Succeeded}: the keyed audience root naming a row that no other succeeds, read by its
   * index whatever the length of the row's succession, beside the few roots whose first `Key` is
   * still being staged.
   */
  async #newest(ctx: QueryCtx, table: string, row: string): Promise<Head | null> {
    return await ctx.db
      .query("keyrings")
      .withIndex("by_table_and_row_and_status", (q) =>
        q.eq("table", table).eq("row", row).eq("status.kind", "keyed"),
      )
      .first();
  }

  /**
   * A root entry's keyring, new: an account's by the user it names, an audience's by a member, a
   * row's root past a keyed one only as the successor of its newest, named so only by its first
   * `Key`; a successor of one already succeeded answers the newest, written nothing
   * ({@link Succeeded}).
   */
  async #root(ctx: MutationCtx, call: Append, entry: Entry, digest: string): Promise<Head> {
    const { op, prev } = entry.body;
    if (op.op !== "root" || Hex.encode(prev) !== ZERO) throw refused("a root after another entry");
    const root = digest;
    if (call.root !== undefined && call.root !== root)
      throw refused(`a root that is not ${call.root}`);
    if ((await this.#head(root)) !== null) throw refused(`keyring ${root} exists`);
    const { name, member } = op;
    let succeeds: string | undefined;
    if (name.kind === "account") {
      if (name.user !== call.principal) throw refused("an account root naming another user");
    } else {
      if (member.kind !== "account" || !(await this.#owns(call.principal, Hex.encode(member.key))))
        throw refused("an audience root naming no account of the caller");
      const newest = await this.#newest(ctx, name.table, name.row);
      if (newest !== null) {
        const second = call.entries[1];
        const op = second === undefined ? undefined : Keyrings.#entry(second).entry.body.op;
        if (op?.op !== "succeeds") throw refused(`row ${name.row} of ${name.table} has a keyring`);
        const named = Hex.encode(op.root);
        if (named !== newest.root) {
          const other = await this.#head(named);
          if (other?.table !== name.table || other.row !== name.row)
            throw refused(`a successor of ${named}, which names another row`);
          return newest;
        }
        if (!(await this.#joined(call.principal, newest)))
          throw refused(`keyring ${newest.root} does not name the caller a member`);
        await this.#succeeds(newest, op);
        succeeds = newest.root;
      } else if (call.entries[1] !== undefined) {
        const op = Keyrings.#entry(call.entries[1]).entry.body.op;
        if (op.op === "succeeds") throw refused(`a successor of no keyed root of row ${name.row}`);
      }
    }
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
      status: { kind: "staged" },
    });
    const head = await ctx.db.get("keyrings", id);
    if (head === null) throw refused(`keyring ${root} was not written`);
    return head;
  }

  /**
   * {@link Succeeded}: a successor's `Succeeds` of `head`, the row's newest keyed root, admitted
   * only where it states what a device holding that log checks at adoption: a length the log
   * holds and the digest of its entry there for tip, one succession past the log's own, and the
   * generations the log's own `Succeeds` states plus the `Key`s it holds through that length. A
   * device that split at its verified tip states a prefix of the log the deployment holds.
   */
  async #succeeds(head: Head, op: Extract<Op, { op: "succeeds" }>): Promise<void> {
    const before = head.succeeds === undefined ? undefined : await this.#logged(head, 1);
    const stated = before === undefined ? undefined : Keyrings.#entry(before.bytes).entry.body.op;
    const { successions, generations } =
      stated?.op === "succeeds" ? stated : { successions: 0, generations: 0 };
    const at =
      op.length >= 1 && op.length <= head.length
        ? await this.#logged(head, op.length - 1)
        : undefined;
    const tip = at === undefined ? undefined : Keyrings.#entry(at.bytes).digest;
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

  /** {@link Succeeded}: the log the successor `head` succeeds and the length its `Succeeds` states. */
  async #prefix(head: Head): Promise<{ old: Head; length: number }> {
    const old = head.succeeds === undefined ? null : await this.#head(head.succeeds);
    const stated = await this.#logged(head, 1);
    const op = stated === undefined ? undefined : Keyrings.#entry(stated.bytes).entry.body.op;
    if (old === null || op?.op !== "succeeds")
      throw refused(`keyring ${head.root} states no log it succeeds`);
    return { old, length: op.length };
  }

  /** {@link Succeeded}: whether `old`'s log named the account `member` a member at `length`. */
  async #named(old: Head, member: string, length: number): Promise<boolean> {
    const logged = new Named(this.ctx, old._id, false);
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_member_and_at", (q) =>
        q.eq("keyring", old._id).eq("member", member).lt("at", length),
      )
      .order("desc"))
      if (await logged.logged(row)) return row.removed !== true && row.sealer !== true;
    return false;
  }

  /**
   * {@link Succeeded}: a successor's first `Key` lands only where the accounts its log names,
   * `members` of them as `named` holds it, are its creator and every account member the log it
   * succeeds named at its stated length, but those a device of which signed an entry of that log
   * past it. Each `Add` before it was checked a member there as it was appended, so a count closes
   * the check: the log's members now, each account an entry past that length names counted as it
   * stood there, less the signers' accounts left out. It reads that log's entries past the length,
   * whatever the audience's size.
   */
  async #derived(head: Head, named: Named, members: number): Promise<void> {
    const { old, length } = await this.#prefix(head);
    const rooted = await this.#logged(head, 0);
    const root = rooted === undefined ? undefined : Keyrings.#entry(rooted.bytes).entry.body.op;
    if (root?.op !== "root" || !(await this.#named(old, Hex.encode(root.member.key), length)))
      throw refused(`a successor of ${old.root} rooted by an account it did not name at ${length}`);
    const logged = new Named(this.ctx, old._id, false);
    const touched = new Set<string>();
    const signers = new Set<string>();
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", old._id).gte("at", length)))
      if (await logged.logged(row)) {
        const { op, signer } = Keyrings.#entry(row.bytes).entry.body;
        signers.add(Hex.encode(signer));
        const sealer = row.sealer === true || (op.op === "remove" && op.member.kind === "sealer");
        if (row.member !== undefined && !sealer) touched.add(row.member);
      }
    let count = old.members ?? 0;
    for (const member of touched) {
      if (await this.#named(old, member, length)) count += 1;
      if (await logged.holds(member)) count -= 1;
    }
    const left = new Set<string>();
    for (const signer of signers)
      for await (const seat of this.ctx.db
        .query("seats")
        .withIndex("by_member_and_joined", (q) => q.eq("member", signer).eq("joined", true))) {
        const account = await this.ctx.db.get("keyrings", seat.keyring);
        if (
          account?.user !== undefined &&
          !left.has(account.root) &&
          !(await named.holds(account.root)) &&
          (await this.#named(old, account.root, length))
        )
          left.add(account.root);
      }
    if (members + left.size !== count)
      throw refused(
        `a successor of ${old.root} naming ${members} of the ${count} members it named at ${length}, ${left.size} of them signers past it`,
      );
  }

  /** The entry of `head`'s log at `at`, past the rows of staged runs no `Key` took there. */
  async #logged(head: Head, at: number): Promise<Doc<"entries"> | undefined> {
    const named = new Named(this.ctx, head._id, false);
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) => q.eq("keyring", head._id).eq("at", at)))
      if (await named.logged(row)) return row;
    return undefined;
  }

  /** The keyring `#admitted` lets the caller read, whichever seat it holds there. */
  async #member(principal: string, root: string | undefined): Promise<Head> {
    return (await this.#admitted(principal, root)).head;
  }

  /**
   * A keyring the caller may read and file sender records in: its own account's, or one naming it
   * a member or a sealer ({@link Sealer}), and the seat it holds there.
   */
  async #admitted(
    principal: string,
    root: string | undefined,
  ): Promise<{ head: Head; seat: Seat }> {
    const head = root === undefined ? null : await this.#head(root);
    if (head === null) throw refused(`no keyring ${root ?? "named"}`);
    const seat = await this.#seat(principal, head);
    if (seat === undefined) throw refused(`keyring ${head.root} does not name the caller a member`);
    return { head, seat };
  }

  /**
   * A keyring the caller may read: one it is a member of, any account's log (a directory of
   * public keys), or a member's account log `via` an audience; and, naming an invite's `token`
   * while that invite is open or holds the caller's join, the audience that invite is of
   * ({@link Invited}), so a joiner admits the log before it files. A read of an audience by a
   * caller it names no member is refused as `#departed` answers it.
   */
  async #reader(
    principal: string,
    root: string,
    via: string | undefined,
    token: string | undefined,
    page: { from: number; count: number },
  ): Promise<Head> {
    if (via === undefined) {
      const head = await this.#head(root);
      if (head !== null && head.user !== undefined) return head;
      if (head === null || token !== undefined) return this.#readable(principal, root, token);
      if ((await this.#seat(principal, head)) === undefined)
        throw await this.#departed(principal, head, page);
      return head;
    }
    const audience =
      token === undefined
        ? await this.#through(principal, via)
        : await this.#readable(principal, via, token);
    const head = await this.#head(root);
    const named =
      head === null
        ? null
        : await this.ctx.db
            .query("entries")
            .withIndex("by_keyring_and_member_and_at", (q) =>
              q.eq("keyring", audience._id).eq("member", root),
            )
            .first();
    if (head === null || named === null)
      throw refused(`keyring ${via} never named account ${root}`);
    return head;
  }

  /**
   * {@link Appended}: the audience `via`, whose members' account logs a caller reads through it
   * while its log names the caller a member or ordered the `Remove` of one of its account roots,
   * so a removed member's device reads the logs that verify its removal.
   */
  async #through(principal: string, via: string): Promise<Head> {
    const head = await this.#head(via);
    if (head === null) throw refused(`no keyring ${via}`);
    const named = new Named(this.ctx, head._id, false);
    if (
      (await this.#seat(principal, head)) === undefined &&
      (await this.#removal(principal, head, named)) === undefined
    )
      throw refused(`keyring ${head.root} does not name the caller a member`);
    return head;
  }

  /**
   * {@link Appended}: the place of the newest `Remove` the audience `head` ordered of one of the
   * caller's account roots that its log names in no later entry and ordered a joining entry of
   * before it: a `Remove` of an account never a member names a root that was never one's, which
   * discloses the log to no one.
   */
  async #removal(principal: string, head: Head, named: Named): Promise<number | undefined> {
    let removal: number | undefined;
    for await (const account of this.ctx.db
      .query("keyrings")
      .withIndex("by_user", (q) => q.eq("user", principal))) {
      let removed: number | undefined;
      for await (const row of this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_member_and_at", (q) =>
          q.eq("keyring", head._id).eq("member", account.root),
        )
        .order("desc")) {
        if (!(await named.logged(row))) continue;
        if (removed === undefined) {
          if (row.removed !== true) break;
          removed = row.at;
        } else if (row.removed !== true) {
          removal = Math.max(removal ?? removed, removed);
          break;
        }
      }
    }
    return removal;
  }

  /**
   * {@link Appended}: the refusal of a read of the audience `head` by a caller it names no
   * member. Where it ordered the `Remove` of one of the caller's account roots (`#removal`), the
   * refusal carries the log from `from` through that `Remove`, at most `count` entries, with the
   * length one past it: entries ordered while the account was a member, so the caller's device
   * verifies its removal as it verifies any read, and the refusal is the event it learns it by.
   */
  async #departed(principal: string, head: Head, { from, count }: { from: number; count: number }) {
    const named = new Named(this.ctx, head._id, false);
    const removal = await this.#removal(principal, head, named);
    const message = `keyring ${head.root} does not name the caller a member`;
    if (removal === undefined) return refused(message);
    const entries: Array<Infer<ReturnType<typeof entryValidator>>> = [];
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) =>
        q.eq("keyring", head._id).gte("at", from).lte("at", removal),
      )) {
      if (entries.length === count) break;
      if (await named.logged(row)) entries.push({ at: row.at, bytes: row.bytes });
    }
    return removedRefused(message, { length: removal + 1, entries });
  }

  /**
   * {@link Invited}: the keyring `#member` lets the caller read, or the audience of the invite
   * `token` names, which a caller naming it reads while the invite is open or holds its join.
   */
  async #readable(principal: string, root: string, token: string | undefined): Promise<Head> {
    if (token !== undefined) {
      const invite = await this.#token(token);
      if (invite.state === "void" || (invite.state !== "open" && invite.user !== principal))
        throw refused(`invite ${token} is spent, voided or holds another account's join`);
      const head = await this.#head(root);
      if (head !== null && head._id === invite.keyring) return head;
    }
    return this.#member(principal, root);
  }

  /** Whether `head` names the caller a member: its account's user, or one of its account roots. */
  async #joined(principal: string, head: Head): Promise<boolean> {
    return (await this.#seat(principal, head)) === "member";
  }

  /**
   * The seat `head` gives the caller: a member as its account's user or by one of its account
   * roots joined, else a sealer by one of them seated so ({@link Sealer}).
   */
  async #seat(principal: string, head: Head): Promise<Seat | undefined> {
    if (head.user !== undefined) return head.user === principal ? "member" : undefined;
    const named = new Named(this.ctx, head._id, false);
    let seat: Seat | undefined;
    for await (const account of this.ctx.db
      .query("keyrings")
      .withIndex("by_user", (q) => q.eq("user", principal))) {
      const held = await named.seat(account.root);
      if (held === "member") return held;
      seat ??= held;
    }
    return seat;
  }

  /**
   * Whether the keyring holds `member` joined at this place in the call: as the call's entries
   * left it, or as the keyring held it, its joined members read once as one range
   * ({@link Keyring}), so a generation wrapped to every member costs one read, not one a member.
   */
  async #holds(head: Head, member: string, known: Known, joined: Joined): Promise<boolean> {
    const moved = known.members.get(member);
    if (moved !== undefined) return moved;
    known.joined ??= await joined.members(head._id);
    return known.joined.has(member);
  }

  /** Whether an account's log holds `member` joined. */
  async #added(head: Head, member: Uint8Array): Promise<boolean> {
    const seat = await this.ctx.db
      .query("seats")
      .withIndex("by_keyring_and_member", (q) =>
        q.eq("keyring", head._id).eq("member", Hex.encode(member)),
      )
      .first();
    return seat?.joined === true;
  }

  /**
   * {@link Attributed}: the account log whose member `signer` is, one the caller is authenticated
   * to sign as, read from what the component holds joined: in an account's log, whose user the
   * caller is, that log while it holds `signer` joined; in an audience, the one of the caller's
   * account logs that holds the device `signer` joined.
   */
  async #signs(
    head: Head,
    principal: string,
    signer: Uint8Array,
    known: Known,
    joined: Joined,
  ): Promise<Head | undefined> {
    const device = Hex.encode(signer);
    if (head.user !== undefined)
      return (await this.#holds(head, device, known, joined)) ? head : undefined;
    if (known.signers.has(device)) return known.signers.get(device);
    let signs: Head | undefined;
    for await (const account of this.ctx.db
      .query("keyrings")
      .withIndex("by_user", (q) => q.eq("user", principal)))
      if (await this.#added(account, signer)) {
        signs = account;
        break;
      }
    known.signers.set(device, signs);
    return signs;
  }

  /**
   * {@link Attributed}: a root's signer, its own member device for an account's, a device the
   * account it names as its member holds joined for an audience's, whose principal `#root`
   * checked; that account's log, or the account's own.
   */
  async #rooted(head: Head, member: Member, signer: Uint8Array): Promise<Head | undefined> {
    if (head.user !== undefined)
      return member.kind === "device" && Hex.encode(member.key) === Hex.encode(signer)
        ? head
        : undefined;
    const account = await this.#head(Hex.encode(member.key));
    return account !== null && (await this.#added(account, signer)) ? account : undefined;
  }

  /**
   * {@link Anchored}: whether `account`'s log holds the entry `anchor` names: its length within
   * the log, and the digest of the entry ending that prefix its tip.
   */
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

  /** Whether `root` is one of the caller's account roots. */
  async #owns(principal: string, root: string): Promise<boolean> {
    return (await this.#head(root))?.user === principal;
  }

  async #head(root: string): Promise<Head | null> {
    return this.ctx.db
      .query("keyrings")
      .withIndex("by_root", (q) => q.eq("root", root))
      .unique();
  }

  /** {@link Retained}: a superseded generation's wraps go with the `Key` that supersedes it. */
  async #drop(ctx: MutationCtx, keyring: Id<"keyrings">, key: string): Promise<void> {
    for await (const wrap of ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) => q.eq("keyring", keyring).eq("key", key)))
      await ctx.db.delete("wraps", wrap._id);
  }

  /**
   * A generation's wrap, one a member: a generation the call itself keys holds no wrap but those
   * the call files, so only an older one's are read for a second.
   */
  async #wrap(
    ctx: MutationCtx,
    head: Head,
    key: string | undefined,
    wrap: Infer<ReturnType<typeof wrapValidator>>,
    known: Known,
  ): Promise<void> {
    if (wrap.key !== key) throw refused(`a wrap of a generation not the newest of ${head.root}`);
    if (wrap.filed === true)
      throw refused(`a filed wrap of ${head.root} outside its generation's staging`);
    Keyrings.#decoded(wrap.bytes, readWrap, "a wrap");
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
    await ctx.db.insert("wraps", { keyring: head._id, ...wrap });
  }

  async #sender(
    ctx: MutationCtx,
    keyring: Id<"keyrings">,
    sender: Infer<ReturnType<typeof senderValidator>>,
  ): Promise<void> {
    if (!SENDER_ID.test(sender.sender)) throw refused(`a sender record under no sender id`);
    Keyrings.#decoded(sender.bytes, readSender, "a sender record");
    const generation = await ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", keyring).eq("key", sender.key))
      .first();
    if (generation === null) throw refused(`a sender record of no generation ${sender.key}`);
    const held = await ctx.db
      .query("senders")
      .withIndex("by_keyring_and_key_and_sender", (q) =>
        q.eq("keyring", keyring).eq("key", sender.key).eq("sender", sender.sender),
      )
      .unique();
    if (held === null) {
      await ctx.db.insert("senders", { keyring, ...sender });
      return;
    }
    // A device sends its own record again after a restart lost the answer: the same bytes are
    // the record it already filed (docs/spec/sync/keys.yaml, Appended).
    if (Hex.encode(held.bytes) !== Hex.encode(sender.bytes))
      throw refused(`a second sender record ${sender.sender}`);
  }

  /** The seat an `Add` of `member` gives it in an audience ({@link Sealer}). */
  /** {@link Retained} */
  static key(this: void, head: Head): string | undefined {
    return head.status.kind === "keyed" || head.status.kind === "succeeded"
      ? head.status.key
      : undefined;
  }

  static #seated(this: void, member: Member): Seat {
    return member.kind === "sealer" ? "sealer" : "member";
  }

  /**
   * The members a `Remove` of this call is followed by an `Add` of: that pair changes nothing the
   * log names, so it is written and no seat moves.
   */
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

  /**
   * {@link Strict}: whether an entry's signature verifies by the signer its body names, over the
   * signed-entry prefix and the body, neither the key nor `R` of small order.
   */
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
      // A key that is no point on the curve signs nothing.
      return false;
    }
  }

  /**
   * {@link Invited}: whether `proof` is the invite key `key`'s over the `Invite`'s digest and the
   * joining account, verified as {@link Strict} has it.
   */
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
      // A key that is no point on the curve signs nothing.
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
  static #entry(
    this: void,
    buffer: ArrayBuffer,
  ): { entry: Entry; bytes: ArrayBuffer; digest: string } {
    const bytes = new Uint8Array(buffer);
    const entry = Keyrings.#decoded(buffer, readEntry, "an entry");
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

  /** `bytes` read whole by `read`, or refused: the deployment reads only the generated layout. */
  static #decoded<T>(this: void, bytes: ArrayBuffer, read: (input: Reader) => T, what: string): T {
    try {
      if (Suite.decode(new Uint8Array(bytes)) === undefined)
        throw unsuited(`${what} names a suite this version does not read.`);
      const input = new Reader(new Uint8Array(bytes));
      const value = read(input);
      input.finish();
      return value;
    } catch (error) {
      if (error instanceof EmbeddedError)
        throw refused(`${what} the layout refuses: ${error.message}`);
      throw error;
    }
  }
}

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
