import { httpRouter } from "convex/server";

import { components, internal } from "./_generated/api";
import { decodeBatch, decodeExecutions } from "./telemetry";
import { env, httpAction, type ActionCtx } from "./_generated/server";

const http = httpRouter();

const serveStaticFile = httpAction(async (ctx, request) => {
  const url = new URL(request.url);
  let path = url.pathname;

  if (path === "" || path === "/") {
    path = "/index.html";
  }

  let resolvedPath = path;
  let asset = await readAsset(ctx, path);
  if (!asset && !hasFileExtension(path)) {
    resolvedPath = "/index.html";
    asset = await readAsset(ctx, resolvedPath);
  }

  if (!asset) {
    return response("Not Found", 404, {
      "Content-Type": "text/plain",
    });
  }

  if (!asset.storageUrl) {
    return response("Asset not available", 500, {
      "Content-Type": "text/plain",
    });
  }

  const cacheControl = isHashedAsset(resolvedPath)
    ? "public, max-age=31536000, immutable"
    : "public, max-age=0, must-revalidate";

  const compressible = isCompressiblePath(resolvedPath);
  let served: { etag?: string; storageUrl?: string } = asset;
  let contentEncoding: string | undefined;
  if (compressible) {
    const encoding = negotiateEncoding(request.headers.get("Accept-Encoding"));
    if (encoding) {
      const variant = await readAsset(ctx, `${resolvedPath}.${ENCODING_EXTENSION[encoding]}`);
      if (variant?.storageUrl) {
        served = variant;
        contentEncoding = encoding;
      }
    }
  }

  const etag = served.etag;
  if (etag && request.headers.get("If-None-Match") === etag) {
    const notModified: Record<string, string> = {
      ETag: etag,
      "Cache-Control": cacheControl,
    };
    if (compressible) notModified.Vary = "Accept-Encoding";
    return response(null, 304, notModified);
  }

  const stored = served.storageUrl ? await fetch(served.storageUrl) : undefined;
  if (!stored?.ok || !stored.body) {
    return response("Storage error", 500, {
      "Content-Type": "text/plain",
    });
  }

  const headers: Record<string, string> = {
    "Content-Type": resolvedPath.endsWith(".wasm") ? "application/wasm" : asset.contentType,
    "Cache-Control": cacheControl,
    "X-Content-Type-Options": "nosniff",
  };
  if (etag) headers.ETag = etag;
  if (contentEncoding) headers["Content-Encoding"] = contentEncoding;
  if (compressible) headers.Vary = "Accept-Encoding";
  return response(stored.body, 200, headers);
});

const serveAttachment = httpAction(async (ctx, request) => {
  const token = new URL(request.url).searchParams.get("token");
  if (!token) {
    return response("Attachment token is required", 400, {
      "Content-Type": "text/plain",
    });
  }

  const attachment = await ctx.runQuery(internal.remote.serve, { token });
  if (!attachment) {
    return response("Attachment not found", 404, {
      "Content-Type": "text/plain",
    });
  }

  // The bytes are served by storage itself; routing them through this action would buffer the
  // whole file here before the first byte reached the browser.
  const url = await ctx.storage.getUrl(attachment.storageId);
  if (!url) {
    return response("Attachment data not found", 404, {
      "Content-Type": "text/plain",
    });
  }

  return response(null, 302, {
    "Cache-Control": "private, max-age=2592000, immutable",
    Location: url,
  });
});

const ENCODING_EXTENSION: Record<string, string> = {
  br: "br",
  gzip: "gz",
};

function negotiateEncoding(acceptEncoding: string | null): "br" | "gzip" | undefined {
  if (!acceptEncoding) return undefined;
  const accepted = acceptEncoding.toLowerCase();
  if (/(^|,)\s*br\b/.test(accepted)) return "br";
  if (/(^|,)\s*gzip\b/.test(accepted)) return "gzip";
  return undefined;
}

function isCompressiblePath(path: string): boolean {
  return /\.(?:js|mjs|css|html|json|wasm|svg|txt|map|xml|webmanifest)$/i.test(path);
}

// docs/spec/sync/status.yaml, Exported
const telemetry = httpAction(async (ctx, request) => {
  const body = decodeBatch(await request.json().catch(() => undefined));
  if (body === undefined) {
    return response("Not a telemetry batch", 400, { ...CORS, "Content-Type": "text/plain" });
  }
  await ctx.runMutation(internal.telemetry.record, body);
  return response(null, 204, CORS);
});

// A webhook log stream's deliveries (docs.convex.dev/production/integrations/log-streams), signed
// with HMAC-SHA256 under the secret the dashboard shows, which the deployment's
// `LOG_STREAM_SECRET` holds; with none set, nothing is taken.
const executions = httpAction(async (ctx, request) => {
  const env: unknown = Reflect.get(Object(Reflect.get(globalThis, "process")), "env");
  const secret: unknown = Reflect.get(Object(env), "LOG_STREAM_SECRET");
  const signature = request.headers.get("x-webhook-signature")?.replace("sha256=", "");
  const body = await request.arrayBuffer();
  if (typeof secret !== "string" || signature === undefined || !/^[0-9a-f]+$/.test(signature))
    return response("Unsigned", 401, { "Content-Type": "text/plain" });
  const key = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["verify"],
  );
  const bytes = new Uint8Array(signature.length / 2);
  for (let at = 0; at < bytes.length; at += 1)
    bytes[at] = Number.parseInt(signature.slice(2 * at, 2 * at + 2), 16);
  if (!(await crypto.subtle.verify("HMAC", key, bytes, body)))
    return response("Unsigned", 401, { "Content-Type": "text/plain" });
  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder().decode(body));
  } catch {
    parsed = undefined;
  }
  const decoded = decodeExecutions(parsed);
  if (decoded === undefined)
    return response("Not a log stream delivery", 400, { "Content-Type": "text/plain" });
  if (decoded.length > 0)
    await ctx.runMutation(internal.telemetry.executed, { executions: decoded });
  return response(null, 204, {});
});

const CORS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "POST",
  "Access-Control-Allow-Headers": "Content-Type",
};

// The domain the passkeys belong to (`auth.ts`, `RP_ID`) vouches for the apps that may use them
// and open its invite links (`/join`): the iOS apps (Swift's and React Native's) by their team and
// bundles, the Android apps by their packages and signing certificates. A domain pointed at this
// deployment serves both from here; with no app named, each file names none.
const BUNDLES = ["TrestleInc.Embedded", "dev.convex.embedded.demo"];

const association = httpAction(async () => {
  const team = env.APPLE_TEAM_ID;
  const apps = team === undefined ? [] : BUNDLES.map((bundle) => `${team}.${bundle}`);
  return json({
    webcredentials: { apps },
    applinks: { details: [{ appIDs: apps, components: [{ "/": "/join" }] }] },
  });
});

const assetlinks = httpAction(async () => {
  const fingerprints = new Map<string, string[]>();
  for (const pair of (env.ANDROID_APPS ?? "").split(",")) {
    const [name, fingerprint] = pair.split("=").map((part) => part.trim());
    if (name && fingerprint)
      fingerprints.set(name, [...(fingerprints.get(name) ?? []), fingerprint]);
  }
  return json(
    [...fingerprints].map(([name, held]) => ({
      relation: [
        "delegate_permission/common.get_login_creds",
        "delegate_permission/common.handle_all_urls",
      ],
      target: { namespace: "android_app", package_name: name, sha256_cert_fingerprints: held },
    })),
  );
});

http.route({
  path: "/.well-known/apple-app-site-association",
  method: "GET",
  handler: association,
});

http.route({ path: "/.well-known/assetlinks.json", method: "GET", handler: assetlinks });

http.route({ path: "/telemetry", method: "POST", handler: telemetry });

http.route({ path: "/telemetry/executions", method: "POST", handler: executions });

http.route({
  path: "/telemetry",
  method: "OPTIONS",
  handler: httpAction(async () => response(null, 204, CORS)),
});

http.route({
  path: "/attachment",
  method: "GET",
  handler: serveAttachment,
});

http.route({
  pathPrefix: "/",
  method: "GET",
  handler: serveStaticFile,
});

export default http;

// The app serves the component's files itself, so it can pick a precompressed variant; the SPA
// fallback stays here too.
async function readAsset(ctx: ActionCtx, path: string) {
  return await ctx.runQuery(components.staticHosting.lib.resolveAssetForHttp, {
    path,
    spaFallback: false,
  });
}

function json(body: unknown): Response {
  return response(JSON.stringify(body), 200, { "Content-Type": "application/json" });
}

function response(
  body: BodyInit | null,
  status: number,
  headers: Record<string, string>,
): Response {
  return new Response(body, { status, headers });
}

function hasFileExtension(path: string): boolean {
  return /\/[^/]+\.[^/]+$/.test(path);
}

function isHashedAsset(path: string): boolean {
  return /-[a-zA-Z0-9_-]{8,}\.[a-zA-Z0-9]+$/.test(path);
}
