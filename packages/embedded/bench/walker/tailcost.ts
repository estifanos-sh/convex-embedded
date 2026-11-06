import { randomBytes } from "node:crypto";

import { Handed } from "../../src/component/sequenced/handed";
import { Tail } from "../../src/component/sequenced/tail";
import { Frontier, Row } from "../../src/sequence/fold/row";
import { Writer } from "../../src/sequence/id";
import type { Delta } from "../../../../docs/spec/fields/log.yaml";

type Phase = "push" | "replay" | "component";

/** {@link Delta}: the codec calls and map writes a record's tail steps spend, at `k` and `4k` records of one push. */
export class TailCost {
  static run(flavor: "slim" | "full", k: number): Map<Phase, { codec: number; sets: number }> {
    const tally = {
      push: { codec: 0, sets: 0 },
      replay: { codec: 0, sets: 0 },
      component: { codec: 0, sets: 0 },
    };
    let phase: Phase = "push";
    const count = (kind: "codec" | "sets"): void => {
      tally[phase][kind] += 1;
    };
    const decode = Row.decode;
    const encode = Row.prototype.encode;
    const set = Map.prototype.set;
    Reflect.set(Row, "decode", (bytes: Uint8Array) => {
      count("codec");
      return Reflect.apply(decode, Row, [bytes]);
    });
    Row.prototype.encode = function (this: Row) {
      count("codec");
      return Reflect.apply(encode, this, []);
    };
    Map.prototype.set = function (this: Map<unknown, unknown>, key: unknown, value: unknown) {
      count("sets");
      return Reflect.apply(set, this, [key, value]);
    };
    try {
      const writer = Writer.replica(randomBytes(16).toString("hex"));
      const held = new Handed();
      for (let at = 1; at <= k; at += 1) {
        phase = "replay";
        const sent = at === 1 ? undefined : held.wire;
        const bases = new Handed(sent);
        const given =
          sent === undefined ? undefined : flavor === "slim" ? Tail.slim(sent, writer.hex) : sent;
        phase = "component";
        const view = Tail.decode(bases.wire).delta;
        phase = "replay";
        bases.merge(view);
        phase = "component";
        const tail = Tail.decode(given);
        tail.logged(new Row(writer, at, 0, new Frontier([]), []), at, false, true);
        const delta = tail.delta;
        phase = "replay";
        const fresh = new Handed().merge(view).merge(delta);
        phase = "push";
        held.merge(fresh.wire);
      }
    } finally {
      Reflect.set(Row, "decode", decode);
      Row.prototype.encode = encode;
      Map.prototype.set = set;
    }
    return new Map(Object.entries(tally) as [Phase, { codec: number; sets: number }][]);
  }

  static lines(): { lines: string[]; flat: boolean } {
    const lines: string[] = [];
    let flat = true;
    for (const flavor of ["slim", "full"] as const) {
      const spent = new Map<number, Map<Phase, { codec: number; sets: number }>>();
      for (const k of [8, 32]) spent.set(k, TailCost.run(flavor, k));
      for (const phase of ["push", "replay", "component"] as const) {
        const [small, large] = [8, 32].map(
          (k) => spent.get(k)?.get(phase) ?? { codec: 0, sets: 0 },
        );
        for (const kind of ["codec", "sets"] as const) {
          const a = (small?.[kind] ?? 0) / 8;
          const b = (large?.[kind] ?? 0) / 32;
          lines.push(
            `  ${flavor} ${phase.padEnd(9)} ${kind.padEnd(5)} a record: ${a.toFixed(1)} at 8, ${b.toFixed(1)} at 32 (${(b / Math.max(a, 1e-9)).toFixed(2)}x)`,
          );
          if (phase !== "component" && b > a * 1.5) flat = false;
        }
      }
    }
    return { lines, flat };
  }
}
