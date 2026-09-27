import { expect } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { compareBytes, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import type { Address, Host, MergeEffect } from "./hosted";

const encoder = new TextEncoder();
export const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(16, counter, false);
  return out;
};

const scalarId = (group: Uint8Array, ordinal: number, offset: number): Uint8Array => {
  const out = new Uint8Array(27);
  out.set(group);
  out[24] = ordinal;
  out[25] = (offset >> 8) & 0xff;
  out[26] = offset & 0xff;
  return out;
};

/** One device typing into one text field, authoring each splice as the canonical group a client would. */
export class Typist {
  readonly #actor: Uint8Array;
  #counter = 0n;
  readonly #clock = new Clock(0n);
  readonly #scalars: Uint8Array[] = [];
  #effects = 0;

  constructor(
    readonly at: Address,
    readonly actorId = "aabbccddeeff00112233445566778899",
  ) {
    this.#actor = unhex(actorId);
  }

  async splice(index: number, remove: number, insert: string, as: "splice" | "merge") {
    const operations: AuthoredOperation[] = [];
    const group = groupId(this.#actor, this.#counter);
    if (remove > 0) {
      const scalarIds = this.#scalars.slice(index, index + remove).sort(compareBytes);
      operations.push({ type: "textRetract", address: null, scalarIds });
    }
    const inserted = Array.from(insert);
    if (inserted.length > 0) {
      const before = this.#scalars[index - 1];
      operations.push({
        type: "textInsert",
        address: null,
        after: before ?? null,
        text: encoder.encode(insert),
      });
    }
    const frame = new Frame(
      {
        groupId: group,
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        authorContext: this.#clock.context.leaves,
      },
      operations,
    );
    const payload = frame.bytes.slice().buffer;
    this.#effects += 1;
    const hash = await bytesHash(payload);
    const effect: MergeEffect = {
      effectId: `${this.at.rowId}/${this.at.field}:${this.actorId}:${this.#effects}`,
      actorId: this.actorId,
      ...this.at,
      kind: "text",
      paged: false,
      payload,
      hash,
      intent:
        as === "merge"
          ? { op: "merge", updateHash: hash }
          : { op: "splice", index, delete: remove, insert },
    };
    const ordinal = remove > 0 ? 1 : 0;
    const commit = () => {
      this.#clock.advance(frame.group, frame.root, frame.context);
      this.#counter += 1n;
      this.#scalars.splice(
        index,
        remove,
        ...inserted.map((_, offset) => scalarId(group, ordinal, offset)),
      );
    };
    return { effect, commit };
  }

  get length() {
    return this.#scalars.length;
  }
}

/** Type `count` scalars at the end of the text, sixteen groups a push, folding what is due. */
export async function grow(host: Host, typist: Typist, count: number) {
  for (let remaining = count; remaining > 0; remaining -= 16) {
    const effects: MergeEffect[] = [];
    for (let index = 0; index < Math.min(16, remaining); index += 1) {
      const step = await typist.splice(typist.length, 0, "a", "merge");
      effects.push(step.effect);
      step.commit();
    }
    const pushed = await host.push(effects);
    expect(pushed.result.outcome).toBe("applied");
    await host.folds();
  }
}
