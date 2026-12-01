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
