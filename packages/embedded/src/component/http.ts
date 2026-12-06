import { httpRouter } from "convex/server";

import { internal } from "./_generated/api";
import { httpAction } from "./server";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";

export const experimental_reuseContext = true;

/** The header stock iroh-relay's `access.http` callout names the connecting endpoint's key in. */
const ENDPOINT = "X-Iroh-Endpoint-Id";

const http = httpRouter();

/** {@link Admitted}: `true` when some principal's directory lists the endpoint's key, else `false`. */
http.route({
  path: "/relay",
  method: "POST",
  handler: httpAction(async (ctx, request) => {
    const key = request.headers.get(ENDPOINT);
    const admitted = key !== null && (await ctx.runQuery(internal.directory.admits, { key }));
    return new Response(admitted ? "true" : "false", {
      status: 200,
      headers: { "Content-Type": "text/plain" },
    });
  }),
});

export default http;
