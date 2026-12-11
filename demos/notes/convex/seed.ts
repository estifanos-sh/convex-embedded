import { ConvexError, v } from "convex/values";

import { components, internal } from "./_generated/api";
import { internalAction } from "./_generated/server";
import { IMAGE } from "./samples";

/**
 * Seeds the workspace of the user signed up as `name`, once: the image the showcase page shows is stored first, then the
 * spaces are written, then the marks, a later write than the blocks they mark
 * (docs/spec/fields/kinds.yaml, Rich), with the savepoint taken after them.
 */
export const run = internalAction({
  args: { name: v.string() },
  returns: v.null(),
  handler: async (ctx, { name }) => {
    const user = await ctx.runQuery(components.authUsername.public.getUserIdByUsername, {
      username: name,
    });
    if (user === null) throw new ConvexError({ code: "NOT_FOUND", id: name });
    const bytes = png();
    const storageId = await ctx.storage.store(new Blob([bytes], { type: "image/png" }));
    const made = await ctx.runMutation(internal.samples.workspace, {
      user,
      name,
      image: { storageId, size: bytes.byteLength },
    });
    if (made !== null) await ctx.runMutation(internal.samples.finish, made);
    else await ctx.storage.delete(storageId);
    return null;
  },
});

/**
 * The showcase page's image: a launch timeline of four bars on paper, drawn here because a
 * function stores bytes but reads no file. PNG with stored (uncompressed) deflate blocks, since
 * the runtime has no compressor (RFC 1950, RFC 1951 §3.2.4, PNG §11).
 */
function png(): Uint8Array<ArrayBuffer> {
  const { width, height } = IMAGE;
  const paper = [247, 244, 238];
  const bars = [
    { color: [242, 107, 29], from: 40, to: 210, y: 60 },
    { color: [51, 126, 169], from: 150, to: 330, y: 110 },
    { color: [68, 131, 97], from: 260, to: 400, y: 160 },
    { color: [144, 101, 176], from: 330, to: 440, y: 210 },
  ];
  const row = width * 3 + 1;
  const raw = new Uint8Array(row * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const bar = bars.find(
        (each) => y >= each.y && y < each.y + 28 && x >= each.from && x < each.to,
      );
      const grid = x % 60 === 40 && y >= 40 && y < 250;
      const pixel = bar?.color ?? (grid ? [226, 221, 211] : paper);
      raw.set(pixel, y * row + 1 + x * 3);
    }
  }
  const blocks: number[] = [0x78, 0x01];
  for (let at = 0; at < raw.length; at += 65_535) {
    const size = Math.min(65_535, raw.length - at);
    blocks.push(
      at + size === raw.length ? 1 : 0,
      size & 255,
      size >> 8,
      ~size & 255,
      (~size >> 8) & 255,
    );
    for (let i = at; i < at + size; i++) blocks.push(raw[i] ?? 0);
  }
  blocks.push(...bytes32(adler(raw)));
  const header = [...bytes32(width), ...bytes32(height), 8, 2, 0, 0, 0];
  return new Uint8Array([
    137,
    80,
    78,
    71,
    13,
    10,
    26,
    10,
    ...chunk("IHDR", header),
    ...chunk("IDAT", blocks),
    ...chunk("IEND", []),
  ]);
}

function bytes32(value: number): number[] {
  return [(value >>> 24) & 255, (value >>> 16) & 255, (value >>> 8) & 255, value & 255];
}

function adler(data: Uint8Array): number {
  let a = 1;
  let b = 0;
  for (const byte of data) {
    a = (a + byte) % 65_521;
    b = (b + a) % 65_521;
  }
  return ((b << 16) | a) >>> 0;
}

function chunk(type: string, data: number[]): number[] {
  const body = Array.from({ length: type.length }, (_, at) => type.charCodeAt(at)).concat(data);
  let crc = 0xffff_ffff;
  for (const byte of body) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = crc & 1 ? (crc >>> 1) ^ 0xedb8_8320 : crc >>> 1;
  }
  return [...bytes32(data.length), ...body, ...bytes32(~crc >>> 0)];
}
