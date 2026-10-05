import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Effects } from "../../src/component/merge/effect";
import { encoder, Writer } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const title: Address = { table: "documents", rowId: "documents:witness", field: "title" };
const body: Address = { table: "documents", rowId: "documents:witness", field: "body" };
const REPLICA = "0123456789abcdef0123456789abcdef";
const actor = (index: number) => (index + 1).toString(16).padStart(32, "0");
const replica = (index: number) => `${(index + 1).toString(16).padStart(2, "0")}${"f".repeat(30)}`;

/** The encoded cursor of the field's newest effect: where a replica that read it stands. */
async function cursor(host: Host, at: Address): Promise<string> {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const newest = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
      .order("desc")
      .first();
    if (newest === null) throw new Error("the field holds no effect");
    return Effects.encode(Effects.cursor(newest));
  });
}

/** One keystroke appended to the text `writer` types. */
function typed(writer: Writer) {
  let after: Uint8Array | null = null;
  return (id: (ordinal: number) => Uint8Array) => {
    const anchor = after;
    after = new Uint8Array([...id(0), 0, 0]);
    return [
      { type: "textInsert" as const, address: null, after: anchor, text: encoder.encode("k") },
    ];
  };
}

/**
 * A replay whose handler read the title and wrote the body is judged by whether the title moved
 * under another replica's (or the deployment's) hand since the replica read it: the replica's own
 * keystrokes past its read, however many, were in the title its handler read, so they never
 * rebase it, while a single foreign group does. The judgement reads the replica's own writers and
 * at most one other, so it costs the same beside ten times the replica's own tail.
 */
test("a merge witness moves only under another replica's groups, however many of its own follow", async () => {
  await hegel.testAsync(async (tc) => {
    const own = tc.draw(gs.integers({ minValue: 0, maxValue: 320 }));
    const others = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
    const host = new Host();
    const typist = new Writer(title, "text", actor(0));
    const keystroke = typed(typist);
    await typist.push(host, keystroke);
    const read = await cursor(host, title);
    for (let index = 0; index < own; index += 1) await typist.push(host, keystroke);
    for (let other = 0; other < others; other += 1) {
      const writer = new Writer(title, "text", actor(10 + other));
      await writer.push(host, typed(writer), replica(other));
    }
    const author = new Writer(body, "text", actor(1));
    const committed = await author.commit(host, typed(author), [
      { ...title, cursor: read, genesis: false },
    ]);
    expect(committed.outcome).toBe(others === 0 ? "applied" : "rebase");
  }, settings(12));
});

test("judging a merge witness costs the same beside ten times the replica's own tail", async () => {
  const spent: number[] = [];
  for (const own of [30, 300]) {
    const host = new Host();
    const typist = new Writer(title, "text", actor(0));
    const keystroke = typed(typist);
    await typist.push(host, keystroke);
    const read = await cursor(host, title);
    for (let index = 0; index < own; index += 1) await typist.push(host, keystroke);
    const author = new Writer(body, "text", actor(1));
    const committed = await author.commit(
      host,
      typed(author),
      [{ ...title, cursor: read, genesis: false }],
      REPLICA,
    );
    expect(committed.outcome).toBe("applied");
    spent.push(committed.cost?.documentsRead ?? Number.POSITIVE_INFINITY);
  }
  console.log(JSON.stringify({ spent }));
  const [small, large] = spent;
  expect(large).toBeLessThanOrEqual((small ?? 0) + 2);
});
