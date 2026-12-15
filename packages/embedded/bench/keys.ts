import { type Room, Writer } from "../src/lib/writer";
import {
  type CoreEffect,
  type CoreInput,
  readEffect,
  reply,
  writeInput,
} from "../src/storage/call";
import type { Slot } from "../src/storage/slot";

/**
 * A bare core's device key, for a check that drives the core's turns itself: the core started
 * offline against a deployment, which names the slot, then each turn's slot effects performed on
 * the host's slot and answered, every other effect let go, until the core names its key
 * (docs/spec/sync/keys.yaml, Slot).
 */
export class Keyer {
  /**
   * `deployment` is the URL the core is started against; `room`, for a core that reads its inputs
   * in place, is where each turn's inputs are written.
   */
  constructor(
    private readonly slot: Slot,
    private readonly deployment: string,
    private readonly room?: Room,
  ) {}

  /** The device key, once `exchange`, one turn of the core, has answered it. */
  async run(exchange: (inputs: Uint8Array<ArrayBuffer>) => Uint8Array): Promise<Uint8Array> {
    const start = new Writer(64, this.room);
    writeInput(start, { kind: "network", online: false });
    writeInput(start, {
      kind: "start",
      call: 0,
      options: {
        url: this.deployment,
        schemaHash: "",
        moduleGraphHash: "",
        contractId: "",
        label: "Bench",
      },
    });
    let effects = this.effects(exchange(start.finish()));
    for (;;) {
      const inputs: CoreInput[] = [];
      for (const effect of effects) {
        if (effect.kind === "keyed" && effect.key !== undefined) return effect.key;
        if (effect.kind === "slot") {
          const secret = await this.slot.read(effect.name);
          inputs.push({
            kind: "slotted",
            op: effect.op,
            marker: false,
            ...(secret === undefined ? {} : { secret }),
          });
        } else if (effect.kind === "fill") {
          await this.slot.fill(effect.name, effect.secret);
          inputs.push({ kind: "filled", op: effect.op });
        } else if (effect.kind === "trace" && effect.span === "slot") {
          throw new Error(`the device's slot failed: ${effect.failure.message}`);
        }
      }
      if (inputs.length === 0) throw new Error("the core asked for no device key");
      const out = new Writer(64, this.room);
      for (const input of inputs) writeInput(out, input);
      effects = this.effects(exchange(out.finish()));
      out.wipe();
    }
  }

  private effects(bytes: Uint8Array): CoreEffect[] {
    return reply(bytes, (input) => {
      input.bool();
      if (input.bool()) input.f64();
      const effects: CoreEffect[] = [];
      while (!input.done) effects.push(readEffect(input));
      return effects;
    });
  }
}
