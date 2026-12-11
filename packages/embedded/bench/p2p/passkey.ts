// The bench's synced password manager: one software passkey a run user holds, in a file named
// for the user in the directory `PASSKEYS`, which every device of that user signs with as iCloud
// Keychain or Google Password Manager would hand it to a user's second phone: the Node host here,
// an iOS simulator through the bench's credential provider (`bench/passkeys/ios`), which reads and
// writes the same files. Only the passkey is shared; each device keeps its
// own device keys. It answers the WebAuthn options Convex Auth's `start` mutations return with the
// JSON its `finish` mutations take, so a device signs in through the ceremony the notes apps ship
// (`demos/notes/convex/auth.ts`). Never shipped: `bench/` alone imports it.
import { createHash, createSign, generateKeyPairSync, randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { record, text } from "../../src/lib/record.ts";

/** The directory of the run users' passkeys, a path every simulator of the host reads too. */
export const PASSKEYS = "/tmp/convex-embedded-passkeys";

/**
 * The credential the file holds once a device of its user signed up: its id, the relying party's
 * user handle and the username (both base64url and as typed), the relying party, and the P-256
 * key as a JWK. A synced passkey keeps no signature counter, so every assertion reports 0.
 */
interface Held {
  id: string;
  user: string;
  name: string;
  rpId: string;
  key: JsonWebKey;
}

/** The session a ceremony or a refresh answers. */
export interface Tokens {
  user: string;
  access: string;
  refresh: string;
}

const base64url = (bytes: Uint8Array): string => Buffer.from(bytes).toString("base64url");

/** The CBOR (RFC 8949) of the few kinds an attestation object holds. */
const cbor = (value: number | string | Uint8Array | Map<number | string, unknown>): Buffer => {
  const head = (major: number, length: number): Buffer => {
    if (length < 24) return Buffer.from([(major << 5) | length]);
    if (length < 0x100) return Buffer.from([(major << 5) | 24, length]);
    const wide = Buffer.alloc(3);
    wide[0] = (major << 5) | 25;
    wide.writeUInt16BE(length, 1);
    return wide;
  };
  if (typeof value === "number") return value >= 0 ? head(0, value) : head(1, -1 - value);
  if (typeof value === "string") {
    const bytes = Buffer.from(value, "utf8");
    return Buffer.concat([head(3, bytes.length), bytes]);
  }
  if (value instanceof Uint8Array) return Buffer.concat([head(2, value.length), value]);
  const parts = [head(5, value.size)];
  for (const [key, entry] of value) {
    parts.push(cbor(key));
    parts.push(
      cbor(
        typeof entry === "number" || typeof entry === "string" || entry instanceof Uint8Array
          ? entry
          : entry instanceof Map
            ? entry
            : new Map(),
      ),
    );
  }
  return Buffer.concat(parts);
};

/** User present, user verified, backup eligible and backed up: a synced passkey's flags. */
const SYNCED = 0x01 | 0x04 | 0x08 | 0x10;
const ATTESTED = 0x40;

export class Passkey {
  private readonly path: string;
  private readonly origin: string;

  constructor(path: string, origin: string) {
    this.path = path;
    this.origin = origin;
  }

  private get held(): Held | undefined {
    if (!existsSync(this.path)) return undefined;
    const raw = record(JSON.parse(readFileSync(this.path, "utf8")));
    const id = text(raw?.id);
    const user = text(raw?.user);
    const name = text(raw?.name);
    const rpId = text(raw?.rpId);
    const key = record(raw?.key);
    if (
      id === undefined ||
      user === undefined ||
      name === undefined ||
      rpId === undefined ||
      key === undefined
    )
      return undefined;
    return { id, user, name, rpId, key };
  }

  private client(type: string, challenge: unknown): Buffer {
    return Buffer.from(
      JSON.stringify({ type, challenge: text(challenge), origin: this.origin, crossOrigin: false }),
    );
  }

  private authData(rpId: string, flags: number, attested?: Buffer): Buffer {
    return Buffer.concat([
      createHash("sha256").update(rpId).digest(),
      Buffer.from([flags]),
      Buffer.alloc(4),
      ...(attested === undefined ? [] : [attested]),
    ]);
  }

  /** A new passkey for the `register` options, kept in the file for the user's other devices. */
  register(options: Record<string, unknown>): Record<string, Value> {
    const rpId = text(record(options.rp)?.id) ?? "";
    const user = text(record(options.user)?.id) ?? "";
    const name = text(record(options.user)?.name) ?? "";
    const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
    const jwk = publicKey.export({ format: "jwk" });
    const id = randomBytes(16);
    const cose = new Map<number, unknown>([
      [1, 2],
      [3, -7],
      [-1, 1],
      [-2, Buffer.from(jwk.x ?? "", "base64url")],
      [-3, Buffer.from(jwk.y ?? "", "base64url")],
    ]);
    const length = Buffer.alloc(2);
    length.writeUInt16BE(id.length);
    const attested = Buffer.concat([Buffer.alloc(16), length, id, cbor(cose)]);
    const authData = this.authData(rpId, SYNCED | ATTESTED, attested);
    const attestation = cbor(
      new Map<string, unknown>([
        ["fmt", "none"],
        ["attStmt", new Map()],
        ["authData", authData],
      ]),
    );
    const held: Held = {
      id: base64url(id),
      user,
      name,
      rpId,
      key: privateKey.export({ format: "jwk" }),
    };
    writeFileSync(this.path, JSON.stringify(held));
    return {
      id: held.id,
      rawId: held.id,
      type: "public-key",
      clientExtensionResults: {},
      response: {
        clientDataJSON: base64url(this.client("webauthn.create", options.challenge)),
        attestationObject: base64url(attestation),
        transports: ["internal", "hybrid"],
      },
    };
  }

  /** The held passkey's assertion for the `authenticate` options. */
  authenticate(options: Record<string, unknown>): Record<string, Value> {
    const held = this.held;
    if (held === undefined) throw new Error(`${this.path} holds no passkey to sign in with`);
    const authData = this.authData(text(options.rpId) ?? "", SYNCED);
    const clientData = this.client("webauthn.get", options.challenge);
    const signature = createSign("SHA256")
      .update(Buffer.concat([authData, createHash("sha256").update(clientData).digest()]))
      .sign({ key: held.key, format: "jwk", dsaEncoding: "der" });
    return {
      id: held.id,
      rawId: held.id,
      type: "public-key",
      clientExtensionResults: {},
      response: {
        clientDataJSON: base64url(clientData),
        authenticatorData: base64url(authData),
        signature: base64url(signature),
        userHandle: held.user,
      },
    };
  }

  /** Signs `username` in, or up when the name is new, through the deployment at `url`. */
  async signIn(url: string, username: string): Promise<Tokens> {
    const http = new ConvexHttpClient(url);
    const call = (name: string, args: Record<string, Value>) =>
      http.mutation(makeFunctionReference<"mutation">(name), args).then(record);
    const start = await call("auth:startSignInWithUsernamePasskey", { username });
    const options = record(start?.options);
    if (start?.success !== true || options === undefined)
      throw new Error(`sign-in refused: ${JSON.stringify(start?.userError)}`);
    const finished =
      start.step === "register"
        ? await call("auth:finishSignUpWithUsernamePasskey", {
            username,
            response: this.register(options),
          })
        : await call("auth:finishSignInWithUsernamePasskey", {
            response: this.authenticate(options),
          });
    const tokens = Passkey.tokens(finished?.tokens);
    if (finished?.status !== "complete" || tokens === undefined)
      throw new Error(`sign-in refused: ${JSON.stringify(finished?.userError)}`);
    return tokens;
  }

  /** The session `refresh` rotates to, or undefined when the deployment ended it. */
  static async refreshed(url: string, refresh: string): Promise<Tokens | undefined> {
    const answer = record(
      await new ConvexHttpClient(url).mutation(
        makeFunctionReference<"mutation">("auth:refreshSession"),
        {
          refreshToken: refresh,
        },
      ),
    );
    return answer?.kind === "rotated" ? Passkey.tokens(answer.tokens) : undefined;
  }

  static tokens(raw: unknown): Tokens | undefined {
    const tokens = record(raw);
    const user = text(tokens?.userId);
    const access = text(tokens?.accessToken);
    const refresh = text(tokens?.refreshToken);
    return user === undefined || access === undefined || refresh === undefined
      ? undefined
      : { user, access, refresh };
  }
}
