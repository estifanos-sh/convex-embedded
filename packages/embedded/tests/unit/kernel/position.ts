import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { fromHex, hex } from "../../../src/kernel/identity.js";
import {
  decodePosition,
  encodePosition,
  locate,
  POSITION_MAX_BYTES,
  requireCaptureAffinity,
  requireCaptureIndex,
  requirePositionScope,
  type Affinity,
  type Anchor,
  type Position,
  type PositionKind,
} from "../../../src/kernel/position.js";
import { base64url } from "../../../src/kernel/token.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  position: {
    fieldLineageKeyHex: string;
    epoch: string;
    operationA: string;
    operationB: string;
    vectors: {
      name: string;
      container: string;
      kind: PositionKind;
      parent: string | null;
      affinity: Affinity;
      anchor: string;
      anchorId: string | null;
      bytesHex: string;
      key: string;
    }[];
    historicalAnchors: {
      state: string;
      visibleBefore: number;
      emits: boolean;
      left: number;
      right: number;
    }[];
    invalidCases: string[];
  };
};

const spec = corpus.position;
const lineageKey = fromHex(spec.fieldLineageKeyHex);
const epoch = BigInt(spec.epoch);
const operations: Record<string, Uint8Array> = {
  operationA: fromHex(spec.operationA),
  operationB: fromHex(spec.operationB),
};

/** Resolve the corpus's symbolic names into the identities they stand for. */
const identity = (name: string): Uint8Array => {
  const found = operations[name];
  if (found === undefined) throw new Error(`unknown corpus identity ${name}`);
  return found;
};

const anchorOf = (vector: (typeof spec.vectors)[number]): Anchor => {
  if (vector.anchor === "start") return { at: "start" };
  if (vector.anchor === "end") return { at: "end" };
  if (vector.anchor === "position")
    return { at: "position", positionId: identity(vector.anchorId!) };
  const [name, offset] = vector.anchorId!.split("/");
  return { at: "scalar", operationId: identity(name!), offset: Number(offset) };
};

const positionOf = (vector: (typeof spec.vectors)[number]): Position => ({
  lineageKey,
  epoch,
  container: vector.container === "root" ? null : identity(vector.container),
  kind: vector.kind,
  ...(vector.kind === "tree"
    ? { treeParent: vector.parent === null ? null : identity(vector.parent) }
    : {}),
  affinity: vector.affinity,
  anchor: anchorOf(vector),
});

describe("stable position tokens", () => {
  for (const vector of spec.vectors) {
    it(`encodes and decodes ${vector.name}`, () => {
      const bytes = encodePosition(positionOf(vector));
      expect(hex(bytes)).toBe(vector.bytesHex);
      expect(bytes.length).toBeLessThanOrEqual(POSITION_MAX_BYTES);
      expect(`cp1_${base64url(bytes)}`).toBe(vector.key);

      const decoded = decodePosition(bytes);
      expect(decoded.kind).toBe(vector.kind);
      expect(decoded.affinity).toBe(vector.affinity);
      expect(decoded.anchor.at).toBe(vector.anchor);
      expect(hex(encodePosition(decoded))).toBe(vector.bytesHex);
    });
  }

  it("seals the affinity, so the two sides of one anchor are different tokens", () => {
    const [left, right] = [
      encodePosition({ ...positionOf(spec.vectors[1]!), affinity: "left" }),
      encodePosition({ ...positionOf(spec.vectors[1]!), affinity: "right" }),
    ];
    expect(hex(left)).not.toBe(hex(right));
  });
});

describe("what a position token refuses", () => {
  const sequence = positionOf(spec.vectors[1]!);
  const text = positionOf(spec.vectors[2]!);
  const tree = positionOf(spec.vectors[3]!);
  const scope = {
    lineageKey,
    epoch,
    container: sequence.container,
    kind: "sequence" as PositionKind,
  };
  const tamper = (source: Position, at: number, value: number): Uint8Array => {
    const bytes = encodePosition(source);
    bytes[at] = value;
    return bytes;
  };
  const offsetOf = (source: Position, part: "container" | "kind") => {
    const base = 24 + 32 + 8;
    return part === "container" ? base : base + (source.container === null ? 1 : 26);
  };

  const cases: Record<string, () => unknown> = {
    empty: () => decodePosition(new Uint8Array()),
    unsupportedVersion: () => decodePosition(tamper(sequence, 0, 0x78)),
    unknownContainer: () => decodePosition(tamper(sequence, offsetOf(sequence, "container"), 0x09)),
    unknownKind: () => decodePosition(tamper(sequence, offsetOf(sequence, "kind"), 0x7f)),
    unknownParent: () => decodePosition(tamper(tree, offsetOf(tree, "kind") + 1, 0x09)),
    unknownAffinity: () => decodePosition(tamper(sequence, offsetOf(sequence, "kind") + 1, 0x09)),
    unknownAnchor: () => decodePosition(tamper(sequence, offsetOf(sequence, "kind") + 2, 0x09)),
    // Text does not admit a placement anchor and a sequence does not admit a scalar; each is the
    // other kind's only historical anchor, so a token cannot be read as the wrong container.
    wrongKind: () => encodePosition({ ...text, anchor: sequence.anchor }),
    trailingBytes: () => decodePosition(new Uint8Array([...encodePosition(sequence), 0x00])),
    oversized: () => decodePosition(new Uint8Array(POSITION_MAX_BYTES + 1).fill(0x01)),
    crossLineage: () =>
      requirePositionScope(sequence, { ...scope, lineageKey: new Uint8Array(32).fill(0xaa) }),
    crossEpoch: () => requirePositionScope(sequence, { ...scope, epoch: epoch + 1n }),
    crossContainer: () =>
      requirePositionScope(sequence, { ...scope, container: identity("operationB") }),
    wrongSurface: () => requirePositionScope(sequence, { ...scope, kind: "text" }),
    wrongTreeParent: () =>
      requirePositionScope(tree, {
        lineageKey,
        epoch,
        container: tree.container,
        kind: "tree",
        treeParent: identity("operationA"),
      }),
    unknownAnchorIdentity: () =>
      encodePosition({ ...sequence, anchor: { at: "position", positionId: new Uint8Array(3) } }),
    // A zero actor cannot name anything in v1, so it is refused rather than looked up.
    collectedAnchor: () =>
      encodePosition({
        ...sequence,
        anchor: { at: "position", positionId: new Uint8Array(25) },
      }),
    scalarOutOfRange: () =>
      encodePosition({
        ...text,
        anchor: { at: "scalar", operationId: identity("operationA"), offset: 32_768 },
      }),
    invalidCaptureIndex: () => requireCaptureIndex(9n, 4n),
    invalidCaptureAffinity: () => requireCaptureAffinity("either"),
    // A token spelled under an older variable-length lineage cannot be read as a fixed 32-byte one.
    oldVariableLineage: () => decodePosition(encodePosition(sequence).subarray(0, 40)),
  };

  for (const name of spec.invalidCases) {
    it(`refuses ${name}`, () => {
      const probe = cases[name];
      expect(probe, `${name} has no probe`).toBeDefined();
      expect(probe!).toThrow();
    });
  }

  it("refuses an absolute edge on the affinity that does not own it", () => {
    // Otherwise one gap would have two canonical tokens, and a cursor bound to either would refuse
    // the other for no reason a caller could see.
    const start = encodePosition({ ...sequence, affinity: "left", anchor: { at: "start" } });
    start[offsetOf(sequence, "kind") + 1] = 0x01; // rewrite left to right, keeping the start anchor
    expect(() => decodePosition(start)).toThrow(/unknownAnchor/u);

    const end = encodePosition({ ...sequence, affinity: "right", anchor: { at: "end" } });
    end[offsetOf(sequence, "kind") + 1] = 0x00;
    expect(() => decodePosition(end)).toThrow(/unknownAnchor/u);
  });

  it("refuses an anchor its container kind does not admit", () => {
    // A text token carrying a placement anchor, and a sequence token carrying a scalar: each is the
    // other kind's only historical anchor, and admitting it would let one container's token resolve
    // against another's ordering.
    const asText = encodePosition(sequence);
    asText[offsetOf(sequence, "kind")] = 0x05;
    expect(() => decodePosition(asText)).toThrow(/unknownAnchor/u);

    const asSequence = encodePosition(text);
    asSequence[offsetOf(text, "kind")] = 0x04;
    expect(() => decodePosition(asSequence)).toThrow(/unknownAnchor/u);
  });

  it("reports the field before the epoch when a token is foreign to both", () => {
    // A token from another field is a scope mismatch whatever generation it names. Reporting the
    // narrower failure first would send an application looking for a restore that never happened.
    expect(() =>
      requirePositionScope(sequence, {
        ...scope,
        lineageKey: new Uint8Array(32).fill(0xaa),
        epoch: epoch + 1n,
      }),
    ).toThrow(/crossLineage/u);
  });

  it("refuses a scalar offset past the v1 ceiling even when the bytes carry one", () => {
    // The encoder cannot produce this, so the decoder is the only place it can be caught: a token
    // built by hand, or by an older writer, still has to be refused.
    const bytes = encodePosition(text);
    new DataView(bytes.buffer).setUint16(bytes.length - 2, 32_768, false);
    expect(() => decodePosition(bytes)).toThrow(/scalarOutOfRange/u);
    // One below the ceiling still decodes, so this pins the boundary rather than the field.
    new DataView(bytes.buffer).setUint16(bytes.length - 2, 32_767, false);
    expect(decodePosition(bytes).anchor).toMatchObject({ at: "scalar", offset: 32_767 });
  });

  it("names each refusal distinctly, so a caller can tell which rule it broke", () => {
    const seen = new Set<string>();
    for (const name of spec.invalidCases) {
      try {
        cases[name]!();
      } catch (error) {
        seen.add((error as { rejection?: string }).rejection ?? "unclassified");
      }
    }
    expect(seen.has("unclassified")).toBe(false);
    // Distinct rules, not one catch-all: the 21 cases collapse onto far fewer than 21 codes only
    // because several are two spellings of one rule, but never onto one.
    expect(seen.size).toBeGreaterThanOrEqual(12);
  });
});

describe("locating a historical anchor", () => {
  for (const anchor of spec.historicalAnchors) {
    it(`resolves a ${anchor.state} anchor on both sides`, () => {
      const at = { visibleBefore: BigInt(anchor.visibleBefore), emits: anchor.emits };
      expect(locate(at, "left")).toBe(BigInt(anchor.left));
      expect(locate(at, "right")).toBe(BigInt(anchor.right));
    });
  }

  it("collapses both sides onto one gap once the anchor stops being visible", () => {
    const invisible = spec.historicalAnchors.filter((anchor) => !anchor.emits);
    expect(invisible.length).toBeGreaterThan(0);
    for (const anchor of invisible) expect(anchor.left).toBe(anchor.right);
    // A visible anchor separates them, so the collapse is a property of visibility rather than of
    // the formula always answering the same thing.
    const visible = spec.historicalAnchors.filter((anchor) => anchor.emits);
    for (const anchor of visible) expect(anchor.left).not.toBe(anchor.right);
  });

  it("stays exact past the range a JavaScript number holds", () => {
    const beyond = 2n ** 60n;
    expect(locate({ visibleBefore: beyond, emits: true }, "left")).toBe(beyond + 1n);
    expect(Number(beyond) + 1).toBe(Number(beyond));
  });
});
