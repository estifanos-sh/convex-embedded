# Generated schedule regressions

The dependency-DAG suite uses the fixed seed `0x0da62026`, strict four-group
and 24-topological-order bounds, and deterministic UTF-8 enumeration. A failure
is greedily minimized by removing optional duplicate and reopen events while
retaining every primary group delivery. The failure message contains the exact
JSON needed to reproduce it.

Successful tests never write this directory. A failure only persists an artifact
when `CRDT_REGRESSION_DIR` is explicitly set; without it, the minimized JSON is
embedded in the failure message and no source path is touched. The writer uses
create-new semantics and refuses to overwrite an existing fixture.
Review the JSON, convert the semantic witness into a normal language-neutral
case or transition under `protocol/crdt/v1`, and then run the explicit
`corpus:update` command. A generated regression is not normative merely because
it was captured here.
