/**
 * A terminal asking to be signed in, as its address names it: `?cli=<port>&state=<nonce>`. The
 * page posts the new session to `http://127.0.0.1:<port>/callback` with `state` echoed back
 * unchanged.
 */
export type Cli = { readonly port: number; readonly state: string };

export function decodeCli(search: string): Cli | undefined {
  const params = new URLSearchParams(search);
  const port = params.get("cli");
  const state = params.get("state");
  if (port === null || state === null || !/^\d{4,5}$/.test(port)) return undefined;
  const number = Number(port);
  if (number < 1024 || number > 65535 || !/^[\w-]{43}$/.test(state)) return undefined;
  return { port: number, state };
}

/** Convex Auth's `TokenBundle`, the whole session a finish mutation minted. */
export type Bundle = {
  readonly accessToken: string;
  readonly refreshToken: string;
  readonly refreshTokenExpiresAt: number;
  readonly userId: string;
};

/**
 * The bundle a completed sign-in carries: its result types `tokens` slim, as an SSR client
 * receives them, while a client that keeps its refresh token receives the whole bundle.
 */
export function decodeBundle(tokens: object): Bundle | undefined {
  if (!("accessToken" in tokens && "refreshToken" in tokens)) return undefined;
  if (!("refreshTokenExpiresAt" in tokens && "userId" in tokens)) return undefined;
  const { accessToken, refreshToken, refreshTokenExpiresAt, userId } = tokens;
  return typeof accessToken === "string" &&
    typeof refreshToken === "string" &&
    typeof refreshTokenExpiresAt === "number" &&
    typeof userId === "string"
    ? { accessToken, refreshToken, refreshTokenExpiresAt, userId }
    : undefined;
}
