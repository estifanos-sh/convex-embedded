/**
 * `admitted`: what a relay's subscription to `listed(key)` sees through a device's removal
 * ({@link Admitted}), over the component's own `directory` module and the `seats` its account log
 * keeps ({@link Appended}): a device lists its key; its account's `Remove` keeps its seat as
 * `joined: false` and deletes its row in the same commit, so `listed` answers `false` at that
 * version; its own row write is then refused `EMBEDDED_PEER_REFUSED` `identity`; a later `Add`
 * lets it list again; and a `Reset` unlists every device it dismisses. A `Remove` in one
 * principal's account log never unlists another principal's row of the same key (principles.yaml,
 * Authorization), nor refuses that key its own principal's row, and a seat another principal's
 * log gives a key lets no device its own account removed list again. A row's principal is its
 * partition key and a log's its user, as the product writes each, and a removed device's
 * published public goes with its row ({@link Requested}). A key no account log seats lists as it
 * always did: the relay admits a device the directory lists, never a session.
 */
import { ConvexError, v } from "convex/values";

import { Joined } from "../../src/component/joined";
import { internalMutation } from "../../src/component/server";
import { Hex } from "../../src/lib/digest";
import { Partition } from "../../src/lib/partition";
import { Published } from "../../src/lib/published";
import { writePublic } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { Registry } from "./registry";
import { Versions } from "./store";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";
import type { Appended } from "../../../../docs/spec/sync/keys.yaml";
import type { Requested } from "../../../../docs/spec/sync/seal.yaml";

const PRINCIPAL = "principal";

/** One account log's seat moves, each in a transaction of its own, as a keyring append makes it. */
const seat = internalMutation({
  args: {
    principal: v.string(),
    keyring: v.optional(v.id("keyrings")),
    member: v.string(),
    op: v.union(v.literal("add"), v.literal("remove"), v.literal("reset")),
  },
  returns: v.id("keyrings"),
  handler: async (ctx, { principal, keyring, member, op }) => {
    const held =
      keyring ??
      (await ctx.db.insert("keyrings", {
        root: "account",
        user: principal,
        head: "",
        length: 0,
        generations: 0,
        status: { kind: "staged" },
      }));
    const log = await ctx.db.get("keyrings", held);
    const joined = new Joined(ctx, log?.user);
    const key = Hex.decode(member);
    if (op === "add") await joined.join(held, member);
    else if (op === "remove" && key !== undefined) await joined.leave(held, key);
    else if (key !== undefined) await joined.dismiss(held, key);
    return held;
  },
});

export class Admission {
  readonly #registry: Registry;
  readonly lines: string[] = [];
  #held = true;

  constructor() {
    this.#registry = new Registry(new Versions());
    this.#registry.add("admitted:seat", seat);
  }

  async #listed(key: string): Promise<boolean> {
    return (await this.#registry.query("directory:listed", { key })) === true;
  }

  /** A public of its own for `key`, suite 2's as a device publishes one beside its row. */
  static #public(this: void, key: string, suite = 2, length = 1216): Uint8Array<ArrayBuffer> {
    const bytes = new Uint8Array(length);
    bytes.set(Hex.decode(key) ?? new Uint8Array(0));
    const out = new Writer();
    writePublic(out, { suite, key: bytes });
    return out.finish().slice();
  }

  async #published(key: string, user = PRINCIPAL): Promise<boolean> {
    const name = Published.decode(Admission.#public(key));
    return (
      (await this.#registry.query("directory:published", {
        principal: Partition.encode(user),
        name,
      })) !== null
    );
  }

  async #write(
    key: string,
    replica: string,
    user = PRINCIPAL,
    published = Admission.#public(key),
  ): Promise<string> {
    try {
      await this.#registry.mutation("directory:write", {
        principal: Partition.encode(user),
        user,
        key,
        replica,
        published: published.buffer,
      });
      return "written";
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      return `${String(Reflect.get(Object(data), "code"))} ${String(Reflect.get(Object(data), "reason"))}`;
    }
  }

  async #seat(
    member: string,
    op: "add" | "remove" | "reset",
    keyring?: string,
    user = PRINCIPAL,
  ): Promise<string> {
    const held = await this.#registry.mutation("admitted:seat", {
      principal: user,
      member,
      op,
      ...(keyring === undefined ? {} : { keyring }),
    });
    return typeof held === "string" ? held : "";
  }

  #expect(step: string, seen: unknown, wanted: unknown): void {
    const held = seen === wanted;
    this.#held &&= held;
    this.lines.push(`admitted ${step}: ${String(seen)}${held ? "" : `, wanted ${String(wanted)}`}`);
  }

  async check(): Promise<boolean> {
    const device = "11".repeat(32);
    const sibling = "22".repeat(32);
    const stranger = "33".repeat(32);
    this.#expect("a device lists its key", await this.#write(device, "a1".repeat(16)), "written");
    this.#expect("listed", await this.#listed(device), true);
    const keyring = await this.#seat(device, "add");
    await this.#seat(sibling, "add", keyring);
    this.#expect("a sibling lists its key", await this.#write(sibling, "b2".repeat(16)), "written");
    await this.#seat(device, "remove", keyring);
    this.#expect("listed after its Remove commits", await this.#listed(device), false);
    this.#expect("its public after its Remove commits", await this.#published(device), false);
    this.#expect("the sibling still listed", await this.#listed(sibling), true);
    this.#expect("the sibling's public kept", await this.#published(sibling), true);
    this.#expect(
      "the removed device writes its row again",
      await this.#write(device, "a1".repeat(16)),
      "EMBEDDED_PEER_REFUSED identity",
    );
    const other = await this.#seat(device, "add", undefined, "other");
    this.#expect(
      "the removed device, seated by another principal's log, writes its row again",
      await this.#write(device, "a1".repeat(16)),
      "EMBEDDED_PEER_REFUSED identity",
    );
    await this.#seat(device, "remove", other, "other");
    await this.#seat(device, "add", keyring);
    this.#expect(
      "after an Add seats it again",
      await this.#write(device, "a1".repeat(16)),
      "written",
    );
    this.#expect("listed again", await this.#listed(device), true);
    await this.#seat(device, "reset", keyring);
    this.#expect("the sibling a Reset dismissed", await this.#listed(sibling), false);
    this.#expect("its public after the Reset commits", await this.#published(sibling), false);
    this.#expect("the Reset's signer", await this.#listed(device), true);
    this.#expect("the signer's public kept", await this.#published(device), true);
    const foreign = "44".repeat(32);
    this.#expect(
      "another principal lists a key",
      await this.#write(foreign, "d4".repeat(16), "other"),
      "written",
    );
    await this.#seat(foreign, "add", keyring);
    await this.#seat(foreign, "remove", keyring);
    this.#expect("this principal's log removes that key", await this.#listed(foreign), true);
    this.#expect(
      "that key's own principal writes its row again",
      await this.#write(foreign, "d4".repeat(16), "other"),
      "written",
    );
    this.#expect(
      "a public read by another principal than its device's",
      await this.#published(foreign),
      false,
    );
    this.#expect(
      "a public read by its own principal",
      await this.#published(foreign, "other"),
      true,
    );
    this.#expect(
      "a public that is no public layout",
      await (async () => {
        try {
          await this.#registry.mutation("directory:write", {
            principal: Partition.encode(PRINCIPAL),
            user: PRINCIPAL,
            key: "55".repeat(32),
            replica: "e5".repeat(16),
            published: Uint8Array.of(2, 5).buffer,
          });
          return "written";
        } catch (error) {
          if (!(error instanceof ConvexError)) throw error;
          return String(Reflect.get(Object(error.data), "code"));
        }
      })(),
      "EMBEDDED_PEER_REFUSED",
    );
    const later = "66".repeat(32);
    this.#expect(
      "a public of a suite this version does not declare",
      await this.#write(later, "f6".repeat(16), PRINCIPAL, Admission.#public(later, 3)),
      "EMBEDDED_SEALED unsuited",
    );
    this.#expect(
      "a public that is not its suite's length",
      await this.#write(later, "f6".repeat(16), PRINCIPAL, Admission.#public(later, 2, 32)),
      "EMBEDDED_SEALED unsuited",
    );
    this.#expect("neither listed", await this.#listed(later), false);
    this.#expect(
      "a key no account log seats",
      await this.#write(stranger, "c3".repeat(16)),
      "written",
    );
    this.#expect("listed as the directory lists it", await this.#listed(stranger), true);
    this.lines.push(`admitted: ${this.#held ? "held" : "RED"}`);
    return this.#held;
  }
}
