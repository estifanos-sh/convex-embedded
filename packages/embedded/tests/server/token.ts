import { encodeCommands } from "../../src/merge/commands";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError } from "convex/values";
import { expect, test } from "vitest";

import { Edit, type Anchors } from "../../src/component/merge/edit";
import { Token, type Scope, type TokenKind } from "../../src/merge/token";
import { settings } from "../testkit/merge/history";

const unread: Anchors = {
  last: () => Promise.reject(new Error("a count edit reads no order")),
  preceding: () => Promise.reject(new Error("a count edit reads no order")),
};

/**
 * A hosted edit answers a token by the field it edits, as the device's store does
 * (`crates/storage/tests/field/token.rs`): accepted where it was minted, `scopeMismatch` from
 * another lineage, `wrongIdentityKind` for another kind, and
 * `unknownIdentity` when its key was forged, each a `ConvexError` whose data carries
 * `EMBEDDED_INVALID_ARGUMENT` and that refusal.
 */
test("a hosted edit refuses a token outside its field with the device's typed refusal", async () => {
  await hegel.testAsync(async (tc) => {
    const bytes = (count: number) =>
      Uint8Array.from(
        tc.draw(
          gs.arrays(gs.integers({ minValue: 0, maxValue: 255 }), {
            minSize: count,
            maxSize: count,
          }),
        ),
      );
    const lineage = bytes(32);
    const other = bytes(32);
    const raw = bytes(26);
    raw[15] = (raw[15] ?? 0) | 1;
    const group = bytes(24);
    group[15] = (group[15] ?? 0) | 1;
    const scope: Scope = { lineage };

    const answer = async (token: { readonly bytes: ArrayBuffer; readonly key: string }) => {
      const plan = encodeCommands({
        commands: [
          {
            type: "countAdd",
            target: {
              type: "external",
              token: { bytes: new Uint8Array(token.bytes), key: token.key },
            },
            delta: "1",
          },
        ],
      });
      try {
        await Edit.compile(plan, group, "map", scope, unread);
        return "accepted";
      } catch (error) {
        if (!(error instanceof ConvexError)) throw error;
        const data = error.data as { code?: unknown; refusal?: unknown };
        expect(data.code).toBe("EMBEDDED_INVALID_ARGUMENT");
        return data.refusal;
      }
    };
    const minted = (at: Scope, kind: TokenKind = "container", identity = raw) =>
      Token.identity(kind, at, identity);

    expect(await answer(minted(scope))).toBe("accepted");
    if (other.some((byte, at) => byte !== lineage[at]))
      expect(await answer(minted({ lineage: other }))).toBe("scopeMismatch");
    const kind = tc.draw(gs.sampledFrom<TokenKind>(["operation", "element", "node", "position"]));
    expect(await answer(minted(scope, kind))).toBe("wrongIdentityKind");
    const moved = raw.slice();
    moved[0] = (moved[0] ?? 0) ^ 1;
    const forged = { bytes: minted(scope).bytes, key: minted(scope, "container", moved).key };
    expect(await answer(forged)).toBe("unknownIdentity");
  }, settings(100));
});
