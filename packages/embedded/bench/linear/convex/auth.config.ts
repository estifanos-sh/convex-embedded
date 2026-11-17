import { convexAuthProvider } from "@convex-dev/auth/server";

import { AUDIENCE, ISSUER, JWKS } from "../../../../../demos/notes/lib/signin";

export default {
  providers: [
    { type: "customJwt", applicationID: AUDIENCE, issuer: ISSUER, jwks: JWKS, algorithm: "ES256" },
    convexAuthProvider(),
  ],
};
