/**
 * `node node_modules/.cache/oracle-build/filings.mjs`: the vault an answer names for a sealed file
 * (`component/uploads.ts`, `component/filings.ts`), over keyrings seated as a push leaves them and
 * senders filed by the append a push makes (docs/spec/fields/sealed.yaml, Named). Each case is a
 * story of one uploader's file, told to a caller at its end; plain Convex seals no file, so no
 * control of it exists. Beside them, what an append of a sender record the keyring holds answers
 * its caller (docs/spec/sync/keys.yaml, Ordered).
 */
import { Hex } from "../../src/lib/digest";
import { writeSender } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import { Keyrings } from "../../src/component/keyring";
import type { Seal } from "../../src/component/seal";
import { Uploads } from "../../src/component/uploads";
import { type Ctx, Versions } from "./store";

const HANDLE = "ab".repeat(8);
/** The sender id {@link HANDLE} is the handle of. */
const SENDER = HANDLE + "cd".repeat(8);
const KEY = "11".repeat(16);
const FILE = "file";
const RECORD = Writer.encode((out) => {
  writeSender(out, {
    wrap: { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) },
    signer: new Uint8Array(32),
    writer: new Uint8Array(16),
    signature: new Uint8Array(64),
  });
}).slice().buffer;

type Seated = Record<string, "member" | "sealer">;

class Story {
  readonly #store = new Versions();
  readonly #users = new Set<string>();

  /** The keyring `root` of vault `row`, seating `seats`; `succeeds` names the one it ends. */
  async root(root: string, row: string, seats: Seated, succeeds?: string): Promise<void> {
    await this.#store.write(async (ctx) => {
      for (const user of Object.keys(seats)) await this.#account(ctx, user);
      const keyring = await Story.#ring(ctx, root, { table: "vaults", row });
      for (const [user, seat] of Object.entries(seats))
        await ctx.db.insert("standings", { keyring, member: user, appended: { at: 0, seat } });
      if (succeeds === undefined) return;
      const old = this.#head(succeeds);
      await ctx.db.patch("keyrings", old, {
        status: { kind: "succeeded", key: KEY, successor: root },
      });
      await ctx.db.patch("keyrings", keyring, { succeeds });
    });
  }

  async remove(root: string, user: string): Promise<void> {
    await this.#store.write(async (ctx) => {
      const keyring = this.#head(root);
      const held = this.#store
        .docs("standings")
        .find((doc) => doc.keyring === keyring && doc.member === user);
      if (held === undefined) throw new Error(`${root} seats no ${user}`);
      await ctx.db.patch("standings", String(held._id), {
        appended: { at: 1, seat: "removed", seated: 0 },
      });
    });
  }

  /** `user`'s device files the sender under `root`, by the append its push makes: its answer. */
  async file(user: string, root: string, bytes = RECORD): Promise<unknown> {
    return await this.#store.write(async (ctx) => {
      const keyrings: unknown = Reflect.construct(Keyrings, [ctx]);
      const append: unknown = Reflect.get(Object(keyrings), "append");
      if (typeof append !== "function") throw new Error("no append");
      return await Reflect.apply(append, keyrings, [
        ctx,
        {
          principal: user,
          root,
          entries: [],
          wraps: [],
          senders: [{ key: KEY, sender: SENDER, bytes }],
        },
      ]);
    });
  }

  /** `user` reserves and binds {@link FILE}, `sealed` as its reservation says. */
  async upload(user: string, sealed: string | false = HANDLE): Promise<void> {
    const key = { identity: user, replicaId: "d1".repeat(16), localStorageId: "local" };
    const digest = { sha256: "0".repeat(64), size: 1 };
    await this.#uploads("reserve", { ...key, ...digest, sealed });
    await this.#uploads("bind", {
      ...key,
      ...digest,
      storageId: FILE,
      creationTime: Number.MAX_SAFE_INTEGER,
      user,
    });
  }

  /** What an answer serving the file tells `caller`, or a signed-out one. */
  async told(caller?: string): Promise<string> {
    return await this.#store.read(this.#store.now, async (ctx) => {
      const seals: Promise<Seal[]> = Reflect.apply(Uploads.seals, undefined, [ctx, caller, [FILE]]);
      const [seal] = await seals;
      return typeof seal === "object" ? seal.row : String(seal);
    });
  }

  async #uploads(verb: "reserve" | "bind", request: Record<string, unknown>): Promise<void> {
    await this.#store.write(async (ctx) => {
      const uploads: unknown = Reflect.construct(Uploads, [ctx]);
      const call: unknown = Reflect.get(Object(uploads), verb);
      if (typeof call !== "function") throw new Error(`no ${verb}`);
      await Reflect.apply(call, uploads, [request]);
    });
  }

  async #account(ctx: Ctx, user: string): Promise<void> {
    if (this.#users.has(user)) return;
    this.#users.add(user);
    const keyring = await Story.#ring(ctx, `account ${user}`, { user });
    await ctx.db.insert("accounts", { user, root: user, keyring });
  }

  static async #ring(
    this: void,
    ctx: Ctx,
    root: string,
    named: { user: string } | { table: string; row: string },
  ): Promise<string> {
    const keyring = await ctx.db.insert("keyrings", {
      root,
      ...named,
      head: Hex.encode(new Uint8Array(32)),
      length: 1,
      generations: 1,
      removals: 0,
      status: { kind: "keyed", key: KEY },
    });
    await ctx.db.insert("entries", {
      keyring,
      at: 0,
      bytes: new ArrayBuffer(8),
      generations: 1,
      removals: 0,
      key: KEY,
    });
    return String(keyring);
  }

  #head(root: string): string {
    const head = this.#store.docs("keyrings").find((doc) => doc.root === root);
    if (head === undefined) throw new Error(`no keyring ${root}`);
    return String(head._id);
  }
}

/** Each case: its story, the caller told at its end, and what he is told: the vault, `sealed` or
 * `plain`. */
const CASES: [
  of: string,
  tell: (story: Story) => Promise<void>,
  caller: string | undefined,
  told: string,
][] = [];
const both: Seated = { ana: "member", bob: "member" };
const seated = async (story: Story) => {
  await story.root("one", "vault", { ...both, cy: "sealer" });
  await story.file("ana", "one");
  await story.upload("ana");
};
const split = async (story: Story, after: Seated) => {
  await story.root("one", "vault", both);
  await story.root("two", "vault", after, "one");
};
const add = (...story: (typeof CASES)[number]) => CASES.push(story);

add("a member, filed before the upload", seated, "bob", "vault");
add("a sealer", seated, "cy", "sealed");
add("a stranger", seated, "eve", "sealed");
add("a signed-out caller", seated, undefined, "sealed");
add("a file reserved plain", async (story) => await story.upload("ana", false), "bob", "plain");
add(
  "a caller removed since",
  async (story) => {
    await seated(story);
    await story.remove("one", "bob");
  },
  "bob",
  "sealed",
);
add(
  "a sealer's file",
  async (story) => {
    await story.root("one", "vault", { bob: "member", cy: "sealer" });
    await story.file("cy", "one");
    await story.upload("cy");
  },
  "bob",
  "vault",
);
add(
  "an uploader removed before the upload",
  async (story) => {
    await story.root("one", "vault", both);
    await story.file("ana", "one");
    await story.remove("one", "ana");
    await story.upload("ana");
  },
  "bob",
  "sealed",
);
const twice = async (
  story: Story,
  roots: readonly ["one", "other"] | readonly ["other", "one"],
) => {
  await story.root("one", "vault", both);
  await story.root("other", "elsewhere", both);
  for (const root of roots) await story.file("ana", root);
  await story.remove("other", "ana");
  await story.upload("ana");
};
add(
  "a handle filed under a vault that removed the uploader, then under one that seats her",
  async (story) => await twice(story, ["other", "one"]),
  "bob",
  "sealed",
);
add(
  "a handle filed under a vault that seats the uploader, then under one that removed her",
  async (story) => await twice(story, ["one", "other"]),
  "bob",
  "sealed",
);
const uploaded = async (story: Story) => {
  await story.root("one", "vault", both);
  await story.upload("ana");
};
add("a file whose sender is not filed yet", uploaded, "bob", "sealed");
add(
  "a file whose sender is filed after the upload",
  async (story) => {
    await uploaded(story);
    await story.file("ana", "one");
  },
  "bob",
  "vault",
);
add(
  "a file whose uploader files after a successor left her out",
  async (story) => {
    await uploaded(story);
    await story.root("two", "vault", { bob: "member" }, "one");
    await story.file("ana", "one");
  },
  "bob",
  "sealed",
);
add(
  "a file whose uploader files under the elder root after a successor kept her",
  async (story) => {
    await uploaded(story);
    await story.root("two", "vault", both, "one");
    await story.file("ana", "one");
  },
  "bob",
  "vault",
);
add(
  "a sender filed under the elder root of a successor that left the uploader out",
  async (story) => {
    await split(story, { bob: "member" });
    await story.file("ana", "one");
    await story.upload("ana");
  },
  "bob",
  "sealed",
);
add(
  "a sender filed before the split that left the uploader out, the file uploaded after it",
  async (story) => {
    await story.root("one", "vault", both);
    await story.file("ana", "one");
    await story.root("two", "vault", { bob: "member" }, "one");
    await story.upload("ana");
  },
  "bob",
  "sealed",
);
const renamed = async (story: Story) => {
  await uploaded(story);
  await story.file("ana", "one");
  await story.remove("one", "ana");
  await story.root("hers", "own", both);
  await story.file("ana", "hers");
};
add("a file its removed uploader filed again under a vault of her own", renamed, "bob", "vault");
add(
  "a file first filed under a vault that left its uploader out, then under one that seats her",
  async (story) => {
    await split(story, { bob: "member" });
    await story.upload("ana");
    await story.file("ana", "one");
    await story.root("hers", "own", both);
    await story.file("ana", "hers");
  },
  "bob",
  "sealed",
);
add(
  "a file whose sender another member filed first",
  async (story) => {
    await uploaded(story);
    await story.file("bob", "one");
    await story.file("ana", "one");
  },
  "bob",
  "vault",
);
add(
  "a file whose sender another member filed and its uploader never did",
  async (story) => {
    await uploaded(story);
    await story.file("bob", "one");
  },
  "bob",
  "sealed",
);
add(
  "a file whose uploader filed its sender twice",
  async (story) => {
    await story.root("one", "vault", both);
    await story.file("ana", "one");
    await story.file("ana", "one");
    await story.upload("ana");
  },
  "bob",
  "vault",
);

/** What `user`'s append of the record `bytes` under `root` answers, or its refusal. */
const answered = async (story: Story, user: string, root = "one", bytes = RECORD) =>
  await story.file(user, root, bytes).then(
    (answer) => JSON.stringify(answer),
    (error: unknown) => `refused: ${error instanceof Error ? error.message : String(error)}`,
  );
const filed = async (story: Story) => {
  await story.root("one", "vault", both);
  await story.file("ana", "one");
};
const leaves = async (story: Story, user: string) => {
  await filed(story);
  await story.remove("one", user);
};
const OTHER = RECORD.slice(0);
new Uint8Array(OTHER).fill(7, -1);
const denied = await answered(new Story(), "eve");
const FILED = JSON.stringify({ filed: true });
/** Each case: a record the keyring holds sent again, and what its sender is answered. */
const AGAIN: [of: string, again: (story: Story) => Promise<string>, answer: string][] = [
  [
    "its author, seated",
    async (story) => {
      await filed(story);
      return await answered(story, "ana");
    },
    FILED,
  ],
  [
    "its author, removed since",
    async (story) => {
      await leaves(story, "ana");
      return await answered(story, "ana");
    },
    FILED,
  ],
  [
    "its author, removed since, other bytes of its id",
    async (story) => {
      await leaves(story, "ana");
      return await answered(story, "ana", "one", OTHER);
    },
    denied,
  ],
  [
    "a stranger",
    async (story) => {
      await filed(story);
      return await answered(story, "eve");
    },
    denied,
  ],
  [
    "another member, removed since, who never filed it",
    async (story) => {
      await leaves(story, "bob");
      return await answered(story, "bob");
    },
    denied,
  ],
];

const misanswered: string[] = [];
for (const [of, again, expected] of AGAIN) {
  const answer = await again(new Story()).catch((error: unknown) => `failed: ${String(error)}`);
  if (answer !== expected) misanswered.push(`${of}: answered ${answer}, not ${expected}`);
}

const wrong: string[] = [];
for (const [of, tell, caller, expected] of CASES) {
  const story = new Story();
  const told = await tell(story)
    .then(async () => await story.told(caller))
    .catch((error: unknown) => `failed: ${error instanceof Error ? error.message : String(error)}`);
  if (told !== expected) wrong.push(`${of}: told ${told}, not ${expected}`);
}
const pass = wrong.length === 0;
process.stdout.write(
  `gate ${JSON.stringify({
    item: "",
    gate: "filings: stories of a sealed file whose answer tells its caller another vault than the one its uploader's own filing names while its newest root seats them both, or tells him one it may not",
    unit: `stories of ${CASES.length}`,
    n: CASES.length,
    m: CASES.length,
    at: wrong.length,
    atM: wrong.length,
    bound: "= 0",
    pass,
    wrong,
  })}\n`,
);
process.stdout.write(
  `gate ${JSON.stringify({
    item: "",
    gate: "filings: a sender record the keyring holds, sent again, answered filed alone to the user whose append filed it, seated or removed since, and to no other out of the keyring, who is refused as one asking a keyring that does not exist (sync/keys.yaml, Ordered)",
    unit: `records sent again of ${AGAIN.length}`,
    n: AGAIN.length,
    m: AGAIN.length,
    at: misanswered.length,
    atM: misanswered.length,
    bound: "= 0",
    pass: misanswered.length === 0,
    wrong: misanswered,
  })}\n`,
);
process.exitCode = pass && misanswered.length === 0 ? 0 : 1;
