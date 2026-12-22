import { v, type Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { type Entry, readWrap } from "../lib/sealed";
import { Suite } from "../lib/suite";
import type { wrapValidator } from "./keyring";
import type { Named } from "./named";
import type { Standings } from "./standings";
import type { Doc, MutationCtx } from "./server";
import type { Paged, Sealer, Staged as Rule } from "../../../../docs/spec/sync/keys.yaml";

export const stagingStateValidator = () =>
  v.union(
    v.literal("live"),
    v.literal("keyed"),
    v.literal("superseded"),
    v.literal("reaped"),
    v.literal("tainted"),
  );

type Stage = Doc<"stagings">;
type Wrap = Infer<ReturnType<typeof wrapValidator>>;
export type Signed = { entry: Entry; bytes: ArrayBuffer; digest: string };

/** {@link Rule}, {@link Paged} */
export class Staged {
  readonly #stagings = new Map<string, Stage | null>();
  #reaping = false;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly keyring: Doc<"keyrings">,
    private readonly named: Named,
    private readonly standings: Standings,
  ) {}

  /** docs/spec/sync/keys.yaml, Retained */
  get reaping(): boolean {
    return this.#reaping;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async stage(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    removes: Signed[],
  ): Promise<void> {
    const logged = await this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .first();
    if (logged !== null) throw refused(`a staging of generation ${key}, which the log holds`);
    const head = await this.#head(key, device, account);
    if (removes.length > 0) await this.#run(head, removes);
    else if (head.count > 0 && head.base === this.keyring.head) this.named.commit(key, head.run);
    await this.#file(head, wraps);
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async run(key: string, prev: string): Promise<Stage | undefined> {
    const head = await this.#staging(key);
    if (head?.state !== "live" || head.count === 0) return undefined;
    if (head.base !== this.keyring.head || head.tip !== prev) return undefined;
    this.named.commit(key, head.run);
    return head;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async key(
    key: string,
    device: string,
    account: string,
    wraps: Wrap[],
    members: number,
    previous: string | undefined,
  ): Promise<void> {
    const head = await this.#head(key, device, account);
    const staged = await this.#file(head, wraps);
    if (staged !== members)
      throw refused(`a key of ${staged} staged wraps for ${members} members of ${this.#root}`);
    await this.ctx.db.patch("stagings", head._id, { state: "keyed" });
    head.state = "keyed";
    for (const other of await this.#lives()) await this.#end(other, "reaped");
    if (previous === undefined) return;
    const before = await this.#staging(previous);
    if (before?.state === "keyed") await this.#end(before, "superseded");
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async removed(member: string): Promise<void> {
    for await (const { key } of this.ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_member_and_generations", (q) =>
        q
          .eq("keyring", this.keyring._id)
          .eq("member", member)
          .eq("generations", this.keyring.generations),
      )) {
      const head = await this.#staging(key);
      if (head?.state === "live") await this.#end(head, "tainted");
    }
  }

  /** {@link Sealer} */
  async #run(head: Stage, removes: Signed[]): Promise<void> {
    const first = removes[0];
    if (first === undefined) return;
    if (Hex.encode(first.entry.body.prev) === this.keyring.head) {
      if (head.count > 0) this.#reaping = true;
      head.run += 1;
      head.base = this.keyring.head;
      head.from = this.keyring.length;
      head.count = 0;
      head.sealers = 0;
      head.tip = this.keyring.head;
    } else if (head.base !== this.keyring.head)
      throw refused(`a staged run of ${this.#root} the log has moved past`);
    this.named.commit(head.key, head.run);
    for (const { entry, bytes, digest } of removes) {
      if (Hex.encode(entry.body.prev) !== head.tip)
        throw refused(`a staged entry whose prev is not its run's tip in ${this.#root}`);
      const { op } = entry.body;
      if (op.op !== "remove") throw refused(`a staged \`${op.op}\`, which only a call appends`);
      const member = Hex.encode(op.member.key);
      const seat = await this.named.remove(member);
      if (seat === undefined)
        throw refused(`a staged \`Remove\` of ${member}, which ${this.#root} does not name`);
      if (seat === "sealer") head.sealers = (head.sealers ?? 0) + 1;
      if (await this.#wrapped(head.key, member))
        throw refused(`a staged \`Remove\` of ${member}, whom its staging wraps`);
      await this.ctx.db.insert("entries", {
        keyring: this.keyring._id,
        at: head.from + head.count,
        bytes,
        generations: this.keyring.generations,
        removals: this.keyring.removals + head.count + 1,
        member,
        removed: true,
        staged: head.key,
        run: head.run,
      });
      await this.standings.stage(this.named, member, head.from, {
        key: head.key,
        run: head.run,
        at: head.from + head.count,
      });
      head.count += 1;
      head.tip = digest;
    }
    const { run, base, from, count, sealers, tip } = head;
    await this.ctx.db.patch("stagings", head._id, { run, base, from, count, sealers, tip });
  }

  async #wrapped(key: string, member: string): Promise<boolean> {
    const wrap = await this.ctx.db
      .query("wraps")
      .withIndex("by_keyring_and_key_and_member", (q) =>
        q.eq("keyring", this.keyring._id).eq("key", key).eq("member", member),
      )
      .unique();
    return wrap !== null;
  }

  async #end(head: Stage, state: "reaped" | "superseded" | "tainted"): Promise<void> {
    await this.ctx.db.patch("stagings", head._id, { state });
    head.state = state;
    this.#stagings.set(head.key, head);
    this.#reaping = true;
  }

  async #lives(device?: string): Promise<Stage[]> {
    return await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_state_and_device", (q) => {
        const live = q.eq("keyring", this.keyring._id).eq("state", "live");
        return device === undefined ? live : live.eq("device", device);
      })
      .collect();
  }

  async #staging(key: string): Promise<Stage | null> {
    const held = this.#stagings.get(key);
    if (held !== undefined) return held;
    const read = await this.ctx.db
      .query("stagings")
      .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring._id).eq("key", key))
      .unique();
    this.#stagings.set(key, read);
    return read;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async #head(key: string, device: string, account: string): Promise<Stage> {
    const held = await this.#staging(key);
    if (held !== null) {
      if (held.state !== "live")
        throw refused(`generation ${key} of ${this.#root} is ${held.state}, staged no more`);
      if (held.device !== device || held.account !== account)
        throw refused(`generation ${key} of ${this.#root} staged by another device`);
      return held;
    }
    for (const other of await this.#lives(device)) await this.#end(other, "reaped");
    const id = await this.ctx.db.insert("stagings", {
      keyring: this.keyring._id,
      key,
      device,
      account,
      staged: 0,
      state: "live",
      run: 0,
      base: this.keyring.head,
      from: this.keyring.length,
      count: 0,
      tip: this.keyring.head,
    });
    const head = await this.ctx.db.get("stagings", id);
    if (head === null) throw refused(`generation ${key} of ${this.#root} was not staged`);
    this.#stagings.set(key, head);
    return head;
  }

  /** docs/spec/sync/keys.yaml, Staged */
  async #file(head: Stage, wraps: Wrap[]): Promise<number> {
    let staged = head.staged;
    for (const wrap of wraps) {
      if (wrap.key !== head.key)
        throw refused(`a wrap of ${wrap.key} beside the generation ${head.key} it stages`);
      ensureWrap(wrap.bytes);
      if (Hex.decode(wrap.member)?.length !== 32 || wrap.recipient.byteLength !== 32)
        throw refused("a wrap's member or recipient is not 32 bytes");
      if (!(await this.named.holds(wrap.member)))
        throw refused(`a staged wrap to ${wrap.member}, which ${this.#root} does not name`);
      const held = await this.ctx.db
        .query("wraps")
        .withIndex("by_keyring_and_key_and_member", (q) =>
          q.eq("keyring", this.keyring._id).eq("key", head.key).eq("member", wrap.member),
        )
        .unique();
      if (held !== null) {
        if (
          same(held.bytes, wrap.bytes) &&
          same(held.recipient, wrap.recipient) &&
          held.kind === wrap.kind &&
          held.filed === wrap.filed
        )
          continue;
        throw refused(`a second wrap to ${wrap.member} of ${this.#root}`);
      }
      await this.ctx.db.insert("wraps", {
        keyring: this.keyring._id,
        ...wrap,
        generations: this.keyring.generations,
      });
      staged += 1;
    }
    if (staged !== head.staged) {
      await this.ctx.db.patch("stagings", head._id, { staged });
      head.staged = staged;
    }
    return staged;
  }

  get #root(): string {
    return this.keyring.root;
  }
}

function same(left: ArrayBuffer, right: ArrayBuffer): boolean {
  return Hex.encode(new Uint8Array(left)) === Hex.encode(new Uint8Array(right));
}

function ensureWrap(bytes: ArrayBuffer): void {
  try {
    if (Suite.decode(new Uint8Array(bytes)) === undefined)
      throw unsuited("a wrap names a suite this version does not read.");
    const input = new Reader(new Uint8Array(bytes));
    readWrap(input);
    input.finish();
  } catch (error) {
    if (error instanceof EmbeddedError)
      throw refused(`a wrap the layout refuses: ${error.message}`);
    throw error;
  }
}

function refused(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
