# Spec

What Convex Embedded's device (Rust, `crates/`) and deployment (TypeScript, `packages/embedded/src`)
must do, by the Convex concept an app author knows: a consequence of the Principles in the root
`AGENTS.md`, whose ids are `principles.yaml`'s, for the people and agents who change the code. Each
file is a title and its rules, each named by an id. A YAML file (`queries/`, `mutations/`, `fields/`, `sync/`,
`runtime/`, `errors/`, `search/`, `files/` and `docs/engineering` so far) opens with a comment that is its title, and each top-level
key is a rule holding its `rule` (one or two sentences), what it follows `from` (rules of the same
file by id, others as `<path>.Rule`, principles as `principles.<Name>`; `[]` for an axiom), and
optionally the product checks that exercise it (`checked`) and the outside techniques it is built on
(`source`: each `{ name, what, url }`); a rule is kept only if it is an axiom, code cites it, or it
names a consequence a reader would not derive. A Markdown file is a `#` title and `##` rules whose
headings are ids. Code cites a rule (`docs/spec/sync/pages.yaml, Held`, or a TypeScript `import
type` of it) and `vp run spec` fails a citation of a rule the file does not hold; a rule cites
another as `(fields/log.yaml, Deferred)`, which `tools/citations.ts` checks. A change that moves a
behaviour a rule states changes the rule in the same change. Users read `docs/content`, whose
`features/guarantees` page is the normative matrix. How the code is written and built (shape, size,
names) is `docs/engineering`.

| Folder                 | What an app author finds there                                                                                                  |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| [queries](queries)     | what a query, a watch and a paginated read answer online and offline                                                            |
| [mutations](mutations) | a write's run, admission, replay, settlement, revisions, nested calls, `ctx.scheduler`, `optimisticUpdate`, deletes, `commitTs` |
| [fields](fields)       | collaborative fields: kinds, the base a write diffs against, merge, conflicts, ids, disclosure and collection                   |
| [search](search)       | `withSearchIndex` on the device: ranking, consistency, cost, searched texts and their hosted search                             |
| [files](files)         | `ctx.storage` on the device: storing, reading, uploads, transfers and hosted files                                              |
| [sync](sync)           | replication: pages held, pushes, the driver, frames, status, auth, contracts, reset, reclaim and collection                     |
| [storage](storage)     | the device's store and the component's tables: layout, durability, maintenance, the outbox, closing and ending                  |
| [runtime](runtime)     | how device functions run: handlers, modules, globals, `Intl`, `ctx.meta`, limits, packs, tabs, threads, the shell               |
| [errors](errors)       | typed codes, refusals, redaction, error names and the Convex surface a device refuses                                           |
