# Delete

What deleting a row does to its collaborative fields.

## Detach

Deleting a row detaches its fields: no query reaches them, and a replay that writes one fails as a
`patch` of a missing document, settling `rejected`.

## Revision

A revision that can restore the row holds its values, never its fields' documents.

## Collected

The deleting mutation hands the fields to the component (`sequencer.detach`), which collects each
whole (fields/detached.md, Order); rows that name the deleted one never cascade.
