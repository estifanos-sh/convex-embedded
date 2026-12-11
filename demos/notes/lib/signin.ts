/**
 * A development sign-in: a fixed key pair signs a token naming whoever the caller says they are.
 * Anyone holding the repository holds the private key, so the identity it proves is a name, never
 * an account. The notes deployment no longer trusts it (`convex/auth.config.ts` accepts Convex
 * Auth's tokens alone, which the web app's passkey sign-in mints); the bench's application
 * (`packages/embedded/bench/linear/convex/auth.config.ts`) and the native apps, until their
 * passkey sign-in lands, still sign with it.
 */
export const ISSUER = "https://demo.convex-embedded.dev";
export const AUDIENCE = "convex-embedded-demo";

const PUBLIC_KEY = {
  kty: "EC",
  crv: "P-256",
  x: "_vpIBDCZHEWEqg_2zOyP0vi6y31QOfaN_P3Y0tJCZnE",
  y: "-Ae_iJ3YEMlKv99isb-otbTWd6xUnl2mvCozKlY2WZ4",
};
const PRIVATE_KEY = { ...PUBLIC_KEY, d: "0aYELDSi-YdtIPa81QlSg2QKER6Au2eHtvLYnsSweLk" };
const KEY_ID = "demo";

/** The private key's scalar, base64url, for a host whose JavaScript has no WebCrypto to sign with. */
export const SCALAR = PRIVATE_KEY.d;

/** The key set an `auth.config.ts` names, as the data URL Convex reads a JWKS from. */
export const JWKS = `data:text/plain;charset=utf-8;base64,${btoa(
  JSON.stringify({ keys: [{ ...PUBLIC_KEY, alg: "ES256", use: "sig", kid: KEY_ID }] }),
)}`;

/** How long a signed token is good for. */
const LIFETIME_SECONDS = 24 * 60 * 60;

/** One signed-in name, and the tokens that prove it. */
export class SignIn {
  readonly name: string;

  constructor(name: string) {
    this.name = name;
  }

  /** A fresh token for this name, signed on the device. */
  async token(now: number): Promise<string> {
    const signed = this.signed(now);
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
    return `${signed}.${encode(new Uint8Array(signature))}`;
  }

  /** A fresh token's header and claims, as its ES256 signature signs them. */
  signed(now: number): string {
    const issued = Math.floor(now / 1000);
    const header = { alg: "ES256", typ: "JWT", kid: KEY_ID };
    const claims = {
      iss: ISSUER,
      aud: AUDIENCE,
      sub: this.name.toLowerCase(),
      name: this.name,
      iat: issued,
      exp: issued + LIFETIME_SECONDS,
    };
    return `${encode(JSON.stringify(header))}.${encode(JSON.stringify(claims))}`;
  }
}

/** Base64url without padding, as a JWT's parts are written. */
function encode(value: string | Uint8Array): string {
  const bytes = typeof value === "string" ? new TextEncoder().encode(value) : value;
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}
