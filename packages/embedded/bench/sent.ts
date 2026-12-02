import { record as recordOf, text } from "../src/lib/record";
import { Paged } from "../src/server/paged";
import type { Sent } from "../../../docs/spec/sync/push.yaml";

/** The one letter each field of a record goes under ({@link Sent}). */
const KEYS: Readonly<Record<string, string | undefined>> = {
  functionName: "n",
  args: "a",
  counter: "c",
  clock: "k",
  minted: "m",
  randomSeed: "s",
  mutationTime: "t",
  fields: "w",
  held: "h",
  idPaths: "d",
  schedules: "e",
  uploads: "u",
  files: "f",
  revisionCheckpoints: "r",
  chain: "g",
  oversize: "o",
  failed: "x",
};

/**
 * A bench device's record, authored by its field names, as its push sends it ({@link Sent}): each
 * key one letter, no ids minted absent, each insert the id it minted, and the logical fingerprint's
 * eight bytes then each row's print in one byte string.
 */
export function encodeSent(authored: Record<string, unknown>): Record<string, unknown> {
  const sent: Record<string, unknown> = {};
  const bytes = (value: unknown) =>
    value instanceof ArrayBuffer ? new Uint8Array(value) : new Uint8Array(0);
  const fingerprint = new Uint8Array(8);
  fingerprint.set(bytes(authored.logicalFingerprint).subarray(0, 8));
  const rows = bytes(authored.rows);
  const prints = new Uint8Array(8 + rows.length);
  prints.set(fingerprint);
  prints.set(rows, 8);
  sent.p = prints.buffer;
  for (const [name, value] of Object.entries(authored)) {
    if (name === "logicalFingerprint" || name === "rows" || (name === "minted" && value === 0))
      continue;
    if (name === "inserts") {
      const ids = (Array.isArray(value) ? value : []).map((insert) =>
        text(recordOf(insert)?.localId),
      );
      if (ids.length > 0) sent.i = ids.join(",");
      continue;
    }
    if (name === "fields" || name === "held") {
      const pages = Paged.encode(Array.isArray(value) ? value : []);
      if (pages.length > 0) sent[KEYS[name] ?? name] = pages;
      continue;
    }
    const key = KEYS[name];
    if (key !== undefined) sent[key] = value;
  }
  return sent;
}
