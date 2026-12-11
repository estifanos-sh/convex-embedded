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

## Regions

The core's memory lives in regions: spans of 64 KiB on a 64 KiB boundary it maps itself (`mmap`
natively, the module's own allocator in the browser), each lending blocks of one size class while
one is lent, a block past the largest class a mapping of its own, a whole number of spans, mapped
for it and unmapped as it is freed. No other allocator's block ever lies in a region's span, so a
block's span says which allocator lent it. A span nothing is lent from waits on its region's empty
list until an allocation of any class takes it or a release returns it, so a release touches only
the spans it returns. A block resized to a smaller class, or to fewer spans, moves to a smaller
block. QuickJS allocates from its engine's region alone, and the engine drops its region after its
runtime, which unmaps every span the region maps, lent or not. Each of the core's turns allocates
from the turn's region, which hands every span nothing is lent from back to the system as the turn
ends; a block that outlives its turn keeps its span until it is freed, so no turn's end frees a
live block. A class lends first from its spans that kept a block past its region's last release,
and from a span made the class's since only once those are full, so the blocks a later turn keeps
fill the spans earlier turns kept rather than pin spans of their own (older blocks first, as
address-ordered first fit keeps fragmentation low: Johnstone and Wilson, "The Memory Fragmentation
Problem: Solved?", ISMM 1998). A region's lock is held for list updates alone, never over a system call, and a
waiter sleeps on the platform's lock (the unfair lock on Darwin, a futex on Linux and Android).
Everything else the host's allocator lends. The iOS and Android libraries, the Node addon and the
browser module install the regions as their global allocator.

## Returned

Every byte the native core allocates has an owner whose end frees it, and free pages go back to
the system on the core's events alone, never on a timer or a threshold: the end of each turn (the
turn's region), the end of a maintenance pass (a unit that owed another followed by one that owes
none), the store's close, the core's drop (after every other part of it), and a suspension, which
first drops the engine's cached blocks. On those last four the engine's region returns its empty
spans (and the engine's drop all of them) and the host allocator its free pages: `malloc_trim` on glibc, `mallopt(M_PURGE)` on bionic,
`malloc_zone_pressure_relief` on Darwin. The browser module's linear memory cannot shrink: a span
it frees is the module allocator's to lend again.

## Spans

A span's 64-byte header at its start holds its length (a whole number of spans), its class (or
large), the offset of its first slot never lent, its free list and live count, the one list it is
on (room, fresh, empty, full or large) and the region's release count when it was made its
class's: a span with room made its class's since the last release is fresh, and a class lends from
room before fresh. A large block is its mapping's, at an offset past its header.

## Locked

A span's list links, free list, live count, list, epoch and a class span's bump are read and written
only while its region's lock is held, or while the span is on no list (fresh from the system, or
taken whole by a release). Its region, class, length and a large span's bump are written before a
block of it is lent and not again until none is, and are read only through a lent block, as places,
so no reference to a header the lock holder writes is made. The lock is the platform's unfair lock
on Darwin, a futex word (free, held, held with a waiter) on Linux and Android, and a yield on the
browser module's one thread.

## Marked

One address map marks every span any region maps, a bit a span: a top level by the address's
bits 32 to 48 and leaves of 2^16 bits made at their first span and never returned. A span is marked
only once it holds a whole mapping of spans from its start (`mmap`'s pages are the region's alone,
and wasm's `memalign` gives back only the excess around the aligned multiple it lends), and its
mark is cleared before the system can lend its pages again; mapping fails unless the mark is
recorded, and a span is unmapped only once nothing in it is lent. So a block lies in a marked span
exactly when a region lent it, and the global allocator (`Regions`) frees and resizes each block
by the allocator that lent it, a region's block through its span's region, which outlives it.
