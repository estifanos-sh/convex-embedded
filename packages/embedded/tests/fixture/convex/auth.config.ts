import { AUDIENCE, ISSUER, JWKS } from "../signin";

export default {
  providers: [
    { type: "customJwt", applicationID: AUDIENCE, issuer: ISSUER, jwks: JWKS, algorithm: "ES256" },
  ],
};
