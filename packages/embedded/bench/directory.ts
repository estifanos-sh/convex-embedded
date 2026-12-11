import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { env } from "node:process";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { SignIn } from "../../../demos/notes/lib/signin";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/generated";
import { Hasher, Hex } from "../src/lib/digest";
import { Domain } from "../src/lib/domain";
import { record, text } from "../src/lib/record";
import { writePublic } from "../src/lib/sealed";
import { Writer } from "../src/lib/writer";
import { Marks } from "./marks";
import { published } from "./ring";
import { encodeSent } from "./sent";
import type { Venue } from "./search";
import { Verdict } from "./verdict";
import type { Carried, Retired } from "../../../docs/spec/mutations/admission.yaml";
import type { Members } from "../../../docs/spec/sync/peers.yaml";

const push = makeFunctionReference<"mutation">("embedded:push");
const pull = makeFunctionReference<"query">("embedded:pull");
const ED25519 = { name: "Ed25519" } as const;

type Usage = { calls: number; read: number; written: number };
type Listed = { principal: string | null; directory: { key: string; relay?: string }[] };

/** One device the check plays: a signed-in client, its replica and its Ed25519 key. */
class Device {
  private constructor(
    readonly client: ConvexHttpClient,
    readonly replica: string,
    readonly key: Uint8Array<ArrayBuffer>,
    private readonly signer: CryptoKey,
  ) {}

  static async open(url: string, name: string): Promise<Device> {
    const client = new ConvexHttpClient(url);
    client.setAuth(await new SignIn(name).token(Date.now()));
    const pair = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const replica = Hex.encode(crypto.getRandomValues(new Uint8Array(16)));
    return new Device(client, replica, key, pair.privateKey);
  }

  /** Another device of this one's principal: its client, a key and a replica of its own. */
  async sibling(): Promise<Device> {
    const pair = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const replica = Hex.encode(crypto.getRandomValues(new Uint8Array(16)));
    return new Device(this.client, replica, key, pair.privateKey);
  }

  async read(): Promise<Listed> {
    const answer = record(await this.client.query(pull, { request: { kind: "directory" } }));
    const rows = Array.isArray(answer?.directory) ? answer.directory : [];
    return {
      principal: text(answer?.principal) ?? null,
      directory: rows.flatMap((row) => {
        const key = text(record(row)?.key);
        return key === undefined ? [] : [{ key }];
      }),
    };
  }

  /** The row request this device's key proves for `principal`. */
  async row(principal: string, relay: string): Promise<Record<string, unknown>> {
    const signed = new Hasher(Domain.DIRECTORY).text(principal).fixed(this.key).finish();
    const proof = await crypto.subtle.sign(ED25519, this.signer, signed.slice());
    const out = new Writer();
    writePublic(out, published());
    return {
      kind: "directory",
      contract: CURRENT_WIRE_CONTRACT_ID,
      replicaId: this.replica,
      key: this.key.slice().buffer,
      relay,
      proof,
      published: out.finish().buffer,
    };
  }

  /** The code `request` is refused with under this device's token, none when it is written. */
  async write(request: Record<string, unknown>): Promise<string | undefined> {
    try {
      await this.client.mutation(push, { request });
      return undefined;
    } catch (error) {
      const data = record(Reflect.get(Object(error), "data"));
      return text(data?.code) ?? String(error).slice(0, 200);
    }
  }
}

/**
 * The `directory` product check ({@link Members}, {@link Retired}, {@link Carried}): two devices
 * of one principal each write their directory row and read both; a device of another principal
 * reads none of them; a row replayed under another principal's token is refused
 * `EMBEDDED_PEER_REFUSED`; after `replicas:retire` the retired device's row is gone from its
 * principal's read, and neither its replica nor its key lists again; a read touches its principal's
 * rows alone, at 8 rows and at 80. Then one device pushes the other's next record, carried, and the documents
 * the deployment read and wrote for it are those of the author pushing it itself.
 */
export class DirectoryCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out } = this.setting;
    const verdict = new Verdict(out, scale, "directory");
    verdict.watch();
    if (out === undefined) verdict.fail("the directory check reads the function log beside it");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const [a, b, c] = await Promise.all([
      Device.open(url, `directory-${run}-one`),
      Device.open(url, `directory-${run}-one`),
      Device.open(url, `directory-${run}-other`),
    ]);
    const principal = (await a.read()).principal ?? verdict.fail("a signed-in read named no one");
    const other = (await c.read()).principal ?? verdict.fail("a signed-in read named no one");
    if (principal === other) verdict.fail("two names read as one principal");

    const usage = async (op: () => Promise<unknown>, of = "embedded:push"): Promise<Usage> => {
      const since = await marks.fence(hosted);
      await op();
      const until = await marks.fence(hosted);
      const used: Usage = { calls: 0, read: 0, written: 0 };
      for (const event of marks.lines(since)) {
        if (Number(event.timestamp) >= until) continue;
        if (String(event.identifier).replace(".js", "") !== of) continue;
        const stats = record(event.usageStats) ?? {};
        used.calls += 1;
        used.read += Number(stats.databaseReadDocuments ?? 0);
        used.written += Number(stats.databaseWriteDocuments ?? 0);
      }
      return used;
    };

    const rowA = await a.row(principal, "https://a.relay");
    const wroteA = await usage(() => a.write(rowA));
    const again = await usage(() => a.write(rowA));
    const refusedB = await b.write(await b.row(principal, "https://b.relay"));
    if (refusedB !== undefined) failures.push(`the second device's row was refused ${refusedB}`);
    const keys = new Set([Hex.encode(a.key), Hex.encode(b.key)]);
    for (const [name, device] of [
      ["one", a],
      ["two", b],
    ] as const) {
      const read = (await device.read()).directory.filter((row) => keys.has(row.key)).length;
      console.log(`check directory: device ${name} reads ${read} of its principal's 2 rows`);
      if (read !== 2) failures.push(`device ${name} read ${read} of its principal's 2 rows`);
    }
    const none = (await c.read()).directory.length;
    console.log(`check directory: a principal with no rows reads ${none}`);
    if (none !== 0) failures.push(`a principal with no rows read ${none}`);
    const foreign = (await c.read()).directory.filter((row) => keys.has(row.key)).length;
    console.log(`check directory: another principal's device reads ${foreign} of them`);
    if (foreign !== 0) failures.push(`another principal's device read ${foreign} rows`);
    const replayed = await c.write(rowA);
    console.log(`check directory: a row replayed under another principal's token: ${replayed}`);
    if (replayed !== "EMBEDDED_PEER_REFUSED")
      failures.push(`a replayed row answered ${replayed ?? "written"}`);
    console.log(
      `check directory: a row written ${wroteA.read} read ${wroteA.written} written, the same row again ${again.read} read ${again.written} written`,
    );

    if (again.written !== 0) failures.push(`the same row again wrote ${again.written} documents`);

    // A directory read is its principal's rows alone: another principal growing from 8 rows to 80
    // moves the documents its own read touches by 72 and those of this one's read by none.
    const reads: { other: Usage; own: Usage }[] = [];
    let listed = 0;
    for (const size of [8, 80]) {
      for (; listed < size; listed += 1) {
        const sibling = await c.sibling();
        const refused = await sibling.write(await sibling.row(other, "https://c.relay"));
        if (refused !== undefined) verdict.fail(`another principal's row was refused ${refused}`);
      }
      // A write to this principal's rows, so its read is run again rather than cached.
      await a.write(await a.row(principal, `https://a${size}.relay`));
      reads.push({
        other: await usage(() => c.read(), "embedded:pull"),
        own: await usage(() => a.read(), "embedded:pull"),
      });
    }
    const [small, large] = reads;
    if (small === undefined || large === undefined)
      verdict.fail("a directory read was not measured");
    const [other8, own8, other80, own80] = [small.other, small.own, large.other, large.own];
    console.log(
      `check directory: a read of 8 rows read ${other8.read} documents, of 80 ${other80.read} (${other80.read - other8.read} more); its 2-row principal's read beside them ${own8.read} and ${own80.read}`,
    );
    if (other80.read - other8.read !== 72)
      failures.push(`a read of 80 rows read ${other80.read - other8.read} more than one of 8`);
    if (own80.read !== own8.read)
      failures.push(`another principal's rows moved this one's read ${own8.read} to ${own80.read}`);

    // A carried batch is the author's own record pushed by another device of its principal.
    const { epoch } = (await hosted.query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    })) as { epoch: { id: string } | null };
    let counter = 0;
    const batch = (carried: boolean, acks: boolean) => ({
      kind: "batch",
      ...(epoch === null ? {} : { epoch: epoch.id }),
      partition: principal,
      replicaId: b.replica,
      contract: CURRENT_WIRE_CONTRACT_ID,
      ...(acks && counter > 0 ? { acked: counter - 1 } : {}),
      ...(carried ? { carried: true } : {}),
      records: [
        encodeSent({
          functionName: "notes:flag",
          args: { run: `${run}-${counter}` },
          counter,
          clock: 0,
          minted: 0,
          logicalFingerprint: new ArrayBuffer(8),
          mutationTime: Date.now(),
          randomSeed: `${run}-${counter}`,
        }),
      ],
    });
    const send = async (
      device: Device,
      carried: boolean,
      acks = false,
    ): Promise<[Usage, string]> => {
      const request = batch(carried, acks);
      let outcome = "";
      const used = await usage(async () => {
        const answered = record(await device.client.mutation(push, { request }));
        const answers = Array.isArray(answered?.answers) ? answered.answers : [];
        outcome = text(record(answers[0])?.outcome) ?? JSON.stringify(answered);
      });
      counter += 1;
      return [used, outcome];
    };
    // The author's own batch acknowledging nothing is the carried one's control: an `acked` also
    // retires a receipt, which no carried batch names.
    const [bound, first] = await send(b, false);
    const [acked, second] = await send(b, false, true);
    const [own, fourth] = await send(b, false);
    const [carried, third] = await send(a, true);
    const [, unbound] = await send(c, true);
    console.log(
      `check directory: the author's first push ${first} (${bound.read} read, ${bound.written} written), its next acknowledging the first ${second} (${acked.read} read, ${acked.written} written), its next acknowledging nothing ${fourth} (${own.read} read, ${own.written} written); the next carried by its principal's other device ${third} (${carried.read} read, ${carried.written} written, 0 signatures); carried by another principal ${unbound}`,
    );
    if (third !== "none" && third !== "merge")
      failures.push(`a carried batch was answered ${third}`);
    if (carried.read !== own.read || carried.written !== own.written)
      failures.push(
        `a carried batch read ${carried.read} and wrote ${carried.written} documents, its author's own ${own.read} and ${own.written}`,
      );
    if (unbound !== "unbound")
      failures.push(`another principal's carried batch was answered ${unbound}`);

    const unset = () =>
      verdict.fail("the directory check retires a replica through EMBEDDED_BENCH_CONVEX");
    const convex = env.EMBEDDED_BENCH_CONVEX ?? unset();
    const project = env.EMBEDDED_BENCH_PROJECT ?? unset();
    execFileSync(
      convex,
      ["run", "--component", "embedded", "replicas:retire", JSON.stringify({ replica: a.replica })],
      { cwd: project, encoding: "utf8" },
    );
    const left = (await b.read()).directory.filter((row) => keys.has(row.key));
    const gone = !left.some((row) => row.key === Hex.encode(a.key));
    console.log(
      `check directory: after retiring device one its principal reads ${left.length} rows, device one's ${gone ? "gone" : "still there"}`,
    );
    if (!gone || left.length !== 1)
      failures.push(`after a retire the principal reads ${left.length}`);
    // Device one never pushed, so no admission row of it holds the retire.
    const relisted = await a.write(rowA);
    const renamed = await a.write({ ...rowA, replicaId: (await a.sibling()).replica });
    console.log(
      `check directory: the retired device's row again: ${relisted ?? "written"}; its key under a fresh replica: ${renamed ?? "written"}`,
    );
    if (relisted !== "EMBEDDED_PEER_REFUSED" || renamed !== "EMBEDDED_PEER_REFUSED")
      failures.push(
        `a retired replica listed again (${relisted ?? "written"}, a fresh replica ${renamed ?? "written"})`,
      );

    const report = {
      browser: "node",
      rows: [],
      check: { pass: failures.length === 0, failures },
    };
    for (const failure of failures) console.error(`check directory: ${failure}`);
    const written = `${out}.backend.${scale}.directory.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
