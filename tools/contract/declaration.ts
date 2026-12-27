// The contract declarations (`WIRE_`, `BINDING_`, `PUSH_`, `SEAL_`, `LIMITS_`, `CLOCKS_`,
// `FILES_` and `DIGEST_DECLARATION`) as one JSON value. The surface's `validators` are not declared: each is the digest of what an
// endpoint defined from the package's source exports as its argument or return validator.
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";

import { Exchange } from "./model.ts";
import { Digests, canonical, mask } from "./digests.ts";

type Json = Record<string, any>;

export const PATH = "packages/embedded/src/contract/declaration.ts";
const ENDPOINTS: Record<string, string> = { push: "embedded:push" };
const MAX_SAFE = Number.MAX_SAFE_INTEGER;
/** Each declared record codec: where its Rust is generated. Only the artifact reads a record. */
export const RECORDS: Record<string, string> = {
  push: "crates/storage/src/types/push.rs",
  seal: "crates/seal/src/layout.rs",
};
/** The records the artifact writes as well as reads. */
export const WRITTEN = new Set(["push", "seal"]);
/** The records a reader reads in place, by the type whose view it reads. */
export const VIEWED: Record<string, string> = { push: "Push" };

/**
 * A declared type the binding does not declare again: the store's or replication's own, by its
 * path. `names` holds the variants and fields it spells otherwise, `tuple` marks variants that hold
 * their value unnamed, and `made` how a variant is built from the value read.
 */
export interface Held {
  readonly path: string;
  readonly names?: Record<string, string>;
  readonly tuple?: boolean;
  readonly made?: Record<string, string>;
}

export const HELD: Record<string, Held> = {
  // docs/spec/storage/layout.md, SortKey: a scalar sent as a compound is filed as its own kind.
  Scalar: {
    path: "storage::ColValue",
    names: { int: "Integer", commitTs: "PendingCommitTs" },
    tuple: true,
    made: { compound: "storage::ColValue::of(Some(&{0}))" },
  },
  Bound: { path: "storage::Bound" },
  Order: { path: "storage::Order" },
  IndexDef: { path: "storage::IndexDef" },
  Placement: { path: "storage::TablePlacement" },
  FunctionKind: { path: "storage::ScheduledFunctionKind" },
  FileStoreInput: { path: "storage::FileStoreInput" },
  Reroot: {
    path: "storage::RetainedRevision",
    names: { id: "local_document_id", revId: "archived_rev_id" },
  },
  Cause: { path: "remote::RemoteMutationCause" },
  Paused: { path: "remote::Paused" },
  LogFunction: { path: "remote::sync::Function" },
  Logged: { path: "remote::sync::Logged" },
  UploadReply: { path: "remote::upload::RemoteUploadReply" },
  Upload: { path: "remote::upload::RemoteUploadRequest" },
  Replay: { path: "storage::RunCall" },
};

const bound = (value: unknown): boolean =>
  Number.isInteger(value) && Number(value) > 0 && Number(value) <= MAX_SAFE;

const codec = (record: Json): Exchange | undefined => {
  const binding = Exchange.decode({ types: record.types, operations: {} });
  if (binding === undefined || !binding.shapes.some((shape) => shape.name === record.root)) {
    return undefined;
  }
  return binding;
};

const envelopes = (data: Json) => {
  const exchange = Exchange.decode({ types: data.types, operations: {} });
  const { requests, answers } = data;
  if (exchange === undefined || !Array.isArray(requests) || !Array.isArray(answers)) {
    return undefined;
  }
  const declared = new Set(exchange.shapes.map((shape) => shape.name));
  const roots = [requests.map(String), answers.map(String)];
  if (!roots.flat().every((name) => declared.has(name))) return undefined;
  return { exchange, requests: roots[0], answers: roots[1] };
};

const transport = (data: Json) => {
  const exchange = Exchange.decode({ types: data.types, operations: {} });
  if (exchange === undefined || !Array.isArray(data.roots)) return undefined;
  const declared = new Set(exchange.shapes.map((shape) => shape.name));
  const roots = data.roots.map(String);
  return roots.every((name: string) => declared.has(name)) ? { exchange, roots } : undefined;
};

const surface = (surface: Json): boolean => {
  if (Object.entries(ENDPOINTS).some(([name, value]) => surface.endpoints[name] !== value)) {
    return false;
  }
  if (surface.errors.length === 0) return false;
  if (!/^[a-z-]+:$/.test(String(surface.recordTag))) return false;
  return Object.keys(surface.endpoints).every((name) =>
    ["Args", "Returns"].every((part) =>
      /^sha256:[0-9a-f]{64}$/.test(String(surface.validators[`${name}${part}`])),
    ),
  );
};

export class Declaration {
  readonly data: Json;

  constructor(data: Json) {
    this.data = data;
  }

  /** Evaluate the declaration modules (Node strips their types) and digest the served validators. */
  static async open(root: string): Promise<Declaration> {
    const base = pathToFileURL(join(root, PATH));
    const load = async (name: string, file: string): Promise<unknown> =>
      (await import(new URL(file, base).href))[name];
    const data: Json = JSON.parse(
      JSON.stringify({
        ...((await load("WIRE_DECLARATION", "./declaration.ts")) as Json),
        binding: await load("BINDING_DECLARATION", "./calls.ts"),
        push: await load("PUSH_DECLARATION", "./push.ts"),
        seal: await load("SEAL_DECLARATION", "./seal.ts"),
        limits: await load("LIMITS_DECLARATION", "./limits.ts"),
        clocks: await load("CLOCKS_DECLARATION", "./limits.ts"),
        files: await load("FILES_DECLARATION", "./files.ts"),
        digest: await load("DIGEST_DECLARATION", "./digest.ts"),
        codes: await load("EMBEDDED_ERROR_CODES", "./codes.ts"),
        refusals: await load("ADMISSION_CODES", "../lib/refusal.ts"),
        reach: await load("REACH", "./reach.ts"),
        envelope: await load("ENVELOPE_DECLARATION", "./envelopes.ts"),
        read: await load("READ_DECLARATION", "./read.ts"),
        write: await load("WRITE_DECLARATION", "./write.ts"),
      }),
    );
    if (typeof data.surface === "object" && data.surface !== null) {
      data.surface = await Declaration.served(root, data.surface);
    }
    const declaration = Declaration.decode(data);
    if (declaration === undefined) throw new Error(`${PATH}: not a valid declaration`);
    return declaration;
  }

  static decode(data: Json): Declaration | undefined {
    try {
      const requests = data.requests;
      const valid =
        surface(data.surface) &&
        bound(requests.reasonChars) &&
        requests.owner === "server" &&
        Object.keys(data.limits).length > 0 &&
        Object.entries(data.limits).every(
          ([name, value]) => /^[a-z][A-Za-z]*$/.test(name) && bound(value),
        ) &&
        [data.clocks.clientMs, data.clocks.firstMs, data.clocks.longestMs, data.clocks.silenceMs]
          .concat(Object.values(data.clocks.closes))
          .every(bound) &&
        Object.values(data.clocks.closes)
          .concat([data.clocks.clientMs, data.clocks.firstMs])
          .every((first) => Number(first) <= Number(data.clocks.longestMs)) &&
        bound(data.files.pool) &&
        Array.isArray(data.files.outbox) &&
        data.files.outbox.length > 0 &&
        data.files.outbox.every((suffix: unknown) => /^[a-z][a-z0-9-]*$/.test(String(suffix))) &&
        new Set(data.files.outbox).size === data.files.outbox.length &&
        Object.keys(data.codes).length > 0 &&
        Object.keys(data.codes).every((code) => /^EMBEDDED(_[A-Z]+)+$/.test(code)) &&
        Array.isArray(data.refusals) &&
        data.refusals.every((refusal: unknown) => /^[a-z][A-Za-z]*$/.test(String(refusal))) &&
        Object.entries(data.reach).every(
          ([name, cut]) => /^[a-z]+$/.test(name) && Array.isArray(cut) && cut.length === 2,
        ) &&
        Digests.decode(data.digest) !== undefined &&
        Exchange.decode(data.binding) !== undefined &&
        Object.keys(RECORDS).every((name) => codec(data[name]) !== undefined) &&
        envelopes(data.envelope) !== undefined &&
        transport(data.read) !== undefined &&
        transport(data.write) !== undefined;
      return valid ? new Declaration(data) : undefined;
    } catch {
      return undefined;
    }
  }

  /**
   * `surface` with each endpoint's exported validators digested in after `errors`. The wire
   * identity is a literal inside the validators and is derived from these digests, so every
   * identity in them is masked.
   */
  static async served(root: string, surface: Json): Promise<Json> {
    const names = Object.keys(surface.endpoints ?? {});
    const printed = await promisify(execFile)(
      "node",
      [
        join(import.meta.dirname, "validators.ts"),
        join(root, "packages/embedded"),
        JSON.stringify(names),
      ],
      { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 },
    );
    const exported: Record<string, string> = JSON.parse(printed.stdout);
    const validators: Record<string, string> = {};
    for (const name of Object.keys(exported).toSorted()) {
      const text = mask(canonical(JSON.parse(exported[name])));
      validators[name] = `sha256:${createHash("sha256").update(text).digest("hex")}`;
    }
    const served: Json = {};
    for (const [key, value] of Object.entries(surface)) {
      if (key !== "validators") served[key] = value;
      if (key === "errors") served.validators = validators;
    }
    return served;
  }

  /** Each declared record's types, by name. */
  get records(): Array<[string, Exchange]> {
    return Object.keys(RECORDS).map((name) => {
      const binding = codec(this.data[name]);
      if (binding === undefined) throw new Error(`${PATH}: not a valid ${name} declaration`);
      return [name, binding];
    });
  }

  /** The declared read or write transport: its types and its messages. */
  transport(name: "read" | "write") {
    const declared = transport(this.data[name]);
    if (declared === undefined) throw new Error(`${PATH}: not a valid ${name} declaration`);
    return declared;
  }

  /** The declared envelopes: their types, and those a device writes and reads. */
  get envelopes() {
    const declared = envelopes(this.data.envelope);
    if (declared === undefined) throw new Error(`${PATH}: not a valid envelope declaration`);
    return declared;
  }

  get digests(): Digests {
    const digests = Digests.decode(this.data.digest);
    if (digests === undefined) throw new Error(`${PATH}: not a valid digest declaration`);
    return digests;
  }

  get binding(): Exchange {
    const binding = Exchange.decode(this.data.binding);
    if (binding === undefined) throw new Error(`${PATH}: not a valid binding declaration`);
    return binding;
  }
}
