import { Frame } from "./frame.js";

const length = (bytes: Uint8Array, at: number): number =>
  new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(at, false);

/**
 * A checkpoint is exactly the frames it folds, each behind its own `u32` length, rather than a
 * second encoding that could disagree with them.
 */
export class Checkpoint {
  readonly frames: readonly Frame[];

  constructor(frames: readonly Frame[]) {
    this.frames = frames;
  }

  static decode(bytes: Uint8Array): Checkpoint {
    const frames: Frame[] = [];
    let at = 0;
    while (at < bytes.length) {
      if (at + 4 > bytes.length) throw new Error("merge checkpoint is truncated.");
      const size = length(bytes, at);
      at += 4;
      if (at + size > bytes.length) throw new Error("merge checkpoint frame runs past its end.");
      frames.push(Frame.decode(bytes.subarray(at, at + size)));
      at += size;
    }
    return new Checkpoint(frames);
  }

  encode(): Uint8Array<ArrayBuffer> {
    const total = this.frames.reduce((sum, frame) => sum + frame.bytes.length + 4, 0);
    const out = new Uint8Array(new ArrayBuffer(total));
    const view = new DataView(out.buffer);
    let at = 0;
    for (const { bytes } of this.frames) {
      view.setUint32(at, bytes.length, false);
      out.set(bytes, at + 4);
      at += bytes.length + 4;
    }
    return out;
  }

  rekey(epoch: bigint): Checkpoint {
    return new Checkpoint(this.frames.map((frame) => frame.rekey(epoch)));
  }
}

/**
 * One update: a lone group frame, or a checkpoint of them.
 *
 * The component feeds both through one door — a push carries one authored group, or, when a
 * re-offer carries everything durable state is missing, a container of them. Two groups cannot
 * become one without changing their identities, so the alternative to accepting a container is
 * losing one of them.
 */
export const Update = {
  decode(bytes: Uint8Array): Frame | Checkpoint {
    try {
      return Frame.decode(bytes);
    } catch {
      // The checkpoint path owns its own length-delimited validation.
    }
    return Checkpoint.decode(bytes);
  },

  frames(update: Frame | Checkpoint): readonly Frame[] {
    return update instanceof Frame ? [update] : update.frames;
  },

  /** The same update in another epoch, framed as it arrived. */
  rekey(bytes: Uint8Array, epoch: bigint): Uint8Array<ArrayBuffer> {
    const update = Update.decode(bytes);
    if (update instanceof Frame) {
      const out = new Uint8Array(new ArrayBuffer(bytes.length));
      out.set(update.rekey(epoch).bytes);
      return out;
    }
    return update.rekey(epoch).encode();
  },
};
