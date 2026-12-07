const fs = require("node:fs");
const path = require("node:path");
const { parseEnv } = require("node:util");

const rootEnv = path.resolve(__dirname, "../../../.env.local");
const env = fs.existsSync(rootEnv) ? parseEnv(fs.readFileSync(rootEnv, "utf8")) : {};
const notes = process.env.NOTES_URL ?? env.NOTES_URL;
// A build installed beside another of this app (a lane's, on a shared simulator) takes its own
// identifier: `CONVEX_EMBEDDED_DEMO_SUFFIX=.name` appends to the bundle id and the package.
const suffix = process.env.CONVEX_EMBEDDED_DEMO_SUFFIX ?? "";

/**
 * `app.json` and what the repository's `.env.local` decides at build time: with `NOTES_URL`, the
 * web app's public origin, the app claims its `/join` as a universal link (iOS) and a verified
 * app link (Android), so an invite link opens here directly. The origin serves
 * `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json` naming this app.
 */
module.exports = ({ config }) => {
  const host = notes ? new URL(notes).host : undefined;
  return {
    ...config,
    ios: {
      ...config.ios,
      bundleIdentifier: `${config.ios.bundleIdentifier}${suffix}`,
      ...(host === undefined ? {} : { associatedDomains: [`applinks:${host}`] }),
    },
    android: {
      ...config.android,
      package: `${config.android.package}${suffix}`,
      ...(host === undefined
        ? {}
        : {
            intentFilters: [
              {
                action: "VIEW",
                autoVerify: true,
                data: [{ scheme: "https", host, pathPrefix: "/join" }],
                category: ["BROWSABLE", "DEFAULT"],
              },
            ],
          }),
    },
  };
};
