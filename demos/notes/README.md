# Notes

One notes app on every platform (`web/`, `native/`, `swift/`, `android/`), syncing through one
Convex deployment (`convex/`, the repository root's `convex.json`). The root's `.env.local` names
the deployment (`VITE_CONVEX_URL`); every platform reads it.

## Signing in

Every app signs in with a passkey alone, through Convex Auth (`convex/auth.ts`): Sign in with
passkey opens the system sheet on every passkey for the domain, from any provider, and the passkey
chosen names the account. Create account asks for a username, which names the new passkey and the
person; a taken one is refused. A passkey belongs to one domain for good, its relying party, which
the deployment's environment names:

| Variable        | Unset                   | Deployed                                                         |
| --------------- | ----------------------- | ---------------------------------------------------------------- |
| `RP_ID`         | `localhost`             | `embedded.trestle.space`                                         |
| `RP_ORIGINS`    | `http://localhost:5173` | `https://embedded.trestle.space`, comma-separated with the apps' |
| `APPLE_TEAM_ID` | no iOS app named        | the team that signs `TrestleInc.Embedded`                        |
| `ANDROID_APPS`  | no Android app named    | `<package>=<SHA-256>` pairs, comma-separated                     |

`APPLE_TEAM_ID` and `ANDROID_APPS` are what `convex/http.ts` serves at `/.well-known/apple-app-site-association` and
`/.well-known/assetlinks.json`, so the passkey domain, pointed at the deployment as a custom
domain, vouches for the apps with nothing else to host. `convex run seed:run '{"name":"robel"}'`
seeds the sample workspace of a user who has signed up.

## Shared spaces are rooms

A space is the audience of its pages: `readers` is its membership table (`e.readers("space")`),
and every table of a page's content names it with `e.audience(v.id("spaces"))`. Each member's
device writes the `readers` row of a member it adds, so the space's members edit together
directly, offline too, over the local network or a relay, while the deployment still decides
every write ([Peers](../../docs/content/features/peers.md)).

A space joins by link. An owner's share sheet hands a link to the platform's share:
`keys.invite` presents `<origin>/join#<text>` and answers the invite's token, under which the app
writes its `invites` row, and that link, which Share then shows as a code to scan (Scan to join on
the other device opens it). The person who opens it signs in and opens the invite: `keys.unlock` of
the text files their join and answers the same token, by which the page reads the `invites` row,
and Join runs `spaces.join`, which checks that row and inserts their `members` and `readers` rows.
Each link adds one person; turning it off deletes its row.

On iOS and Android (`native/`) the link goes out through the platform's share sheet (AirDrop,
Messages, Nearby Share), and opening it lands on the app's join screen directly. The link is
`<NOTES_URL>/join#<text>` when the repository's `.env.local` names `NOTES_URL`, the web app's
public origin: the app claims that origin's `/join` as a universal link and a verified app link
(`native/app.config.js`), so one link opens the app where it is installed and the web app
elsewhere. The origin serves `/.well-known/apple-app-site-association` (an `applinks` entry for
`<TEAM_ID>.dev.convex.embedded.demo` on `/join`) and `/.well-known/assetlinks.json` (the package
`dev.convex.embedded.demo` and its signing certificate's SHA-256). Without `NOTES_URL` the link is
`convex-embedded-demo://join#<text>`, which only a device with Notes installed opens.

While a space's page is open with no internet, its line names the members this device is linked
to directly and those who get its edits once it is back online, from `client.peers()`: each member
by the user id the space's verified keyring log names, never the deployment's word.

On iOS (`swift/`) the flow is the same. Share link calls
`keys.invite` with `<site>/join`, where `<site>` is `VITE_CONVEX_SITE_URL` (the build writes it into
the bundle beside the deployment), and the library presents the share sheet itself; a build with
no site URL shows the button disabled. The link opens the app as a universal link
(`onOpenURL`), and the join screen runs the unlock, the read and the join in that order. A
universal link needs two things the repository can't set up for you:

- the app's entitlement `com.apple.developer.associated-domains` holding `applinks:<site host>`
  (for example `applinks:happy-animal-123.convex.site`), under a team whose App ID has Associated
  Domains turned on;
- the site serving `https://<site host>/.well-known/apple-app-site-association` as
  `application/json`, with no redirect:

  ```json
  {
    "applinks": {
      "details": [
        {
          "appIDs": ["<TEAM_ID>.TrestleInc.Embedded"],
          "components": [{ "/": "/join", "comment": "Invite links" }]
        }
      ]
    }
  }
  ```

Until both are in place, a link opens the web app in Safari, and a simulator run of the Bench
configuration opens the join screen with `-drill join:<text>`.

Only spaces made on a device (New space) are rooms. The sample spaces the deployment seeds at
first sign-in have no `readers` rows and no keyring: a keyring's every entry is signed by a member's
device, so the deployment's own seed can root none and decides none of its members
(`docs/spec/sync/keys.yaml`, Keyring, Added), and a sample space takes no invite link. To share,
make a space with New space.

## Relays

Devices with no direct path link through the relays the deployment lists in
`CONVEX_EMBEDDED_RELAYS`. The demo uses n0's four public relays:

```sh
npx convex env set CONVEX_EMBEDDED_RELAYS https://use1-1.relay.n0.iroh.link,https://usw1-1.relay.n0.iroh.link,https://euc1-1.relay.n0.iroh.link,https://aps1-1.relay.n0.iroh.link
```

A browser has no local network path, so it links only through a relay. n0's relays are for
development and demos: no SLA, rate limited, and they see connection metadata. A production app
runs its own ([Running a relay](../../docs/content/features/peers.md#running-a-relay)).

## Server time beside the client spans

Each push answer carries the deployment's own time per segment and the documents it read and
wrote, which the client records as children of its `remote.push` span (`docs/spec/sync/status.yaml`,
Hosted). What a function cannot see, Convex's retries after a write conflict and its time outside
the handler, arrives through a webhook log stream (Pro plan,
[Log streams](https://docs.convex.dev/production/integrations/log-streams)) at
`/telemetry/executions`, stored one row per function execution in `executions` with its component,
run reason, cached answer, mutation queue length, I/O bytes, index rows written and argument and
result bytes. The receiver stores a span's `function`, `read` and `written` attributes under the
log stream's names: `function.path`, `usage.database_read_documents` and
`usage.database_write_documents`. Convex logs a call one function makes into a component inside its
own transaction as no execution of its own, so a component row is a function Convex ran by itself,
such as a scheduled job:

1. Create a webhook stream, format `json`, whose URL is the deployment's
   `https://<name>.convex.site/telemetry/executions` (dashboard: Settings, Integrations; or
   `POST https://<name>.convex.cloud/api/v1/integrations` with a deploy key and
   `{"logStreamType":"webhook","url":...,"format":"json","topics":["function_execution"]}`).
2. Set its HMAC secret: `npx convex env set LOG_STREAM_SECRET <secret>`. Without it every
   delivery is refused unsigned, and a stream whose first delivery was refused stands `failed`
   until it is saved again (dashboard, or `PATCH .../api/v1/integrations/<id>` with its URL).
3. Read `npx convex run telemetry:summary '{"since":<ms>}'`: each span's and each function's
   count, p50 and p95 over the window, each function's retries, conflicts, cached answers, run
   reasons and median sizes, and each component's total server time, read through every page of `telemetry:spans` and
   `telemetry:executions`, which a caller of its own pages with `paginationOpts`.

## Trying it on two devices

1. Set `CONVEX_EMBEDDED_RELAYS` as above, then push the functions (`npx convex dev`).
2. Run the web app (`cd demos/notes/web && vp dev`), open it in two browsers (or a browser and a
   private window), and create two accounts, each with a passkey.
3. In the first, make a space with New space, open Share, and tap Share link. Open the link in
   the second browser and tap Join.
4. Open the same page in both and edit: each browser sees the other's edits as they land, before
   the deployment answers. With one name signed in on two devices, taking one offline shows a
   line on the page: "No internet. You and your other device are editing directly".

## Bench builds

The drills, the launch steps that drive an app with no hand on it, and the latency log they read
ship in no app: each app carries them only in its bench build, which is the release build plus the
drill, so what the latency benches measure is what ships. Swift builds the `Bench` configuration (`DRILL`), Kotlin the `bench` build type
(`gradle -p demos/notes/android assembleBench`, the drill in `src/bench`), and React Native a
release build with `EXPO_PUBLIC_DRILL=1`.

## Passkeys on simulators

No simulator can sign in with a passkey it did not make: the iOS 26.5 to 27.3 runtimes ship no
`com.apple.SafariFoundation.CredentialProviderExtensionHelper`, so the sheet hands a provider no
assertion request.

Same user, two iOS devices, passkey sign-in is a check on real phones, on each TestFlight build:

1. On the first iPhone, create an account and save the passkey to iCloud Keychain or 1Password.
2. On a second iPhone with the same passkey provider, tap Sign in with passkey: the sheet offers
   the synced passkey, and choosing it signs in.
3. The second iPhone asks to be unlocked; scan its code with the first. Both show the same spaces,
   and with both offline in the same room, an edit on one appears on the other.

## Invite links on Android

The Android app (`android/`) puts `<origin>/join` in the links it shares and opens such links
itself as an app link. The origin is the deployment's site (`https://<name>.convex.site`, where
`convex/http.ts` serves the web app), or `-PlinkOrigin=https://...` for another domain. Android
opens the link in the app without asking only once the domain vouches for the app: serve
`<origin>/.well-known/assetlinks.json` naming the app's package and its signing key's SHA-256
(`keytool -list -v -keystore ~/.android/debug.keystore` for the debug key the demo signs with):

```json
[
  {
    "relation": ["delegate_permission/common.handle_all_urls"],
    "target": {
      "namespace": "android_app",
      "package_name": "dev.convex.embedded.notes",
      "sha256_cert_fingerprints": ["<SHA-256 of the signing key>"]
    }
  }
]
```

A build with an `applicationIdSuffix` is another package and needs its own entry. Until the file
is served, a link opens in the browser's web app instead, and
`adb shell am start -a android.intent.action.VIEW -d '<link>' <package>` opens it in the app.
