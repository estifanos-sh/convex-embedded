/**
 * The fixture's sign-in: a fixed test key pair signs a token naming any subject, so a test signs a
 * device in and out against any deployment the fixture runs on. The private key is public, so the
 * identity it proves is a name for tests, never an account.
 */
export const ISSUER = "https://fixture.convex-embedded.dev";
export const AUDIENCE = "convex-embedded-fixture";

const PUBLIC_KEY = {
  kty: "EC",
  crv: "P-256",
  x: "u3PEvRcYWkDxFtsJUrxVBlXgvl2Rc2SJMj20AXcoelI",
  y: "zbOCfwWh7l3Mjhlwph3Gxz4nP275cZ8m0xH-IvmDXCc",
};
const PRIVATE_KEY = { ...PUBLIC_KEY, d: "TBksdHZcDP-P2-lpl2h9bTXNoCJLvkLk7WFWf0pdvVg" };
const KEY_ID = "fixture";
const LIFETIME_SECONDS = 24 * 60 * 60;

/** The key set `auth.config.ts` names, as the data URL Convex reads a JWKS from. */
export const JWKS = `data:text/plain;charset=utf-8;base64,${btoa(
  JSON.stringify({ keys: [{ ...PUBLIC_KEY, alg: "ES256", use: "sig", kid: KEY_ID }] }),
)}`;

/** One signed-in subject, and the tokens that prove it. */
export class SignIn {
  constructor(readonly subject: string) {}

  /** A token for this subject, issued at `now` (milliseconds). */
  async token(now: number): Promise<string> {
    const issued = Math.floor(now / 1000);
    const header = { alg: "ES256", typ: "JWT", kid: KEY_ID };
    const claims = {
      iss: ISSUER,
      aud: AUDIENCE,
      sub: this.subject,
      iat: issued,
      exp: issued + LIFETIME_SECONDS,
    };
    const signed = `${SignIn.encode(JSON.stringify(header))}.${SignIn.encode(JSON.stringify(claims))}`;
    const key = await crypto.subtle.importKey(
      "jwk",
      PRIVATE_KEY,
      { name: "ECDSA", namedCurve: "P-256" },
      false,
      ["sign"],
    );
    const signature = await crypto.subtle.sign(
      { name: "ECDSA", hash: "SHA-256" },
      key,
      new TextEncoder().encode(signed),
    );
    return `${signed}.${SignIn.encode(new Uint8Array(signature))}`;
  }

  /** Base64url without padding, as a JWT's parts are written. */
  private static encode(value: string | Uint8Array): string {
    const bytes = typeof value === "string" ? new TextEncoder().encode(value) : value;
    let binary = "";
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  }
}
