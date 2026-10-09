import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { bytesHash, hashValue } from "../../src/lib/hash";
import { Sha256, sha256Bytes, sha256Digest, sha256Text } from "../../src/lib/sha";
import { Writer } from "../../src/lib/writer";
import { settings } from "../testkit/merge/history";

describe("synchronous SHA-256", () => {
  test.each([
    ["", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"],
    ["abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"],
    [
      "The quick brown fox jumps over the lazy dog",
      "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592",
    ],
  ])("hashes %j", (text, expected) => {
    expect(sha256Text(text)).toBe(expected);
  });
});

describe("resumable SHA-256", () => {
  test.each([0, 1, 55, 56, 63, 64, 65, 1_000, 196_608 + 17])(
    "resumed at every block boundary of %i bytes, digests as one pass",
    async (length) => {
      const bytes = new Uint8Array(length).map((_, index) => (index * 31) & 255);
      const whole = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
      expect(sha256Digest(bytes)).toEqual(whole);
      for (let cut = 0; cut <= length; cut += length > 4_096 ? 65_536 : 64) {
        const state = new Sha256().absorb(bytes.subarray(0, cut)).state;
        expect(new Sha256(state, cut).finish(bytes.subarray(cut))).toEqual(whole);
      }
    },
  );

  test("refuses to resume or absorb off a block boundary", () => {
    expect(() => new Sha256(new Uint8Array(32), 63)).toThrow();
    expect(() => new Sha256().absorb(new Uint8Array(65))).toThrow();
  });
});

describe("one SHA-256", () => {
  /**
   * Law: every digest the package takes, of a value or of bytes, small or large, is the one
   * SHA-256, equal to the platform's for the same bytes.
   */
  test("a value's and bytes' digest is the platform's SHA-256 at every size", async () => {
    await hegel.testAsync(async (tc) => {
      const length = tc.draw(gs.sampledFrom([0, 1, 63, 64, 2_047, 2_048, 2_049, 4_096, 70_001]));
      const seed = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const bytes = Uint8Array.from({ length }, (_, at) => (at * 31 + seed) & 0xff);
      const platform = Array.from(
        new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),
        (byte) => byte.toString(16).padStart(2, "0"),
      ).join("");
      expect(await bytesHash(bytes)).toBe(platform);
      expect(await bytesHash(bytes.buffer)).toBe(platform);
      const text = "x".repeat(length);
      const out = new Writer();
      out.value(text);
      expect(await hashValue(text)).toBe(sha256Bytes(out.finish()));
    }, settings(30));
  });
});
