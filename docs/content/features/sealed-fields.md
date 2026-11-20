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
`e.readers(audienceField)`.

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
sealed too.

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
  with `pack: { signingKey }`; the bundler refuses it otherwise.

A value that does not authenticate, or that no admitted member sealed, refuses the answer
`EMBEDDED_SEALED` with `data.reason` `forged`. A plaintext its validator refuses gives `shape`. A
value whose key the device does not hold loads until the deployment answers for it. Once the
deployment says no key is held for this device, the value is `EMBEDDED_PENDING`, online and
offline alike.

## What a sealed field cannot be

- **Collaborative.** `e.sealed(e.text())`, `e.sealed(e.rich())` and any `e.*` inside a sealed
  value are `EMBEDDED_DEFINITION`. A sealed field holds a plain value, merged as any plain field
  is: the head run decides. Keep a collaborative body plain beside a sealed title.
- **Indexed or searched.** An index, search index or vector index over a sealed field is
  `EMBEDDED_DEFINITION`. Order and look up rows by plain fields. An id the application needs to
  match is a random plain id the device draws.
- **Validated by the deployment.** The deployment holds only the envelope. A plain field derived
  from a sealed value is attested only by its author.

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

## What the deployment still learns

The deployment learns metadata: who wrote, to which audience, and when. It learns each value's
length only to within Padmé's bound, and padding is always on. A removed member keeps what it
already read.
