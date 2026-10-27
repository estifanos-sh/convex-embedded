# Ranking

The device keeps every `searchIndex` of a replicated or local table and answers `withSearchIndex`
with Convex's algorithm over the rows it holds, read from convex-backend
`306d92ae7c6dd52069ada3cf191f3688895a34a9` (`crates/search/src/{constants,lib,query,aggregation,convex_query}.rs`,
`searcher/searcher.rs`, `memory_index/{mod,term_table,term_list}.rs`,
`crates/database/src/query/search_query.rs`) and get-convex/tantivy
`2bb95afa29cc2ac94e303ea68ca4e16222d8e777` (`tokenizer/{simple_tokenizer,remove_long,lower_caser}.rs`,
`query/bm25.rs`, `fieldnorm/code.rs`).

## Terms

`convex_en` splits at every non-alphanumeric character (`char::is_alphanumeric`), drops a token of 32
UTF-8 bytes or more before lowercasing (`RemoveLongFilter`), and lowercases each character alone
(`Σ` → `σ` anywhere). Every row is indexed, one holding no string with no tokens.

## Query

The first 16 tokens, repeats counted, each distinct one scored once; an empty query matches nothing;
no typo tolerance. Each token matches its term, the last also every longer term it prefixes.

## Chosen

Scored terms as `TokenMatchAggregator` chooses them: every spelled term some row holds and every
filter term, then the last token's prefixed terms in byte order, up to 64; a spelled term weighs 1,
a prefix-only one 0.5.

## Match

A row holding a scored term matches when every `eq` filter holds (`undefined` names a missing
field); at most 8 filters.

## Bm25

Tantivy's `Bm25Weight` in `f32`, summed over a row's terms in byte order: `idf × 2.2 × weight × tf /
(tf + 1.2 × (0.25 + 0.75 × norm / avg))`, `idf = ln(1 + (N − df + 0.5) / (df + 0.5))`; `N` counts
every row, `avg` their tokens over `N`, `df` rows holding the term whatever the filters, `norm` the
token count rounded down to what a one-byte field norm encodes (exact to 40).

## Order

Score, then the newer row, then the greater internal id (a deployment id's sixteen bytes; an
offline-minted id below every deployment id). `order` on a search is refused.

## Candidates

Only the first 1024 rows rank (`MAX_CANDIDATE_REVISIONS`): a read from the start past the 1024th
fails `EMBEDDED_INVALID_ARGUMENT` with `SearchQueryScannedTooManyDocumentsError`'s text whether or
not more match; a page past a cursor ends at the last of them.

## Cursor

A page's cursor is its last row's (score, creation time, id); chained pages tile the answer while the
table is unchanged, a write between them moving every score's statistics.
