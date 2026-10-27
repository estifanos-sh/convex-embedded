# Scope

A record names each field it writes by its `fieldRef`, several under one counter.

## Delivered

A feed or snapshot answers one field: the device applies an entry only to it, checks each op's
expected ids and the field's root after each answer page, and installs a snapshot of a field whose
page does not hold.

## Root

Only a batch's last entry carries the root (one log page a batch) and a feed answers whole log pages,
so a page whose last applied entry carries none does not hold.
