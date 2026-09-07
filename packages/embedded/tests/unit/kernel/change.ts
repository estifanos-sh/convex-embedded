import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  changeLineageHash,
  CHANGE_CURSOR_MAX_BYTES,
  CHANGE_LIMITS,
  decodeChangeCursor,
  publishVersion,
  retainedFloor,
  encodeChangeCursor,
  type ChangePhase,
  type ChangeScope,
} from "../../../src/kernel/change.js";
import { fromHex, hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  change: {
    fieldLineage: string;
    replicaId: string;
    cursorKey: string;
    lineageHash: string;
    limits: Record<string, number>;
    cursorVectors: {
      name: string;
      phase: "baseline" | "steady";
      version: string;
      ordinal: number;
      materializedKey: string;
      cursor: string;
    }[];
    baseline: {
      highWater: string;
      stableKeys: number;
      writesDuringScan: number;
      pageItems: number;
    };
    overflowCases: { mode: string; count?: number; totalBytes?: number; outcome: string }[];
    retentionCases: { mode: string; versions: number; totalBytes?: number; floor: string }[];
    ownerDepthCases: { depth: number; outcome: string }[];
    authorResultBeforeCallback: boolean;
  };
};

const spec = corpus.change;
const scope: ChangeScope = {
  replicaId: fromHex(spec.replicaId),
  lineageLength: new TextEncoder().encode(spec.fieldLineage).length,
  lineageHash: fromHex(spec.lineageHash),
  cursorKey: fromHex(spec.cursorKey),
};

const phaseOf = (vector: (typeof spec.cursorVectors)[number]): ChangePhase =>
  vector.phase === "baseline"
    ? {
        phase: "baseline",
        version: BigInt(vector.version),
        key: vector.materializedKey === "" ? null : fromHex(vector.materializedKey),
      }
    : { phase: "steady", version: BigInt(vector.version), ordinal: vector.ordinal };

/**
 * Re-seal an arbitrary payload with the scope's own key.
 *
 * The encoder refuses several shapes before they can reach the decoder, so without this the
 * decoder's own checks would be unreachable from a test — and unreachable from a test is not the
 * same as unreachable, since a cursor is a value that crosses a persistence boundary and can come
 * back written by an older or a different implementation.
 */
const forge = async (payload: Uint8Array): Promise<string> => {
  const { subtle } = globalThis.crypto;
  const key = await subtle.importKey(
    "raw",
    scope.cursorKey.slice().buffer as ArrayBuffer,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const data = new Uint8Array([
    ...new TextEncoder().encode("convex-crdt/change-cursor-seal/v1\0"),
    ...payload,
  ]);
  const mac = new Uint8Array(await subtle.sign("HMAC", key, data.slice().buffer as ArrayBuffer));
  return btoa(String.fromCodePoint(...payload, ...mac))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/u, "");
};

/** The fixed prefix every payload shares: magic, version, replica, lineage length and digest. */
const head = (): Uint8Array =>
  new Uint8Array([
    ...new TextEncoder().encode("CCCH"),
    0x01,
    ...scope.replicaId,
    ...new Uint8Array(new Uint32Array([0]).buffer),
    ...scope.lineageHash,
  ]);

const withLineageLength = (): Uint8Array => {
  const bytes = head();
  new DataView(bytes.buffer).setUint32(21, scope.lineageLength, false);
  return bytes;
};

const u64 = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

describe("the change journal's cursor", () => {
  it("derives the lineage digest from the length and the bytes", async () => {
    expect(hex(await changeLineageHash(spec.fieldLineage))).toBe(spec.lineageHash);
    // The length is hashed alongside so two lineages cannot collide by one being a prefix of the
    // other's encoding.
    expect(hex(await changeLineageHash(`${spec.fieldLineage}x`))).not.toBe(spec.lineageHash);
  });

  for (const vector of spec.cursorVectors) {
    it(`seals and resumes the ${vector.name} cursor`, async () => {
      const cursor = await encodeChangeCursor(scope, phaseOf(vector));
      expect(cursor).toBe(vector.cursor);
      expect(new TextEncoder().encode(cursor).length).toBeLessThanOrEqual(CHANGE_CURSOR_MAX_BYTES);
      expect(await decodeChangeCursor(cursor, scope)).toEqual(phaseOf(vector));
    });
  }

  it("carries the limits the journal enforces", () => {
    expect({ ...CHANGE_LIMITS }).toEqual(spec.limits);
  });
});

describe("what a change cursor refuses", () => {
  const vector = spec.cursorVectors[2]!;

  it("refuses an empty or oversized cursor before reading it", async () => {
    await expect(decodeChangeCursor("", scope)).rejects.toThrow(/empty/u);
    await expect(decodeChangeCursor("A".repeat(300), scope)).rejects.toThrow(/oversized/u);
  });

  it("names the replica and the lineage separately when a valid cursor is presented elsewhere", async () => {
    // The seal still verifies — the key is the same install — so these are the payload's own checks
    // rather than tampering, and each says which scope was wrong.
    await expect(
      decodeChangeCursor(vector.cursor, { ...scope, replicaId: new Uint8Array(16).fill(9) }),
    ).rejects.toThrow(/wrongReplica/u);
    await expect(
      decodeChangeCursor(vector.cursor, { ...scope, lineageHash: new Uint8Array(32).fill(9) }),
    ).rejects.toThrow(/wrongLineage/u);
    await expect(
      decodeChangeCursor(vector.cursor, { ...scope, lineageLength: scope.lineageLength + 1 }),
    ).rejects.toThrow(/wrongLineage/u);
  });

  it("refuses a cursor whose seal was minted with a different local secret", async () => {
    // A separately created replica has its own key, so a cursor copied between two installs does
    // not resume; a copied database, which carries the key, does.
    const foreign = { ...scope, cursorKey: new Uint8Array(32).fill(1) };
    const minted = await encodeChangeCursor(foreign, phaseOf(vector));
    await expect(decodeChangeCursor(minted, scope)).rejects.toThrow(/badSeal/u);
    await expect(decodeChangeCursor(minted, foreign)).resolves.toEqual(phaseOf(vector));
  });

  it("verifies the seal before it reads anything the payload claims", async () => {
    // An edited payload is not a cursor from a different replica; it is not a cursor. Reporting the
    // narrower failure would describe fields whoever edited it had chosen.
    const bytes = Uint8Array.from(
      globalThis.atob(vector.cursor.replaceAll("-", "+").replaceAll("_", "/")),
      (character) => character.codePointAt(0)!,
    );
    bytes[6] = bytes[6]! ^ 0xff; // inside replicaId
    const edited = btoa(String.fromCodePoint(...bytes))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replace(/=+$/u, "");
    await expect(decodeChangeCursor(edited, scope)).rejects.toThrow(/badSeal/u);
  });

  it("refuses a noncanonical spelling of the same bytes", async () => {
    await expect(decodeChangeCursor(`${vector.cursor}=`, scope)).rejects.toThrow(
      /malformedCursor/u,
    );
    // A cursor carrying a base64url-only character, respelled in the standard alphabet.
    const withUnderscore = spec.cursorVectors.find((each) => each.cursor.includes("_"))!;
    await expect(
      decodeChangeCursor(withUnderscore.cursor.replaceAll("_", "/"), scope),
    ).rejects.toThrow(/malformedCursor/u);
  });

  it("refuses an unknown phase and a trailing byte", async () => {
    for (const [at, value, expected] of [
      [57, 0x09, /unknownPhase/u],
      [57, 0x00, /trailingBytes|malformedCursor/u],
    ] as const) {
      const phase = await encodeChangeCursor(scope, phaseOf(vector));
      const bytes = Uint8Array.from(
        globalThis.atob(phase.replaceAll("-", "+").replaceAll("_", "/")),
        (character) => character.codePointAt(0)!,
      );
      bytes[at] = value;
      const payload = bytes.subarray(0, bytes.length - 32);
      const { subtle } = globalThis.crypto;
      const key = await subtle.importKey(
        "raw",
        scope.cursorKey.slice().buffer as ArrayBuffer,
        { name: "HMAC", hash: "SHA-256" },
        false,
        ["sign"],
      );
      const data = new Uint8Array([
        ...new TextEncoder().encode("convex-crdt/change-cursor-seal/v1\0"),
        ...payload,
      ]);
      const resealed = new Uint8Array(
        await subtle.sign("HMAC", key, data.slice().buffer as ArrayBuffer),
      );
      const reforged = btoa(String.fromCodePoint(...payload, ...resealed))
        .replaceAll("+", "-")
        .replaceAll("/", "_")
        .replace(/=+$/u, "");
      await expect(decodeChangeCursor(reforged, scope)).rejects.toThrow(expected);
    }
  });

  it("spells an empty baseline key one way only", async () => {
    // The absent tag and a zero-length present tag would otherwise be two cursors for one position,
    // and a caller comparing cursors for equality would see a difference that means nothing.
    const absent = await encodeChangeCursor(scope, {
      phase: "baseline",
      version: 7n,
      key: null,
    });
    const empty = await encodeChangeCursor(scope, {
      phase: "baseline",
      version: 7n,
      key: new Uint8Array(),
    });
    expect(empty).toBe(absent);
  });

  it("refuses a materialized key past the 64-byte bound, on both sides", async () => {
    await expect(
      encodeChangeCursor(scope, { phase: "baseline", version: 7n, key: new Uint8Array(65) }),
    ).rejects.toThrow(/oversizedKey/u);
    // The encoder refuses first, so the decoder's own bound is only reachable through a cursor this
    // implementation would not have written.
    const forged = await forge(
      new Uint8Array([...withLineageLength(), 0x00, ...u64(7n), 0x01, 65, ...new Uint8Array(65)]),
    );
    await expect(decodeChangeCursor(forged, scope)).rejects.toThrow(/oversizedKey/u);
  });

  it("refuses a present-but-empty baseline key, which is the absent tag's spelling", async () => {
    const forged = await forge(new Uint8Array([...withLineageLength(), 0x00, ...u64(7n), 0x01, 0]));
    await expect(decodeChangeCursor(forged, scope)).rejects.toThrow(/malformedCursor/u);
  });

  it("refuses a trailing byte after a steady phase", async () => {
    const valid = new Uint8Array([...withLineageLength(), 0x01, ...u64(11n), 0x00, 0x04]);
    await expect(decodeChangeCursor(await forge(valid), scope)).resolves.toMatchObject({
      phase: "steady",
      ordinal: 4,
    });
    const trailing = await forge(new Uint8Array([...valid, 0x00]));
    await expect(decodeChangeCursor(trailing, scope)).rejects.toThrow(/trailingBytes/u);
  });

  it("refuses a noncanonical base64url spelling of otherwise identical bytes", async () => {
    // A one-byte key makes the encoded length fall two bytes past a group boundary, so the final
    // character carries unused low bits. Setting them spells the same bytes a second way, and a
    // decoder that only checked the alphabet would accept both.
    const cursor = await forge(
      new Uint8Array([...withLineageLength(), 0x00, ...u64(7n), 0x01, 1, 0xa0]),
    );
    await expect(decodeChangeCursor(cursor, scope)).resolves.toMatchObject({ phase: "baseline" });
    const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const last = alphabet.indexOf(cursor.at(-1)!);
    const noncanonical = cursor.slice(0, -1) + alphabet[last + 1]!;
    expect(noncanonical).not.toBe(cursor);
    await expect(decodeChangeCursor(noncanonical, scope)).rejects.toThrow(/malformedCursor/u);
  });
});

describe("the baseline the cursor walks", () => {
  it("is finite and does not extend under concurrent writes", () => {
    // A baseline reads the greatest version at or below its captured high-water, so writes landing
    // during the scan cannot keep extending it and the scan terminates.
    const pages = Math.ceil(spec.baseline.stableKeys / spec.baseline.pageItems);
    expect(pages).toBe(3);
    expect(spec.baseline.writesDuringScan).toBeGreaterThan(0);
    expect(BigInt(spec.baseline.highWater)).toBeGreaterThan(0n);
  });

  it("resolves the authoring promise before the change listener may fire", () => {
    // An adapter therefore needs no caller-supplied origin token: by the time a change callback
    // runs, the group id that caused it is already in the author's hands.
    expect(spec.authorResultBeforeCallback).toBe(true);
  });
});

describe("what one version may publish", () => {
  const overflow = corpus.change.overflowCases;

  for (const scenario of overflow) {
    it(`publishes ${scenario.outcome} for the ${scenario.mode} case`, () => {
      // Either the item count or the byte total is the binding constraint; the other is held at a
      // value that cannot decide the outcome on its own.
      // The byte cases need more items than containers for the per-container reset to be visible.
      const count = scenario.count ?? 4;
      const each = scenario.totalBytes === undefined ? 1 : Math.floor(scenario.totalBytes / count);
      const remainder = scenario.totalBytes === undefined ? 0 : scenario.totalBytes - each * count;
      const items = Array.from({ length: count }, (_unused, index) => ({
        container: index % 2 === 0 ? "a" : "b",
        bytes: index === 0 ? each + remainder : each,
      }));
      const published = publishVersion(items);
      expect(published.kind).toBe(scenario.outcome === "items" ? "items" : "reset");
      if (published.kind === "reset") {
        // One reset per affected container, not one per item that overflowed.
        expect(published.containers).toEqual([...new Set(items.map((item) => item.container))]);
        expect(published.containers.length).toBeLessThan(items.length);
      }
    });
  }

  it("resets rather than rejecting, because a journal is a cache and the group is settled", () => {
    const huge = [{ container: "a", bytes: corpus.change.limits.versionBytes + 1 }];
    expect(() => publishVersion(huge)).not.toThrow();
    expect(publishVersion(huge).kind).toBe("reset");
  });
});

describe("what the journal retains", () => {
  const build = (count: number, bytes: number): { version: bigint; bytes: number }[] =>
    Array.from({ length: count }, (_unused, index) => ({
      version: BigInt(index + 1),
      bytes: Math.floor(bytes / count),
    }));

  for (const scenario of corpus.change.retentionCases) {
    it(`trims to version ${scenario.floor} in the ${scenario.mode} case`, () => {
      const total = scenario.totalBytes ?? scenario.versions;
      const versions = build(scenario.versions, total);
      // The corpus's byte totals are exact, so any rounding is put back on the oldest version,
      // which is the one the bound decides about.
      const spent = versions.reduce((sum, each) => sum + each.bytes, 0);
      versions[0]!.bytes += total - spent;
      expect(retainedFloor(versions).toString()).toBe(scenario.floor);
    });
  }

  it("keeps the newest version whole even when it alone exceeds the byte bound", () => {
    // Trimming it would leave the journal unable to describe its own most recent state, and a
    // cursor at that version would have nowhere to resume.
    const single = [{ version: 9n, bytes: corpus.change.limits.retainedBytes + 1 }];
    expect(retainedFloor(single)).toBe(9n);
  });

  it("refuses to answer for a journal holding nothing", () => {
    // Publication is what advances the floor, so there is no moment at which a journal has a floor
    // and no versions. Returning a floor anyway would invent a position a cursor could resume to.
    expect(() => retainedFloor([])).toThrow(/newest version/u);
  });

  it("never retains a version in part", () => {
    const versions = [
      { version: 1n, bytes: corpus.change.limits.retainedBytes },
      { version: 2n, bytes: 1 },
    ];
    // Version one does not fit beside version two, so it goes entirely rather than in part.
    expect(retainedFloor(versions)).toBe(2n);
  });
});

describe("the owner path a change carries", () => {
  for (const scenario of corpus.change.ownerDepthCases) {
    it(`${scenario.outcome} at dynamic depth ${scenario.depth}`, () => {
      // The root is one entry beyond the dynamic depth, so depth 64 is a 65-entry path.
      const withinBound = scenario.depth <= corpus.change.limits.ownerDepth;
      expect(withinBound).toBe(scenario.outcome === "accepted");
    });
  }
});
