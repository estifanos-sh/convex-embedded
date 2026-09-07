import { LoroDoc } from "loro-crdt";
import type { CollaborativeDocument } from "../../src/crdt/doc";
import { describe, expect, test } from "vitest";

import { instantiateLoro } from "../../src/component/crdt/loro";
import { instantiateScalar } from "../../src/component/crdt/scalar";
import { instantiateVerify } from "../../src/component/crdt/verify";
import { emptyCrdtValue } from "../../src/crdt/intent";
import type { EmbeddedCrdtKind } from "../../src/schema/meta";
import { bytesHash } from "../../src/lib/hash";

// Loro stands in as a sample document while convex-crdt's own document is built. Embedded's
// runtime no longer names it: `CollaborativeDocument` is the whole contract src depends on.
const sampleDoc = () => new LoroDoc() as unknown as CollaborativeDocument & LoroDoc;

interface VerifyExports {
  memory: WebAssembly.Memory;
  input_alloc(len: number): number;
  input_free(pointer: number, len: number): void;
  verify_reset(): void;
  verify_base_import(pointer: number, len: number): number;
  intent_verify(
    intentPointer: number,
    intentLen: number,
    candidatePointer: number,
    candidateLen: number,
  ): number;
}

/**
 * The component's own verifier driver, reduced to the calls this file makes. The real one lives in
 * `component/protocol.ts` behind the push transaction, which no unit test can enter.
 */
function verifier() {
  const exports = instantiateVerify().exports as unknown as VerifyExports;
  const write = (bytes: Uint8Array) => {
    const pointer = exports.input_alloc(bytes.byteLength);
    if (pointer === 0) throw new Error("CRDT verifier refused an allocation.");
    new Uint8Array(exports.memory.buffer, pointer, bytes.byteLength).set(bytes);
    return pointer;
  };
  return {
    reset: () => {
      exports.verify_reset();
    },
    import: (bytes: Uint8Array) => {
      const pointer = write(bytes);
      try {
        if (exports.verify_base_import(pointer, bytes.byteLength) !== 0) {
          throw new Error("CRDT verifier refused a causal base import.");
        }
      } finally {
        exports.input_free(pointer, bytes.byteLength);
      }
    },
    verify: (intent: Uint8Array, candidate: Uint8Array) => {
      const intentPointer = write(intent);
      const candidatePointer = write(candidate);
      try {
        return exports.intent_verify(
          intentPointer,
          intent.byteLength,
          candidatePointer,
          candidate.byteLength,
        );
      } finally {
        exports.input_free(intentPointer, intent.byteLength);
        exports.input_free(candidatePointer, candidate.byteLength);
      }
    },
  };
}

async function loroIntent(
  peerId: string,
  candidate: Uint8Array,
  peers: string[] = [],
): Promise<Uint8Array> {
  return new TextEncoder().encode(
    JSON.stringify({
      kind: "loro",
      peerId,
      peers,
      intent: { op: "apply", updateHash: await bytesHash(candidate.slice().buffer) },
    }),
  );
}

/** One authored update from `doc`, exported against everything it already held. */
function authored(doc: LoroDoc, write: (doc: LoroDoc) => void): Uint8Array {
  const from = doc.version();
  write(doc);
  doc.commit();
  return doc.export({ mode: "update", from });
}

describe("structural Loro effect verification against the real verifier artifact", () => {
  test("accepts an update authored on causal history the base already holds", async () => {
    const verify = verifier();
    const doc = sampleDoc();
    const peerId = doc.peerIdStr;
    const first = authored(doc, (target) => target.getText("body").insert(0, "hello"));
    const second = authored(doc, (target) => target.getText("body").insert(5, " world"));

    verify.reset();
    expect(verify.verify(await loroIntent(peerId, first), first)).toBe(1);
    verify.import(first);
    // An editing session's second update names operations that live only in the field's history.
    // Reading the candidate in isolation cannot resolve them, and every write after the first in
    // any real document is this shape.
    expect(verify.verify(await loroIntent(peerId, second), second)).toBe(1);
  });

  test("refuses an update the declaring peer did not author", async () => {
    const verify = verifier();
    const doc = sampleDoc();
    const update = authored(doc, (target) => target.getText("body").insert(0, "mine"));
    const other = sampleDoc();

    verify.reset();
    expect(verify.verify(await loroIntent(other.peerIdStr, update), update)).toBe(0);
  });

  test("admits a span's authors only from the client's registered peer set", async () => {
    const verify = verifier();
    const mine = sampleDoc();
    const foreign = sampleDoc();
    const first = authored(mine, (target) => target.getText("body").insert(0, "mine"));
    foreign.import(first);
    authored(foreign, (target) => target.getText("body").insert(4, "theirs"));
    // One span carrying both authors. Admission must read the authors out of the bytes: the
    // declaring peer wrote part of it, so trusting the declaration alone would let this client
    // relay operations minted under a peer it does not own.
    const both = foreign.export({ mode: "update", from: sampleDoc().version() });

    verify.reset();
    expect(verify.verify(await loroIntent(mine.peerIdStr, both), both)).toBe(0);
    verify.reset();
    expect(verify.verify(await loroIntent(mine.peerIdStr, both, [foreign.peerIdStr]), both)).toBe(
      1,
    );
  });

  test("refuses an update whose causal dependencies the field never received", async () => {
    const verify = verifier();
    const doc = sampleDoc();
    const stranded = authored(doc, (target) => target.getText("body").insert(0, "first"));
    const dependent = authored(doc, (target) => target.getText("body").insert(5, "second"));

    verify.reset();
    expect(verify.verify(await loroIntent(doc.peerIdStr, dependent), dependent)).toBe(0);
    verify.import(stranded);
    expect(verify.verify(await loroIntent(doc.peerIdStr, dependent), dependent)).toBe(1);
  });
});

interface MaterializeExports {
  memory: WebAssembly.Memory;
  input_alloc(len: number): number;
  input_free(pointer: number, len: number): void;
  verify_reset(): void;
  materialize_json(pointer: number, len: number): number;
  output_pointer(): number;
  output_len(): number;
}

/** One kind's value on a verifier holding no imported base, read straight out of the artifact. */
function materialized(instance: WebAssembly.Instance, kind: EmbeddedCrdtKind): unknown {
  const exports = instance.exports as unknown as MaterializeExports;
  exports.verify_reset();
  const bytes = new TextEncoder().encode(kind);
  const pointer = exports.input_alloc(bytes.byteLength);
  if (pointer === 0) throw new Error("CRDT verifier refused an allocation.");
  new Uint8Array(exports.memory.buffer, pointer, bytes.byteLength).set(bytes);
  try {
    if (exports.materialize_json(pointer, bytes.byteLength) !== 0) {
      throw new Error("CRDT verifier refused a materialization.");
    }
    return JSON.parse(
      new TextDecoder().decode(
        new Uint8Array(exports.memory.buffer, exports.output_pointer(), exports.output_len()),
      ),
    );
  } finally {
    exports.input_free(pointer, bytes.byteLength);
  }
}

describe("the empty value of a collaborative field", () => {
  // Nothing carries this value across the boundary: each side synthesizes it from its own schema.
  // The two only stay interchangeable while this holds.
  test("agrees with the artifact that materializes a field holding no causal state", () => {
    const scalar = instantiateScalar();
    const loro = instantiateLoro();
    for (const kind of ["text", "count", "set"] as const) {
      expect(materialized(scalar, kind)).toEqual(emptyCrdtValue(kind));
    }
    expect(materialized(loro, "loro")).toEqual(emptyCrdtValue("loro"));
  });
});
