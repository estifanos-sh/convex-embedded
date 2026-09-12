type RecipePart =
  | { readonly hex: string }
  | { readonly repeatHex: string; readonly count: number }
  | {
      readonly scalarSeries: {
        readonly actorHex: string;
        readonly start: string;
        readonly count: number;
        readonly suffixHex: string;
      };
    };

const bytes = (value: string): Uint8Array =>
  Uint8Array.from(value.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const u64be = (value: bigint): Uint8Array => {
  const output = new Uint8Array(8);
  new DataView(output.buffer).setBigUint64(0, value, false);
  return output;
};

export const expandWorkloadFrame = (recipe: readonly RecipePart[]): Uint8Array => {
  const parts: Uint8Array[] = [];
  for (const part of recipe) {
    if ("hex" in part) {
      parts.push(bytes(part.hex));
      continue;
    }
    if ("repeatHex" in part) {
      const repeated = bytes(part.repeatHex);
      if (repeated.length !== 1) throw new Error("workload repeat must be one byte");
      parts.push(new Uint8Array(part.count).fill(repeated[0]!));
      continue;
    }
    const { actorHex, start, count, suffixHex } = part.scalarSeries;
    const actor = bytes(actorHex);
    const suffix = bytes(suffixHex);
    if (actor.length !== 16 || suffix.length !== 3) throw new Error("invalid scalar series");
    const output = new Uint8Array(count * 27);
    let at = 0;
    for (let counter = BigInt(start); counter < BigInt(start) + BigInt(count); counter += 1n) {
      output.set(actor, at);
      output.set(u64be(counter), at + 16);
      output.set(suffix, at + 24);
      at += 27;
    }
    parts.push(output);
  }
  const length = parts.reduce((total, part) => total + part.length, 0);
  const output = new Uint8Array(length);
  let at = 0;
  for (const part of parts) {
    output.set(part, at);
    at += part.length;
  }
  return output;
};
