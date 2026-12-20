// docs/spec/runtime/modules.yaml, Lazy, Failed; docs/spec/runtime/engine.yaml, Gate, Memory
import { armed } from "./armed.ts";
import { query } from "./lib.ts";

const held: { at: number; text: string }[] = [];
if (armed.on) for (let at = 0; ; at++) held.push({ at, text: String(at).repeat(16) });

export const count = query(async () => held.length);

export const again = query(async () => held.length);
