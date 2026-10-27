# Local

The limits a local function's run is held to.

## Unbound

A local function (`local.*`, actions included) never reaches Convex, so no Convex transaction or
function limit binds it: not on reads, writes, schedules, result size, `numItems` or run time.

## Metered

Its meter still counts: `getTransactionMetrics` answers each `remaining` as `Infinity`, `pageStatus`
weighs only the page's `maximumRowsRead` and `maximumBytesRead`, and a nested call's
`transactionLimits` binds.

## Values

A local write still meets what makes a Convex value (a document's size and fields, nesting, an
array's items, a field name's length and form), and a local query answers search results and filters
as Convex would, since local rows can flow into replicated code.
