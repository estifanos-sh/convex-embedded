import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { AUDIENCE, ISSUER, JWKS, SignIn } from "../../../app/lib/signin";

const settings = {
  testCases: 100,
  derandomize: true,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};

/** The key set `auth.config.ts` hands the deployment, read back out of its data URL. */
function keys(): { keys: Array<JsonWebKey & { kid: string }> } {
  const encoded = JWKS.slice(JWKS.indexOf(",") + 1);
  return JSON.parse(atob(encoded));
}

function decode(part: string): unknown {
  const base64 = part.replaceAll("-", "+").replaceAll("_", "/");
  return JSON.parse(
    new TextDecoder().decode(Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))),
  );
}

/**
 * A token signed for any name verifies under the key set the deployment trusts, names the
 * deployment's issuer and audience, and lasts a day from when it was signed: what Convex checks
 * before `ctx.auth.getUserIdentity` answers the name.
 */
test("a token for any name verifies under the deployment's key set", async () => {
  const [published] = keys().keys;
  if (published === undefined) throw new Error("The key set names no key.");
  const key = await crypto.subtle.importKey(
    "jwk",
    published,
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["verify"],
  );
  await hegel.testAsync(async (tc) => {
    const name = tc.draw(gs.text({ minSize: 1, maxSize: 40 })).trim() || "x";
    const now = tc.draw(gs.integers({ minValue: 0, maxValue: 4_000_000_000_000 }));
    const token = await new SignIn(name).token(now);
    const [header, claims, signature] = token.split(".");
    if (header === undefined || claims === undefined || signature === undefined) {
      throw new Error(`A token has three parts: ${token}`);
    }
    const signed = Uint8Array.from(atob(signature.replaceAll("-", "+").replaceAll("_", "/")), (c) =>
      c.charCodeAt(0),
    );
    expect(
      await crypto.subtle.verify(
        { name: "ECDSA", hash: "SHA-256" },
        key,
        signed,
        new TextEncoder().encode(`${header}.${claims}`),
      ),
    ).toBe(true);
    expect(decode(header)).toEqual({ alg: "ES256", typ: "JWT", kid: published.kid });
    const issued = Math.floor(now / 1000);
    expect(decode(claims)).toEqual({
      iss: ISSUER,
      aud: AUDIENCE,
      sub: name.toLowerCase(),
      name,
      iat: issued,
      exp: issued + 24 * 60 * 60,
    });
  }, settings);
});
