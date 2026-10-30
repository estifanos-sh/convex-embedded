/** {@link Purge} audited after every batch of seeded traces with devices that leave, return stale and learn at random. */
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Random } from "../linear/data";
import { Simulation } from "./component";
import type { Purge } from "../../../../docs/spec/fields/drops.yaml";
import type { Carried, Floored } from "../../../../docs/spec/fields/pins.yaml";

export interface Stale {
  readonly seed: number;
  readonly steps: number;
  readonly audited: Simulation["audited"];
  /** Devices a stale record parted from the feed ({@link Floored}); the trace goes on without them. */
  readonly diverged: number;
  /** Devices left with records unresolved, which hold the floor ({@link Carried}). */
  readonly held: number;
  readonly violation: string | undefined;
  readonly thrown: string | undefined;
}

export class StaleWriter {
  static size(simulation: Simulation, w: number): number | undefined {
    if (simulation.diverged.has(w)) return undefined;
    try {
      const device = simulation.devices[w] as { overlay(): { order: { visible: number } } };
      return device.overlay().order.visible;
    } catch (error) {
      if (!(error instanceof EmbeddedInvariantError)) throw error;
      simulation.diverge(w);
      return undefined;
    }
  }

  static part(simulation: Simulation): void {
    const counts = new Map<string, number>();
    const texts = simulation.devices.map((device, w) =>
      simulation.diverged.has(w) ? undefined : device.text.render(),
    );
    for (const text of texts) if (text !== undefined) counts.set(text, (counts.get(text) ?? 0) + 1);
    const [common] = [...counts].sort(([, a], [, b]) => b - a)[0] ?? [];
    for (const [w, text] of texts.entries())
      if (text !== undefined && text !== common) simulation.diverge(w);
  }

  static async run(seed: number, devices: number, steps: number): Promise<Stale> {
    const random = new Random(seed);
    const simulation = new Simulation(devices, Number.POSITIVE_INFINITY);
    simulation.audit = true;
    let at = 0;
    let thrown: string | undefined;
    try {
      await simulation.start();
      await simulation.author(0, [[0, 0, "S"]]);
      await simulation.sequence(0);
      for (const w of simulation.devices.keys()) simulation.learn(w);
      for (; at < steps; at++) {
        const w = random.below(devices);
        const roll = random.below(10);
        if (roll < 6) {
          const size = StaleWriter.size(simulation, w);
          if (size === undefined) continue;
          const index = 1 + random.below(size);
          const remove = random.below(2) === 0 ? Math.min(1 + random.below(2), size - index) : 0;
          const insert =
            remove === 0 || random.below(2) === 0 ? String.fromCodePoint(0x4e00 + at) : "";
          await simulation.author(w, [[index, remove, insert]]);
        } else if (roll < 8) await simulation.sequence(w);
        else if (roll < 9) simulation.learn(w);
        else {
          if (!simulation.away.delete(w)) simulation.away.add(w);
          await simulation.pins();
        }
      }
      simulation.away.clear();
      for (const w of simulation.diverged) simulation.away.add(w);
      await simulation.pins();
      for (const w of simulation.devices.keys()) await simulation.sequence(w);
      StaleWriter.part(simulation);
      for (
        let round = 0;
        round < 40 && (simulation.audited.due > 0 || !(await simulation.drained()));
        round++
      ) {
        const poker = [...simulation.devices.keys()].find(
          (w) => StaleWriter.size(simulation, w) !== undefined,
        );
        if (poker === undefined) break;
        await simulation.author(poker, [[0, 0, "x"]]);
        for (const w of simulation.devices.keys()) await simulation.sequence(w);
      }
    } catch (error) {
      thrown = `step ${at}: ${error instanceof Error ? error.message : String(error)}`;
    }
    return {
      seed,
      steps,
      audited: simulation.audited,
      diverged: simulation.diverged.size,
      held: simulation.devices.filter(
        (device, w) => !simulation.diverged.has(w) && device.inflight.length > 0,
      ).length,
      violation: simulation.violation,
      thrown,
    };
  }

  static async faults(seeds: number): Promise<readonly [number, number]> {
    let taken = 0;
    let left = 0;
    for (let seed = 1; seed <= seeds; seed++) {
      const run = await StaleWriter.run(seed, 4, 80);
      taken += run.audited.violations + (run.thrown === undefined ? 0 : 1);
      left += run.held === 0 && run.diverged < 4 ? run.audited.due : 0;
    }
    return [taken, left];
  }
}
