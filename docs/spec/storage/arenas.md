# Arenas

Cleaning the file arenas, where a file's bytes lie outside the engine (files/storage.yaml, Publish).

## Seal

The active arena takes every append; once its dead bytes (held by no descriptor or open stage) weigh
what its live ones do, it is sealed and the other made active.

## Clean

Cleaning copies each live content of the sealed arena into the active one in maintenance steps (the
step's budget less the engine's work), naming a copy only where the descriptor still names its source.

## Stages

It then moves the records of every stage still appending there, so no open stage holds it back.

## Truncate

It truncates the sealed arena behind one fence (active arena, then log), since a release or copy is
durable before what it let go of.

## Bounded

So cleaning never copies more than it frees, and the arenas hold at most about twice their live bytes.

## Untimed

A release, a discard or a deduped publish calls for a look, never time.
