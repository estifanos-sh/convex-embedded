---
title: Sealed fields
description: Fields only the devices of an audience's members read, held by the deployment as envelopes it stores, orders and authorizes on without reading.
---

A field declared `e.sealed(validator, audience)` is end-to-end encrypted. The devices of its
audience's members read it. Every other party, the deployment and its operators included, holds an
envelope: AES-256-GCM-SIV over the value, padded to its Padmé length. The deployment stores and
orders those envelopes, and authorizes writes on the row's plain fields.

The audience is a row, named by an id field of the sealed field's own table. Its members are the
rows of a **membership table**: one row per member, with its principal field declared
`e.readers(audienceField)`. A member's device turns its own insert of a membership row into the
audience keyring's `Add` of that user, and a delete into its `Remove`; a row the deployment writes
by itself grants no key. Each of these, and the audience field, is a top-level field of a
`replicatedTable`. A table declared as a union of objects may seal a field in any member: each
member declares the audience field, the same required id, and a field sealed in one member is
sealed alike in every member declaring it. The membership field is a field of an object table.
Any other shape is `EMBEDDED_DEFINITION`.

```ts
// convex/schema.ts
const title = e.sealed(v.string(), "team");

export default defineEmbeddedSchema({
  teams: replicatedTable({ name: v.string() }),
  members: replicatedTable({ team: v.id("teams"), user: e.readers("team") }).index(
    "by_team_and_user",
    ["team", "user"],
  ),
  notes: replicatedTable({ team: v.id("teams"), title, body: e.text() }).index("by_team", ["team"]),
});
```

Reuse one validator in the table and in the arguments of each mutation that writes the field.
The device seals at the call, before the handler runs, so the arguments must declare the field
sealed too. A call whose audience keys the device does not hold yet commits nothing and is never
handed to the deployment, which would carry the plaintext: online it waits in memory until the
keys arrive, and offline, or once the deployment answers that this device will get none, it is
refused `EMBEDDED_UNHELD`.

```ts
// convex/notes.ts
export const save = replicated.mutation({
  args: { team: v.id("teams"), title },
  handler: async (ctx, { team, title }) => {
    const user = (await ctx.auth.getUserIdentity())?.tokenIdentifier;
    const member = await ctx.db
      .query("members")
      .withIndex("by_team_and_user", (q) => q.eq("team", team).eq("user", user ?? ""))
      .unique();
    if (member === null) throw new ConvexError("not a member of this team");
    return await ctx.db.insert("notes", { team, title, body: "" });
  },
});
```

## What each side sees

- **The application** passes plaintext at the call and reads plaintext in every answer, from
  `useMutation` and `useQuery` alike, whether the deployment's copy answers online or the store
  answers offline.
- **A replicated handler**, on the device and on the deployment, sees `Sealed<T>`: the envelope's
  bytes, opaque. It may store the value, copy it into a sealed field of the same audience, or
  return it. TypeScript refuses any read of its content, so the deployment's run of a write
  decides as the device's did.
- **A plain Convex caller** cannot seal. That covers an HTTP client, `npx convex run`, the
  dashboard and a hosted function. Convex registers each sealed argument as `v.any()`, so its own
  validation never prints a value. The deployment refuses anything at that argument that is not an
  envelope (`EMBEDDED_INVALID_ARGUMENT`), without quoting it. Call a sealed mutation from an
  Embedded client.
- **`local` functions** see plaintext. That is why a schema with a sealed field must be built
  with `pack: { signingKey }` ([Shipping updates](../guide/updates.md#signing-the-pack)); the bundler
  refuses it otherwise.
- **The client's trace**, its OpenTelemetry spans and the devtools never record a sealed argument,
  any argument of an action while the schema seals a field, or an `_embedded/keys` call's
  arguments or answer: each is recorded as the text `sealed`.
- **A [peer](./peers.md)** receives the envelope its author's store holds and opens it only
  under the keys it holds, as it opens the deployment's copy.

A value whose envelope is not one, or names no generation of its keyring, refuses the answer
`EMBEDDED_SEALED` with `data.reason` `forged`. A plaintext its validator refuses gives `shape`. A
value of a suite this version does not read, as one a later version sealed, gives `unsuited`, and a
write stopped at a keyring entry of such a suite is refused with it too, writing nothing. A value
whose key the device does not hold, or that no sender record it holds opens, loads until the
deployment answers for it, since its writer's record may still be on its way. Once the deployment
says no key is held for this device, the value is `EMBEDDED_UNHELD`, online and offline alike.

## What a sealed field cannot be

- **Collaborative.** `e.sealed(e.text())`, `e.sealed(e.rich())` and any `e.*` inside a sealed
  value are `EMBEDDED_DEFINITION`. A sealed field holds a plain value, merged as any plain field
  is: the head run decides. Keep a collaborative body plain beside a sealed title.
- **Indexed or searched.** An index, search index or vector index over a sealed field is
  `EMBEDDED_DEFINITION`. Order and look up rows by plain fields. An id the application needs to
  match is a random plain id the device draws.
- **Validated by the deployment.** The deployment holds only the envelope. A plain field derived
  from a sealed value is attested only by its author.

## Sealed files

`e.sealed(v.id("_storage"), audience)` seals a file. The field holds the file's id in plain, so
`getUrl`, `delete` and a page's disclosure work as they do for any file. The bytes the id names
are sealed instead, in 64 KiB chunks:

```ts
// convex/schema.ts
const attachment = e.sealed(v.id("_storage"), "team");

export default defineEmbeddedSchema({
  // ...teams and members as above
  documents: replicatedTable({ team: v.id("teams"), file: attachment }),
});

// convex/documents.ts
export const attach = replicated.mutation({
  args: { team: v.id("teams"), file: attachment },
  handler: async (ctx, { team, file }) => await ctx.db.insert("documents", { team, file }),
});
```

Post the file to a local upload URL, then call the mutation with its id. The call seals the file
to the team's members before its handler runs, and only then does the file upload. Where the
schema has a sealed file field, a file posted to an upload URL uploads nothing until a call names
it, so no byte leaves the device before a call decides.

- **The deployment** stores the envelope as `application/octet-stream`: 22 bytes of header, 16
  bytes per 64 KiB chunk (the last chunk is padded to 64 KiB), and a padded record of the file's
  size and content type.
- **`ctx.storage.getUrl`** on a member's device serves the opened bytes under the file's own
  content type, once the file has landed; until then the query loads. A device that holds no key
  for the file is refused `EMBEDDED_UNHELD`.
- **`ctx.storage.get`, `getMetadata` and `ctx.db.system.get`** answer the envelope's size and
  digest, on the device as on the deployment.

A file named first in a plain argument, or in a sealed argument of another audience or field, is
refused `EMBEDDED_INVALID_ARGUMENT` when it is named next in a sealed one. A file a `local`
action stores with `ctx.storage.store` stays plain.

## Sealers

A sealer is an account that seals into an audience and reads none of it, such as a kiosk that
files reports into a team. Its table declares the principal field `e.sealers(audienceField)`:

```ts
sealers: replicatedTable({ team: v.id("teams"), kiosk: e.sealers("team") }).index("by_team", [
  "team",
]),
```

A member's device adds a sealer only once its own account has pinned the sealer's fingerprint
(below), and the sealer's device seals only while its account has pinned the member that added it.
Each value a sealer seals is sealed under a key of its own, so its device opens none of the
audience's values, its own included. Deleting the sealers row removes it, and the audience moves to
a fresh generation before the next seal.

## Sealing a row's identity with its value

The envelope binds its audience's keyring, its table and its field. It does not bind its row. A
value is sealed at the call, before its handler runs, when an insert's row has no id yet. Other
members also never learn the id the writer's device minted for it. So a deployment can move a
sealed value between rows of one table and field: it could swap two members' salaries, for
example.

When a row's identity matters, seal it with the value, and check it where you read it:

```ts
// convex/schema.ts
const pay = e.sealed(v.object({ owner: v.id("users"), salary: v.number() }), "team");

export default defineEmbeddedSchema({
  // ...teams and members as above
  salaries: replicatedTable({ team: v.id("teams"), owner: v.id("users"), pay }),
});

// In the app, reading the rows a query answered:
const moved = salaries.filter((row) => row.pay.owner !== row.owner);
```

Seal `{ owner, salary }`, not `salary`. A value moved to another row then names the wrong owner,
which application code can detect. The same holds for any plain field a sealed value relies on:
put it inside the sealed value too, and compare the two.

## Your device's keys

A device reads sealed values only once it holds its account's keys. The first device a user signs
in on creates the account's keys itself, with a recovery code. Every later device of that user
starts `locked`, and reads and seals nothing until a device that is already unlocked admits it:
the user types the unlocked device's link code (or scans it as a QR code) on the new one. The
bundler generates
`convex/_embedded/keys.ts` beside `_embedded/keyrings.ts`: two queries and two mutations the device
answers itself. Call them like any other function. Swift, Kotlin and React Native call them by
name (`_embedded/keys:state`).

A locked device adds no member either: a mutation whose run on it inserts a membership row, or
moves one, is refused `EMBEDDED_UNHELD`. Where your app writes one unprompted, such as seating the
signed-in user as a space opens, call it only once `keys.state` answers `kind: "unlocked"`.

```ts
import { useMutation, useQuery } from "convex/react";
import * as keys from "../convex/_embedded/keys";

const state = useQuery(keys.state);
const devices = useQuery(keys.devices);
const unlock = useMutation(keys.unlock);
const remove = useMutation(keys.remove);
```

- **`keys.state`** is `undefined` while it loads. Then it is `{ kind, link, recovery, fingerprint,
  unverified }`. The `kind` is `"unlocked"` once this device holds the keys, and `"locked"` when
  the account exists but has not admitted this device. An unlocked device shows `link`, the code
  that adds another device, and `recovery`, the code that starts the account over. The device that
  minted the recovery code shows it until it is typed back. `fingerprint` names the account.
  `unverified` lists the users this device owes an add to under no pin that fits their audience,
  each `{ user, kind }`: `"changed"` when their audience already holds another key of theirs, as
  after they start their account over, and `"unpinned"` when this device has not pinned their key
  yet. Show the two differently: a changed key deserves a closer look than a new one.
- **`keys.devices`** lists the account's devices: `{ device, name, current }`, `device` its key
  in hex and `name` the label the device gave itself.
- **`keys.unlock({ value })`** takes any of these texts, and the text decides what it does:
  - A link code, on a locked device, adds this device.
  - A recovery code, on a locked device, starts the account over on this device alone and shows a
    fresh recovery code.
  - The shown recovery code, typed back, confirms it has been written down, and `recovery` becomes
    `null`.
  - Another user's fingerprint, read from their device, pins their account.
  - An invite's text, read from its link's fragment, files this account's join of the audience it
    names; the call resolves once the deployment keeps the join.

  Anything else is refused `EMBEDDED_INVALID_ARGUMENT`, and the message never quotes the value.
  The call resolves once its act ends, the deployment having ordered it; offline it is refused
  `EMBEDDED_UNHELD`, and in an application whose schema seals no field, `EMBEDDED_DEFINITION`.

- **`keys.remove({ device })`** removes a device. Removing the current device empties both of its
  slots. The device is then locked under a fresh key.
- **`keys.invite({ audience, url })`** mints an invite to the audience row `audience` and answers
  `{ token, link }` once the deployment orders it. The platform's share carries the link
  `<url>#<text>` and opens as the call starts, within the tap that made it, before the deployment
  answers; `url` is the application's absolute URL that takes a join, with no fragment of its own.
  `link` is that same link, for the application to show as a QR code on the device's own screen;
  it is a secret, as a code is, so never send it to your server. A join of a link opened before its
  invite is ordered waits for it.

A code is 26 letters and digits in four groups (`H2K9QWX-...`). A fingerprint is 40 digits in eight
groups of five. A QR code carries the same text. Neither a code nor a fingerprint ever reaches
the deployment.

**Never log `keys.state`.** It holds the link and recovery codes, and either one opens the account
on a new device.

**Trusting other users.** Every audience is verified. A device adds a user only under an account
root it pins under a pin that fits the audience: its own act (its own account, a fingerprint typed
into `keys.unlock`, or the `Invited` of an invite its account minted), or through a member of the
audience that added the user. Any other user is a pending add, listed in `keys.state.unverified`,
until such a pin appears; the application offers an invite for it. `keys.invite({ audience, url })`
mints an invite to an audience row and answers `{ token, link }`; the application keeps the token
in a sealed field or a table naming no audience. The link `<url>#<text>` goes to the platform's
share and is answered for the screen's own QR code, its text in the fragment no server receives. The joiner's `keys.unlock` of that text pins the inviter for
that audience alone and files the join; once the application's own join mutation inserts the
joiner's membership row, the joiner's device completes the join itself.

An `e.audience(v.id(table))` field names a table's audience without sealing anything.

Everyone in a room sees every row of it on their devices: a table that names an audience shares
every row and field with every member's devices directly ([Rooms](./peers.md#rooms)), so put
private data in a different room or table.

## What the deployment still learns

The deployment learns metadata: who wrote, to which audience, and when. It learns each value's
length only to within Padmé's bound, and padding is always on. A removed member keeps what it
already read.
