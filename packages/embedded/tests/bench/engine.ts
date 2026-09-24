import * as hegel from "@hegeldev/hegel";
import { performance } from "node:perf_hooks";

import { FieldEngine } from "../../src/component/merge/engine";
import { Refusal } from "../../src/merge/refusal";
import { history, settings, type Kind } from "../testkit/merge/history";

/**
 * The TypeScript engine applying drawn histories of 5, 20 and 100 steps, one frame per import as
 * a push delivers them: milliseconds per history and per applied frame. Information only; the
 * counted gate is `tests/storage/clock.ts`.
 */

const SIZES = [5, 20, 100];
const HISTORIES = Number(process.env["EMBEDDED_ENGINE_BENCH_HISTORIES"] ?? 40);
const ROUNDS = Number(process.env["EMBEDDED_ENGINE_BENCH_ROUNDS"] ?? 5);

const apply = (kind: Kind, frames: readonly Uint8Array[]): void => {
  const engine = new FieldEngine(0n);
  for (const frame of frames) {
    try {
      engine.import(frame.slice().buffer, kind);
    } catch (error) {
      if (!(error instanceof Refusal)) throw error;
    }
  }
};

const quantile = (sorted: readonly number[], at: number): number =>
  sorted[Math.min(sorted.length - 1, Math.floor(at * sorted.length))] ?? 0;

for (const size of SIZES) {
  const drawn: { kind: Kind; frames: Uint8Array[] }[] = [];
  hegel.test((tc) => {
    drawn.push(history(tc, size));
  }, settings(HISTORIES));
  for (const { kind, frames } of drawn) apply(kind, frames);
  const samples: number[] = [];
  let frames = 0;
  for (let round = 0; round < ROUNDS; round += 1) {
    for (const each of drawn) {
      const started = performance.now();
      apply(each.kind, each.frames);
      samples.push(performance.now() - started);
      frames += each.frames.length;
    }
  }
  samples.sort((left, right) => left - right);
  const total = samples.reduce((sum, each) => sum + each, 0);
  console.log(
    JSON.stringify({
      steps: size,
      histories: drawn.length,
      rounds: ROUNDS,
      meanFrames: frames / samples.length,
      meanMs: total / samples.length,
      medianMs: quantile(samples, 0.5),
      p95Ms: quantile(samples, 0.95),
      maxMs: samples.at(-1),
      msPerFrame: total / frames,
    }),
  );
}
