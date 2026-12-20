const fs = require("node:fs");
const path = require("node:path");
const { parseEnv } = require("node:util");
const {
  withDangerousMod,
  withGradleProperties,
  withPodfileProperties,
} = require("expo/config-plugins");

const rootEnv = path.resolve(__dirname, "../../../.env.local");
const env = fs.existsSync(rootEnv) ? parseEnv(fs.readFileSync(rootEnv, "utf8")) : {};
const notes = process.env.NOTES_URL ?? env.NOTES_URL;
// A build installed beside another of this app (a lane's, on a shared simulator) takes its own
// identifier: `CONVEX_EMBEDDED_DEMO_SUFFIX=.name` appends to the bundle id and the package.
const suffix = process.env.CONVEX_EMBEDDED_DEMO_SUFFIX ?? "";
// The domain the deployment's passkeys belong to (`convex/auth.ts`, `RP_ID`), which this app's
// passkey ceremonies name; `?mode=developer` (`RP_MODE`) lets a development build read a domain's
// association straight from it, as a simulator drill's local domain needs.
const rp = process.env.RP_ID ?? env.RP_ID ?? "embedded.trestle.space";
const mode = process.env.RP_MODE ?? env.RP_MODE ?? "";

/**
 * `app.json` and what the repository's `.env.local` decides at build time: with `NOTES_URL`, the
 * web app's public origin, the app claims its `/join` as a universal link (iOS) and a verified
 * app link (Android), so an invite link opens here directly. The origin serves
 * `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json` naming this app.
 */
module.exports = ({ config }) => {
  const host = notes ? new URL(notes).host : undefined;
  return withDeploymentTarget(
    withMinSdk(
      withLocalCleartext({
        ...config,
        ios: {
          ...config.ios,
          bundleIdentifier: `${config.ios.bundleIdentifier}${suffix}`,
          associatedDomains: [
            `webcredentials:${rp}${mode}`,
            ...(host === undefined ? [] : [`applinks:${host}`]),
          ],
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
      }),
    ),
  );
};

/**
 * The Android API the libraries require (`docs/content/reference/support.md`); Expo reads it from
 * `android.minSdkVersion` in `gradle.properties`.
 */
const withMinSdk = (config) =>
  withGradleProperties(config, (mod) => {
    mod.modResults = mod.modResults.filter(
      (item) => !(item.type === "property" && item.key === "android.minSdkVersion"),
    );
    mod.modResults.push({ type: "property", key: "android.minSdkVersion", value: "31" });
    return mod;
  });

/**
 * The iOS version the libraries require (`docs/content/reference/support.md`), which the native
 * module's podspec declares; Expo reads it from `ios.deploymentTarget` in `Podfile.properties.json`.
 */
const withDeploymentTarget = (config) =>
  withPodfileProperties(config, (mod) => {
    mod.modResults["ios.deploymentTarget"] = "18.0";
    return mod;
  });

/**
 * A release build dials a local backend's plain HTTP on the host, which an emulator reaches as
 * 10.0.2.2, as the Kotlin demo's network security config allows; a debug build keeps Expo's own
 * `usesCleartextTraffic`, which reaches Metro on any address.
 */
const withLocalCleartext = (config) =>
  withDangerousMod(config, [
    "android",
    (mod) => {
      const release = path.join(mod.modRequest.platformProjectRoot, "app/src/release");
      fs.mkdirSync(path.join(release, "res/xml"), { recursive: true });
      fs.writeFileSync(
        path.join(release, "res/xml/network_security_config.xml"),
        `<?xml version="1.0" encoding="utf-8"?>
<network-security-config>
    <domain-config cleartextTrafficPermitted="true">
        <domain includeSubdomains="false">127.0.0.1</domain>
        <domain includeSubdomains="false">localhost</domain>
        <domain includeSubdomains="false">10.0.2.2</domain>
    </domain-config>
</network-security-config>
`,
      );
      fs.writeFileSync(
        path.join(release, "AndroidManifest.xml"),
        `<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application android:networkSecurityConfig="@xml/network_security_config" />
</manifest>
`,
      );
      return mod;
    },
  ]);
