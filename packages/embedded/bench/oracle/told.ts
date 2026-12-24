/**
 * When a store's transport tells a page the core took its mutation (docs/spec/queries/watches.yaml,
 * Taken; docs/spec/runtime/calls.yaml, Took): never in a turn that ran the mutation and holds its
 * answers back, since the page then lands answers without its own write.
 */
import { Host } from "../../src/storage/host";
import { Loop, type CoreAddon } from "../../src/storage/loop";

export class Told {
  /** What the transport told early, or nothing while `listed` in `reds/`. */
  async run(listed: boolean): Promise<string[]> {
    const turns: number[] = [];
    const addon: CoreAddon = {
      call: () => new Uint8Array(),
      // A core's reply that owes nothing, wakes at nothing and carries no effect: the turn answered
      // neither the call nor a watch, and names no wait of it.
      exchange: (_mono, _wall, inputs) => {
        turns.push(inputs.length);
        return Uint8Array.of(0, 0, 0);
      },
      close: () => {},
    };
    const unread = async () => await Promise.reject(new TypeError("no slot is read"));
    const loop = new Loop(addon, new Host("told", { read: unread, fill: unread, empty: unread }));
    let told = false;
    const { answered } = loop.client.open(
      {
        kind: "call",
        request: {
          kind: "mutation",
          name: "blocks:type",
          args: new Uint8Array(),
          stand: { kind: "any" },
        },
      },
      undefined,
      () => {
        told = true;
      },
    );
    void answered.catch(() => undefined);
    for (let turn = 0; turn < 3; turn++) await new Promise((next) => setImmediate(next));
    loop.client.close(new TypeError("the check is over"));
    if (!turns.some((length) => length > 0)) return ["no turn took the mutation"];
    if (told !== listed)
      return listed
        ? ["a listed transport tells no mutation early: delete its row from bench/oracle/reds/"]
        : [
            "a transport told the page its mutation was taken in a turn that settled nothing and handed no answer of its write",
          ];
    return [];
  }
}
