/**
 * The development key set the bench's application (`packages/embedded/bench/linear/convex/auth.config.ts`)
 * trusts. The notes deployment does not (`convex/auth.config.ts` accepts Convex Auth's tokens
 * alone, which every notes app's passkey sign-in mints).
 */
export const ISSUER = "https://demo.convex-embedded.dev";
export const AUDIENCE = "convex-embedded-demo";

const PUBLIC_KEY = {
  kty: "EC",
  crv: "P-256",
  x: "_vpIBDCZHEWEqg_2zOyP0vi6y31QOfaN_P3Y0tJCZnE",
  y: "-Ae_iJ3YEMlKv99isb-otbTWd6xUnl2mvCozKlY2WZ4",
};
const KEY_ID = "demo";

/** The key set an `auth.config.ts` names, as the data URL Convex reads a JWKS from. */
export const JWKS = `data:text/plain;charset=utf-8;base64,${btoa(
  JSON.stringify({ keys: [{ ...PUBLIC_KEY, alg: "ES256", use: "sig", kid: KEY_ID }] }),
)}`;
