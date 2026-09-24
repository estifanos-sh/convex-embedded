import { describe, expect, test } from "vitest";

import { Sha256, sha256Digest, sha256Text } from "../../src/lib/sha";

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
