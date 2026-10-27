# Marks

A rich text's mark view and its starts, persisted view trees opened at their tops.

## Interval

The mark view is an interval tree: leaves ordered by their stretch's start rank, each weighing its
distance past the stretch before, each item carrying how far its stretches reach. A change stabs it,
descending only items that reach it, and rewrites one leaf's weight, so a keystroke costs
O(log M + stretches met) pages. A render reads it whole, placing stretches by the weights.

## Starts

The starts hold one leaf a stretch, by key then the rank of its first scalar (ranked where a descent
compares): an assignment finds its key's stretches by one descent; holding no rank, inserts and
removals move none; a cut adds one leaf a right half by one descent, each touched page rewritten once.

## Digest

The starts are a function of the mark view, so a text's root digest does not hash them.
