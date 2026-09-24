import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { Frame } from "../../src/merge/frame";
import { Refusal } from "../../src/merge/refusal";
import { history, settings } from "../testkit/merge/history";

const counted = vi.hoisted(() => ({ blocks: 0 }));

vi.mock("../../src/merge/hash", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../src/merge/hash")>();
  return {
    ...original,
    sha256Sync: (bytes: Uint8Array) => {
      counted.blocks += Math.ceil((bytes.length + 9) / 64);
      return original.sha256Sync(bytes);
    },
  };
});

/** A leaf's path: 128 branches of two SHA-256 blocks each, and the leaf's one block. */
const PATH = 2 * 128 + 1;
/**
 * A group hashes its own leaf's path once, however many tries attach it, plus the branches above
 * where that path hangs, the root, and its frame's digest.
 */
const PER_GROUP = PATH + 64;

/**
 * Applying a group hashes the one new leaf its placement adds to the clock, not the history
 * before it: a drawn history of 20 steps and one of 200 spend the same SHA-256 compressions per
 * applied group, counted rather than timed.
 */
test("the engine hashes each applied group's leaf path once, whatever the history's size", () => {
  hegel.test((tc) => {
    const size = tc.draw(gs.sampledFrom([20, 200]));
    const { kind, frames } = history(tc, size);
    const engine = new FieldEngine(0n);
    counted.blocks = 0;
    for (const frame of frames) {
      try {
        engine.import(frame.slice().buffer, kind);
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
      }
    }
    const blocks = counted.blocks;
    const applied = frames.filter(
      (frame) => engine.held(Frame.decode(frame).group.id)?.withheld === false,
    ).length;
    expect(blocks, `${applied} applied groups of ${kind} from ${size} steps`).toBeLessThanOrEqual(
      PER_GROUP * applied,
    );
  }, settings(24));
}, 600_000);
