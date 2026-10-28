# Searched

A searched text's copy, the one collaborative value the component does not hold alone, since
Convex's index reads only an application's documents.

## Copy

A text a `searchIndex` names keeps its versions (rendered text and the row's filter fields) in the
application's `embeddedSearch_<table>` (search/versions.yaml), their marks and owed settlements in the
component (`searchMarks`, `searchDuties`).

## Built

`defineEmbedded` builds over the application's schema the internal mutations `version` (writes a
version with the search indexes' filter fields, deleting the one it settles) and `retire` (deletes
versions), and the internal query `hits` (pages the versions a search ranks, read by a mutation's
search on a stale view).

## Exported

`convex/embedded.ts` exports them as `embedded:version`, `embedded:retire` and `embedded:hits`, or the
bundler refuses a schema searching a collaborative text.

## Started

The push or hosted write starting the field hands its row and field to the head (`heads.search`).

## Placed

Every placement moving the text calls `version` with it in its transaction, through the handles its
caller was handed (search/handles.yaml, Passed); the component keeps no handle.

## Declared

The app row holds no text of the field: the hosted schema declares it as any collaborative field, and
its `searchIndex` is declared on `embeddedSearch_<table>` alone (search/hosted.yaml, Versioned).

## Sequenced

No mutation's run writes text there, so a hosted search reads only placed text.

## Untouched

A record writes nothing to the app row for a collaborative field, so it reruns no query reading only
the row.
