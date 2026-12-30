import { ConvexError, v, type Infer, type Value } from "convex/values";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import {
  EmbeddedError,
  EmbeddedInvariantError,
  hostedError,
  removedRefused,
  senderRefused,
  unsuited,
} from "../lib/error";
import { Reader } from "../lib/reader";
import { Suite, SUITES } from "../lib/suite";
import { Published } from "../lib/published";
import { Writer as Bytes } from "../lib/writer";
import { Audience, type Mint, type Stager } from "./audience";
import type { Decision } from "./carrier";
import { Joined, type Role } from "./joined";
import { Filings } from "./filings";
import { Reaper } from "./reaper";
import { Staged, unwrappedValidator } from "./staged";
import { Roots } from "./roots";
import { Stamp } from "./stamp";
import {
  type Entry,
  type Member,
  type Op,
  readEntry,
  readSender,
  readWrap,
  writePublic,
} from "../lib/sealed";
import type { Doc, Id, MutationCtx, QueryCtx } from "./server";
import type { Named as NamedLaw, Rooted, Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Homes } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Appended,
  Approved,
  Attributed,
  Borne,
  Headed,
  Hosted,
  Invited,
  Keyring as Log,
  Declined,
  Filed,
  Once,
  Ordered,
  Paged,
  Readded,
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
  });
export const senderValidator = () =>
  v.object({ key: v.string(), sender: v.string(), bytes: v.bytes() });
/** {@link Invited} */
export const inviteValidator = () =>
  v.object({
    token: v.string(),
    escrow: v.optional(v.object({ key: v.string(), bytes: v.bytes() })),
  });
/** {@link Invited} */
export const escrowValidator = () =>
  v.object({ invite: v.string(), key: v.string(), bytes: v.bytes() });
/** {@link Staging} */
export const stageValidator = () => v.object({ key: v.string(), device: v.string() });
/** {@link Staging} */
export const claimValidator = () =>
  v.union(
    v.object({ key: v.string(), member: v.string(), claim: unwrappedValidator() }),
    v.object({ claim: v.literal("node"), node: v.number() }),
  );
export const appendedValidator = () =>
  v.object({
    root: v.optional(v.string()),
    /** docs/spec/sync/keys.yaml, Appended */
    replaces: v.optional(v.string()),
    entries: v.array(v.bytes()),
    wraps: v.array(wrapValidator()),
    claims: v.optional(v.array(claimValidator())),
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
/** {@link Sealer} */
export type Seat = "member" | "sealer";
/** {@link Paged} */
type Known = {
  members: Map<string, boolean>;
  roles: Map<string, Role | undefined>;
  signers: Map<string, Head | undefined>;
  fresh: Set<string>;
  wrapped: Set<string>;
  signed: Set<string>;
};
/** {@link Appended} */
type Draft = {
  readonly ctx: MutationCtx;
  readonly call: Append;
  readonly head: Head;
  readonly joining: boolean;
  readonly joined: Joined;
  readonly staged: Staged;
  readonly known: Known;
  readonly outrun: Array<Id<"keyrings">>;
  key: string | undefined;
};
type Fields = Pick<Doc<"entries">, "member" | "removed" | "key" | "name">;
/** {@link Appended} */
type Counted = {
  readonly tip: string;
  readonly length: number;
  readonly generations: number;
  readonly removals: number;
  readonly keyed: string | undefined;
};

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
          fold: undefined,
        }
      : joining
        ? { head: await this.#audience(call.root), seat: "member" as const, fold: undefined }
        : first === undefined
          ? await this.#stood(call.principal, call.root, refuse)
          : await this.#signing(call.principal, call.root, first, refuse);
    const { head, seat } = admitted;
    // {@link Filed}
    if (
      sending &&
      (seat === undefined || head.status.kind === "reaped") &&
      (await this.#refiled(call, head))
    )
      return { filed: true };
    // docs/spec/sync/keys.yaml, Anchored
    const claiming =
      entries.length === 0 &&
      call.wraps.length === 0 &&
      call.senders.length === 0 &&
      call.stage === undefined;
    if (seat === undefined && !(claiming && admitted.fold?.bounded(head) !== undefined))
      throw refuse(DENIED);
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
    const fold = head.user === undefined ? (admitted.fold ?? new Audience(ctx, head)) : undefined;
    // {@link Staging}
    if (
      fold === undefined &&
      first?.entry.body.op.op === "add" &&
      (await this.#seated(head, fold, first.entry))
    )
      return { root: head.root, head: head.head, length: head.length };
    // {@link Approved}
    if (
      first?.entry.body.op.op === "approved" &&
      fold === undefined &&
      (await this.#added(head._id, first.entry.body.op.member)) !== undefined
    )
      return { root: head.root, head: head.head, length: head.length };
    let { length, generations, removals } = head;
    let tip = head.head;
    const superseded = new Set<string>();
    let keyed: string | undefined;
    const draft: Draft = {
      ctx,
      call,
      head,
      joining,
      joined: new Joined(ctx, head.user),
      staged: new Staged(ctx, head),
      known: {
        members: new Map(),
        roles: new Map(),
        signers: new Map(),
        fresh: new Set(),
        wrapped: new Set(),
        signed: new Set(),
      },
      outrun: [],
      key: Keyrings.key(head),
    };
    if (fold === undefined)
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
        }
        if (op.op === "remove") removals += 1;
        await ctx.db.insert("entries", {
          keyring: head._id,
          at: length,
          bytes,
          generations,
          removals,
          ...fields,
        });
        await new Audience(ctx, head).tenures(ctx, entry.body, bytes, length);
        draft.key = generation ?? draft.key;
        tip = digest;
        length += 1;
      }
    else {
      const counted = await this.#order(draft, fold, entries);
      if (counted === undefined) return { root: head.root, head: head.head, length: head.length };
      ({ tip, length, generations, removals, keyed } = counted);
    }
    if (call.escrows !== undefined && call.escrows.length > 0) {
      if (fold === undefined || keyed === undefined)
        throw refused(`escrows beside no \`Key\` of audience ${head.root}`);
      for (const escrow of call.escrows) await this.#escrow(ctx, head, fold, keyed, escrow);
    }
    const { joined, known, outrun, key } = draft;
    // docs/spec/sync/keys.yaml, Retained, Readded
    if (key !== undefined && !known.fresh.has(key))
      for (const { entry } of entries) {
        const { op } = entry.body;
        if (op.op !== "remove") continue;
        const member = Hex.encode(op.member.key);
        // {@link Retained}
        const kept =
          fold === undefined
            ? await joined.holds(head._id, member)
            : known.members.get(member) === true && (await Keyrings.#holds(fold, member));
        if (!kept) await this.#unwrap(ctx, head._id, key, member);
      }
    if (fold !== undefined) {
      const claimed = keyed ?? call.stage?.key;
      for (const wrap of call.wraps) {
        if (wrap.key === claimed) continue;
        if (await Keyrings.#holds(fold, wrap.member)) await this.#wrap(ctx, head, key, wrap, known);
      }
    } else {
      if (call.stage !== undefined) throw refused("a staging of an account's log");
      for (const old of superseded) await this.#drop(ctx, head._id, old);
      for (const wrap of await this.#present(head, key, call.wraps, known, joined))
        await this.#wrap(ctx, head, key, wrap, known);
    }
    for (const sender of call.senders) await this.#sender(ctx, head._id, sender, refuse);
    if (entries.length > 0)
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
        ...(fold?.head === undefined ? {} : { fold: fold.head }),
      });
    await this.#filed(ctx, call, head);
    const reaper = new Reaper(ctx);
    if (draft.staged.reaping) await reaper.start(head._id);
    for (const each of outrun) await reaper.start(each);
    return sending ? { filed: true } : { root: head.root, head: tip, length };
  }

  /** {@link Once} */
  async #seated(head: Head, fold: Audience | undefined, entry: Entry): Promise<boolean> {
    const { op } = entry.body;
    if (op.op !== "add") return false;
    if (fold === undefined) return (await this.#added(head._id, op.member.key)) !== undefined;
    const held = await fold.stands(Hex.encode(op.member.key));
    return held?.now === "member" && held.sealer === (op.member.kind === "sealer");
  }

  /** {@link Appended}, {@link Staging}, {@link Paged} */
  async #order(
    draft: Draft,
    fold: Audience,
    entries: readonly Signed[],
  ): Promise<Counted | undefined> {
    const { ctx, call, head, known, staged } = draft;
    const { stage } = call;
    let generation: string | undefined;
    let stager: Stager | undefined;
    for (const { entry } of entries) {
      const account = await this.#caller(draft, fold, entry.body);
      const { op, signer } = entry.body;
      if (op.op !== "key") continue;
      generation = Hex.encode(op.id);
      stager = { device: Hex.encode(signer), account };
    }
    const keyed = generation;
    if (keyed !== undefined && stage !== undefined && stage.key !== keyed)
      throw refused(`a staging of ${stage.key} beside the \`Key\` of ${keyed} in ${head.root}`);
    if (generation === undefined && stage !== undefined) {
      generation = stage.key;
      stager = await this.#stager(draft, stage);
    }
    const nodes = (call.claims ?? []).filter((claim) => claim.claim === "node");
    if (generation === undefined && (call.claims?.length ?? 0) > nodes.length)
      throw refused(`claims beside no staging of ${head.root}`);
    const claims = generation === undefined ? [] : Staged.claims(call, generation);
    let { length, generations, removals } = head;
    let tip = head.head;
    if (entries.length === 0 && claims.length === 0 && nodes.length === 0)
      return { tip, length, generations, removals, keyed };
    const staging = generation === undefined ? new Uint8Array(16) : Hex.decode(generation);
    if (staging?.length !== 16) throw refused(`a staging of no generation ${generation}`);
    const judged = await fold.judge({
      entries: entries.map(({ bytes }) => bytes),
      staging,
      claims: [...nodes, ...claims],
    });
    if (judged.kind === "refused") {
      await this.#refused(draft, fold, entries[0], judged.error);
      return undefined;
    }
    if (generation !== undefined && stager !== undefined)
      await staged.claim(generation, stager.device, stager.account);
    const superseded: string[] = [];
    let minted: Mint | undefined;
    for (const [at, { entry, bytes, digest }] of entries.entries()) {
      const logged = judged.logged[at];
      if (logged === undefined) throw new EmbeddedInvariantError(`no row of entry ${digest}`);
      const { op, from } = entry.body;
      if (op.op === "key") {
        if (draft.key === undefined) draft.outrun.push(...(await this.#first(ctx, head)));
        else superseded.push(draft.key);
        draft.key = Hex.encode(op.id);
        known.fresh.add(draft.key);
        generations += 1;
      }
      if (op.op === "remove") removals += 1;
      await ctx.db.insert("entries", {
        keyring: head._id,
        at: length,
        bytes,
        generations,
        removals,
        account: logged.account,
        fold: logged.fold,
        ...(logged.member === undefined ? {} : { member: logged.member }),
        ...(logged.name === undefined ? {} : { name: logged.name }),
        ...(op.op === "remove" ? { removed: true as const } : {}),
        ...(op.op === "key" ? { key: Hex.encode(op.id) } : {}),
      });
      if (logged.member !== undefined) known.members.set(logged.member, op.op !== "remove");
      if (op.op === "invited") await this.#spent(ctx, head, Hex.encode(op.invite));
      if (op.op === "invite") {
        if (from === undefined)
          minted = { invite: digest, row: await this.#mint(call, head, op, draft.key) };
        else {
          await this.#moved(ctx, head, Hex.encode(from.tip));
          fold.moved(Hex.encode(from.tip));
        }
      }
      tip = digest;
      length += 1;
    }
    await fold.write(ctx, judged.puts, { stager, minted });
    await staged.file(fold, claims);
    for (const key of superseded) await staged.supersede(key);
    return { tip, length, generations, removals, keyed };
  }

  /** {@link Attributed}, {@link Invited} */
  async #caller(
    draft: Draft,
    fold: Audience,
    { anchor, op, signer }: Entry["body"],
  ): Promise<string> {
    const { call, head, known } = draft;
    if (anchor === undefined) throw refused("an audience entry with no anchor");
    const account = Hex.encode(anchor.account);
    const signed = `${account}${Hex.encode(signer)}`;
    if (!known.signed.has(signed)) {
      const signs = await fold.account(account);
      if (signs?.user !== call.principal || (await this.#added(signs._id, signer)) !== "device")
        throw refused(`an entry of keyring ${head.root} signed by no member the caller signs as`);
      known.signed.add(signed);
    }
    if (op.op === "invited") {
      if (!draft.joining) throw refused("an `Invited` its call does not join by");
      const invite = await this.#minted(head, Hex.encode(op.invite));
      if (invite?.state !== "admitted" || invite.account !== account)
        throw refused(`an \`Invited\` of ${account} under no admitted join`);
    }
    return account;
  }

  /** {@link Staging} */
  async #refused(
    draft: Draft,
    fold: Audience,
    first: Signed | undefined,
    error: Error,
  ): Promise<void> {
    const { call, head, joining } = draft;
    if (first?.entry.body.op.op !== "root" && !joining) {
      const seat = await this.#seat(call.principal, head, fold);
      if (seat === undefined) throw refused(DENIED);
      if (seat === "sealer")
        throw refused(`keyring ${head.root} takes only sender records from its sealer`);
    }
    if (first?.entry.body.op.op !== "add" || !(await this.#seated(head, fold, first.entry)))
      throw error;
  }

  static #generation(this: void, op: Extract<Op, { op: "key" }>): Fields {
    const name = Published.decode(Bytes.encode((out) => writePublic(out, op.recipient)));
    return { key: Hex.encode(op.id), ...(name === undefined ? {} : { name }) };
  }

  /** {@link Appended}, {@link Sealer} */
  async #entry(draft: Draft, { entry }: Signed, at: number): Promise<Fields> {
    const { op } = entry.body;
    if ((op.op === "add" || op.op === "remove") && op.member.kind === "sealer")
      throw refused("a sealer in an account's log, which only an audience seats");
    if (op.op === "root") return await this.#rootEntry(draft, entry, op);
    if (op.op === "add") return await this.#addEntry(draft, entry, op);
    if (op.op === "remove") return await this.#removeEntry(draft, entry, op);
    if (op.op === "key") {
      await this.#attributed(draft, entry);
      return Keyrings.#generation(op);
    }
    return await this.#otherEntry(draft, entry, op, at);
  }

  /** {@link Rooted} */
  async #rootEntry(draft: Draft, entry: Entry, op: Extract<Op, { op: "root" }>): Promise<Fields> {
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    await this.#join(draft, member, "device");
    return { member };
  }

  /** {@link Attributed} */
  async #addEntry(draft: Draft, entry: Entry, op: Extract<Op, { op: "add" }>): Promise<Fields> {
    const { head, joined, known } = draft;
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    await this.#join(draft, member, op.member.kind === "recovery" ? "recovery" : "device");
    const signer = Hex.encode(entry.body.signer);
    if (known.roles.get(signer) === "link") {
      await joined.spend(head._id, signer);
      known.roles.set(signer, "spent");
    }
    return { member };
  }

  /** {@link Retained} */
  async #removeEntry(
    draft: Draft,
    entry: Entry,
    op: Extract<Op, { op: "remove" }>,
  ): Promise<Fields> {
    const { head, joined, known } = draft;
    await this.#attributed(draft, entry);
    const member = Hex.encode(op.member.key);
    await joined.leave(head._id, op.member.key);
    known.roles.set(member, undefined);
    known.members.set(member, false);
    return { member };
  }

  /** {@link Attributed}, {@link Approved} */
  async #otherEntry(
    draft: Draft,
    entry: Entry,
    op: Exclude<Op, { op: "root" | "add" | "remove" | "key" }>,
    at: number,
  ): Promise<Fields> {
    const { head, joined, known } = draft;
    if (op.op === "invite" || op.op === "invited" || op.op === "anchor")
      throw refused(`a \`${op.op}\` entry in an account's log, which only an audience holds`);
    if (op.op === "approved" && (at === 0 || draft.key === undefined))
      throw refused(`an \`Approved\` before the first \`Key\` of keyring ${head.root}`);
    await this.#attributed(draft, entry);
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

  /** {@link Attributed} */
  async #attributed(draft: Draft, entry: Entry): Promise<void> {
    const { call, head, known, joined } = draft;
    const { anchor, op, signer, from } = entry.body;
    if (anchor !== undefined) throw refused("an account entry with an anchor");
    if (from !== undefined)
      throw refused(`a re-appended entry in ${head.root}, which succeeds no log`);
    const signs =
      op.op === "root"
        ? Keyrings.#rooted(op.member, signer)
        : (await this.#signs(head, call.principal, signer, known, joined)) !== undefined;
    if (!signs)
      throw refused(`an entry of keyring ${head.root} signed by no member the caller signs as`);
    if (op.op === "root") return;
    const role = await this.#role(head, Hex.encode(signer), known, joined);
    const removed =
      op.op === "remove"
        ? await this.#role(head, Hex.encode(op.member.key), known, joined)
        : undefined;
    if (!Keyrings.#permits(role, op, signer, removed))
      throw refused(`an \`${op.op}\` entry of keyring ${head.root}, which its signer may not make`);
  }

  /** {@link Attributed} */
  async #join({ head, joined, known }: Draft, member: string, role: Role): Promise<void> {
    known.roles.set(member, await joined.join(head._id, member, role));
    known.members.set(member, true);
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
    // docs/spec/sync/keys.yaml, Invited
    if (invite.state === "joined" || (await new Audience(ctx, head).live(invite.invite)) === false)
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
    if (key !== undefined)
      await part("senders", async () => ({
        key,
        records: await this.sendersOf(head, key, "", count),
      }));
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
    const fold = new Audience(this.ctx, head);
    const joined =
      invite.state === "joined" &&
      invite.user === principal &&
      (await this.#seat(principal, head, fold)) === "member";
    const live = joined || (await Keyrings.#live(principal, invite, fold));
    // docs/spec/sync/keys.yaml, Invited
    if (live === undefined) return null;
    if (!live && fold.bounded(head) === undefined)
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

  /** {@link Invited} */
  #minted(head: Head, invite: string): Promise<Doc<"invites"> | null> {
    return this.ctx.db
      .query("invites")
      .withIndex("by_keyring_and_invite", (q) => q.eq("keyring", head._id).eq("invite", invite))
      .unique();
  }

  /** {@link Reappended} */
  async #moved(ctx: MutationCtx, head: Head, digest: string): Promise<void> {
    const old = head.succeeds === undefined ? null : await this.#head(head.succeeds);
    const invite = old === null ? null : await this.#minted(old, digest);
    if (
      old === null ||
      invite === null ||
      invite.state === "joined" ||
      !(await new Audience(ctx, old).live(digest))
    )
      throw refused(`a re-append of invite ${digest}, which is not live`);
    await ctx.db.patch("invites", invite._id, { keyring: head._id });
  }

  /** {@link Invited} */
  async #mint(
    call: Append,
    head: Head,
    op: Extract<Op, { op: "invite" }>,
    key: string | undefined,
  ): Promise<Mint["row"]> {
    const registered = call.invite;
    if (registered === undefined || !TOKEN.test(registered.token))
      throw refused("an `Invite` registering no token");
    const { escrow } = registered;
    if (
      (escrow === undefined) !== (key === undefined) ||
      (escrow !== undefined && escrow.key !== key)
    )
      throw refused(`an \`Invite\` of ${head.root} escrowing other than its newest generation`);
    if (escrow !== undefined) Keyrings.decoded(escrow.bytes, readWrap, "an escrow");
    if ((await this.#registered(registered.token)) !== null)
      throw refused(`a second invite of token ${registered.token}`);
    return {
      key: Hex.encode(op.key),
      token: registered.token,
      ...(escrow === undefined ? {} : { escrow }),
    };
  }

  /** {@link Invited} */
  async #escrow(
    ctx: MutationCtx,
    head: Head,
    fold: Audience,
    keyed: string,
    escrow: Infer<ReturnType<typeof escrowValidator>>,
  ): Promise<void> {
    if (escrow.key !== keyed)
      throw refused(`an escrow of ${head.root} other than the generation its call keys`);
    Keyrings.decoded(escrow.bytes, readWrap, "an escrow");
    const invite = await this.#minted(head, escrow.invite);
    if (invite === null) throw refused(`an escrow of no invite ${escrow.invite} of ${head.root}`);
    if (invite.state === "joined" || (await fold.live(escrow.invite)) === false) return;
    await ctx.db.patch("invites", invite._id, {
      escrow: { key: escrow.key, bytes: escrow.bytes },
    });
  }

  /** {@link Invited} */
  async #spent(ctx: MutationCtx, head: Head, digest: string): Promise<void> {
    const invite = await this.#minted(head, digest);
    if (invite !== null) await ctx.db.patch("invites", invite._id, { state: "joined" });
  }

  /** {@link Staging} */
  async #stager(draft: Draft, stage: Infer<ReturnType<typeof stageValidator>>): Promise<Stager> {
    const { call, head, known, joined } = draft;
    const device = Hex.decode(stage.device);
    const signs =
      device?.length === 32
        ? await this.#signs(head, call.principal, device, known, joined)
        : undefined;
    if (signs === undefined)
      throw refused(`a staging of keyring ${head.root} by no device the caller signs as`);
    return { device: stage.device, account: signs.root };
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
      if (member !== undefined && (await this.#joinedAs(head, Hex.encode(member), known, joined)))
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
      entries: await this.#page(head, { from, count }, head.length),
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
    const wrap = await Staged.wrap(this.ctx.db, head._id, key, member);
    return wrap === null || !("bytes" in wrap)
      ? null
      : { key, recipient: wrap.recipient, bytes: wrap.bytes };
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
    const { head, seat, fold } = await this.#admitted(principal, root);
    if (head.user !== undefined || seat !== "member") throw refused(DENIED);
    const homes: Array<{ key: string; relay?: string }> = [];
    for (const key of new Set(keys)) {
      const listed = await this.ctx.db
        .query("directory")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (listed === null) continue;
      for await (const account of this.#seating(key)) {
        if (!(await Keyrings.#holds(fold, account.root))) continue;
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
    if (head === null) return undefined;
    const fold = new Audience(this.ctx, head);
    return (await this.#seat(principal, head, fold)) === undefined ? fold.bounded(head) : head;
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
  async #logged(head: Head, at: number): Promise<Doc<"entries"> | undefined> {
    return (await Audience.entry(this.ctx.db, head._id, at)) ?? undefined;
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
  ): Promise<{ head: Head; seat: Seat; fold: Audience }> {
    const { head, seat, fold } = await this.#stood(principal, root, refused);
    if (seat === undefined) throw refused(DENIED);
    return { head, seat, fold };
  }

  /** {@link Appended} */
  async #signing(
    principal: string,
    root: string | undefined,
    { entry }: Signed,
    refuse: Refuse,
  ): Promise<{ head: Head; seat: Seat | undefined; fold: Audience }> {
    const { head, fold } = await this.#folded(root, refuse);
    const { anchor } = entry.body;
    const user =
      head.user ??
      (anchor === undefined ? undefined : (await fold.account(Hex.encode(anchor.account)))?.user);
    return { head, seat: user === principal ? "member" : undefined, fold };
  }

  /** {@link Appended} */
  async #stood(
    principal: string,
    root: string | undefined,
    refuse: Refuse,
  ): Promise<{ head: Head; seat: Seat | undefined; fold: Audience }> {
    const { head, fold } = await this.#folded(root, refuse);
    return { head, seat: await this.#seat(principal, head, fold), fold };
  }

  /** {@link Appended} */
  async #folded(root: string | undefined, refuse: Refuse): Promise<{ head: Head; fold: Audience }> {
    const head = root === undefined ? null : await this.#head(root);
    if (head === null) throw refuse(DENIED);
    return { head, fold: new Audience(this.ctx, head) };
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
      const fold = new Audience(this.ctx, head);
      if ((await this.#seat(principal, head, fold)) !== undefined) return head;
      const unsettled = fold.bounded(head);
      if (unsettled === undefined) throw await this.#departed(principal, head, fold, page);
      return unsettled;
    }
    const audience = await this.#through(principal, via, token);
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

  /** {@link Appended} */
  async #through(principal: string, via: string, token: string | undefined): Promise<Head> {
    const head = await this.#head(via);
    if (head === null) throw refused(DENIED);
    if (await this.#opens(principal, head, token)) return head;
    const fold = new Audience(this.ctx, head);
    if (
      (await this.#seat(principal, head, fold)) === undefined &&
      (await this.#removal(principal, fold)) === undefined &&
      fold.bounded(head) === undefined
    )
      throw refused(DENIED);
    return head;
  }

  /** {@link Appended} */
  async #removal(principal: string, fold: Audience): Promise<number | undefined> {
    let removal: number | undefined;
    for await (const account of this.#accounts(principal)) {
      const left = (await fold.stands(account.root))?.left;
      if (left !== undefined) removal = Math.max(removal ?? left, left);
    }
    return removal;
  }

  /** {@link Appended} */
  async #departed(
    principal: string,
    head: Head,
    fold: Audience,
    { from, count }: { from: number; count: number },
  ) {
    const removal = await this.#removal(principal, fold);
    if (removal === undefined) return refused(DENIED);
    const entries = await this.#page(head, { from, count }, removal + 1);
    return removedRefused(DENIED, { length: removal + 1, entries });
  }

  /** {@link Appended} */
  async #page(
    head: Head,
    { from, count }: { from: number; count: number },
    end: number,
  ): Promise<Array<Infer<ReturnType<typeof entryValidator>>>> {
    const rows = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_at", (q) =>
        q.eq("keyring", head._id).gte("at", from).lt("at", end),
      )
      .take(count);
    return rows.map(({ at, bytes }) => ({ at, bytes }));
  }

  /** {@link Invited} */
  async #opens(principal: string, head: Head, token: string | undefined): Promise<boolean> {
    if (token === undefined || !TOKEN.test(token)) return false;
    const invite = await this.#registered(token);
    return (
      invite !== null &&
      invite.keyring === head._id &&
      (await Keyrings.#live(principal, invite, new Audience(this.ctx, head))) === true
    );
  }

  /** {@link Invited} */
  static async #live(
    this: void,
    principal: string,
    invite: Doc<"invites">,
    fold: Audience,
  ): Promise<boolean | undefined> {
    if (invite.state === "joined" || (invite.state !== "open" && invite.user !== principal))
      return false;
    return await fold.live(invite.invite);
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
    fold = new Audience(this.ctx, head),
  ): Promise<Seat | undefined> {
    if (head.user !== undefined) return head.user === principal ? "member" : undefined;
    let seat: Seat | undefined;
    for await (const account of this.#accounts(principal)) {
      const held = await fold.stands(account.root);
      if (held?.now !== "member") continue;
      if (!held.sealer) return "member";
      seat = "sealer";
    }
    return seat;
  }

  /** {@link Paged} */
  static async #holds(this: void, fold: Audience, member: string): Promise<boolean> {
    const held = await fold.stands(member);
    return held?.now === "member" && !held.sealer;
  }

  /** {@link Paged} */
  async #joinedAs(head: Head, member: string, known: Known, joined: Joined): Promise<boolean> {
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
      op.op === "add" && op.member.kind === kind && op.via.length === 0 && op.public !== undefined;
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

  /** {@link Attributed} */
  static #rooted(this: void, member: Member, signer: Uint8Array): boolean {
    return member.kind === "device" && Hex.encode(member.key) === Hex.encode(signer);
  }

  async #owns(principal: string, root: string): Promise<boolean> {
    return (await this.#head(root))?.user === principal;
  }

  async #head(root: string): Promise<Head | null> {
    return await Audience.log(this.ctx.db, root);
  }

  /** {@link Retained} */
  async #drop(ctx: MutationCtx, keyring: Id<"keyrings">, key: string): Promise<void> {
    for await (const wrap of ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) => q.eq("keyring", keyring).eq("key", key)))
      await ctx.db.delete("wraps", wrap._id);
  }

  /** {@link Retained}, {@link Readded} */
  async #unwrap(ctx: MutationCtx, keyring: Id<"keyrings">, key: string, member: string) {
    const wrap = await Staged.wrap(ctx.db, keyring, key, member);
    if (wrap !== null) await ctx.db.delete("wraps", wrap._id);
  }

  /** {@link Retained} */
  async #wrap(
    ctx: MutationCtx,
    head: Head,
    key: string | undefined,
    wrap: Infer<ReturnType<typeof wrapValidator>>,
    known: Known,
  ): Promise<void> {
    if (wrap.key !== key) throw refused(`a wrap of a generation not the newest of ${head.root}`);
    Keyrings.decoded(wrap.bytes, readWrap, "a wrap");
    if (Hex.decode(wrap.member)?.length !== 32 || wrap.recipient.byteLength !== 32)
      throw refused("a wrap's member or recipient is not 32 bytes");
    const held = known.fresh.has(wrap.key)
      ? null
      : await Staged.wrap(ctx.db, head._id, wrap.key, wrap.member);
    if (known.wrapped.has(wrap.member) || (held !== null && "bytes" in held))
      throw refused(`a second wrap to ${wrap.member} of ${head.root}`);
    known.wrapped.add(wrap.member);
    const row = { keyring: head._id, ...wrap };
    if (held === null) await ctx.db.insert("wraps", row);
    else await ctx.db.replace("wraps", held._id, row);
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
  static entry(this: void, buffer: ArrayBuffer): Signed {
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

/** {@link Suited} */
type Signed = { entry: Entry; bytes: ArrayBuffer; digest: string };

/** {@link Declined} */
type Refuse = typeof refused | typeof senderRefused;

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
