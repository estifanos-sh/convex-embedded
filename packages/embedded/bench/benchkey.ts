/**
 * The key the bench signs its application's packs with: its schema holds a sealed field
 * (`linear/convex/schema.ts`, `pay`), which the bundler builds only with `pack: { signingKey }`.
 * A bench key, published here as the notes demo's sign-in key is: nothing it signs ships.
 */
export const signingKey = `-----BEGIN PRIVATE KEY-----
MC4CAQAwBQYDK2VwBCIEILVr7fDkWSs6ExxLFDPLZM1nz4L4dV5EJNWXJKNOp4RC
-----END PRIVATE KEY-----
`;
