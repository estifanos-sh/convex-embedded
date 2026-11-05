# Versions

A field's order and view pages, written once and never changed.

## Pages

Each version of an order or view node (`orderPages`, `viewPages`) is a row at
`(field, space, position, from)`, its parent naming its children's exact keys, so a reader follows
keys from a root and reads no range a batch writes.

## View

A text's value is its head's view, whose tree holds the visible content with its digest: a placement
splices the leaves it changes and rehashes their path, and nothing holds the value in another
form.
