# Cipher

How the store's bytes are sealed at rest: one cipher under every keyspace, at the engine's units.

## Key

A store opens under a 32-byte key, its host's input to the open; there is no option, mode or
parameter of the application's that names it or turns it off. The key lives in the host's secret
slot beside the store's device keys, by the same mechanism and rules (sync/keys.yaml, Slot), named
by a digest of its kind, `store`, and the store's file name, which no device's slot, of kind
`device`, shares, and which a store moved to another directory keeps: the host reads it before
the open reads any byte of the store, and a slot that reads empty is filled, durably, with 32 bytes
drawn from the platform's random source before the store opens, so no commit is written under a key
no slot holds. A slot whose store is gone is reused; a store whose slot the platform reports absent
opens under a new key and is foreign (Foreign), and so does one whose slot is sealed under a
wrapping key the host no longer holds (its files copied to another device, a browser's IndexedDB
cleared with its OPFS kept), which no key the host holds opens: that key is lost as a wiped
device's is, so its slot is filled again and the store is emptied once, as a store another key
sealed is, never refused at every open. A slot is never taken as absent for any other answer
(sync/keys.yaml, Slot): a read the platform fails (a Keychain the device has not unlocked since it
started, a Keystore not yet usable, an IndexedDB, OPFS or file error), or one that finds a slot
neither absent nor whole, refuses the open `EMBEDDED_STORAGE` before it reads a byte, refilling and
emptying nothing, as a read the engine fails does (storage/end.md, Failed), so the store's files
stay as they were and the next open, once the slot reads, reads every row. A reset deletes the
store's files and then its slots (sync/keys.yaml, Slot), so the next open fills a fresh key, the
exit from a slot no read will ever take whole; a delete the platform refuses leaves the slots.

## Units

Every unit the engine and the arenas lay down is one AES-256-GCM message (NIST SP 800-38D) under the
store's key: a log frame, a segment block, a segment's table, a manifest slot, an arena record. Its
16-byte tag is the unit's one integrity check, in place of the checksum it replaces; a unit is
sealed and opened in place, in the buffer it is written from or read into, so sealing copies no
unit and allocates nothing a unit. The outbox's headers and frames are sealed under the same key in
its own frozen layout (Outbox).

## Nonce

A nonce is twelve bytes, made one of two ways, and no two units ever seal under one.

**Counted.** The open's salt, twelve bytes of the core's entropy drawn for that open alone, with
the count of messages the open drew added into its last eight bytes. A manifest slot and an arena
record store theirs before their ciphertext. Both are rewritten in place: a slot at every second
publish, and an arena offset once a torn append's dead bytes or a truncated arena are written over.
A counted nonce is new at every write, so a rewrite never repeats one. It costs 12 bytes a publish,
and 12 bytes a 1 MiB chunk. The outbox's cipher of the open counts its own from 2^63, its id, each
header copy and each frame one draw (storage/outbox.md, Frame), so its range [2^63, 2^63 + n) and
the engine's [0, m) stay apart while either count stays below 2^63.

**Salted.** A salt, drawn from the open's next count as the block cipher over that counted nonce
with block counter 0, with the unit's position added into its last eight bytes. GCM takes counters
from 1 under every nonce, so no salt is a keystream or tag-mask block. A salt is a pseudorandom
96-bit value, and the open's random salt keeps the salts of different opens apart.

- A log frame is sealed at its sequence under its log's salt. The frame that first seals under a
  salt carries it in its header (the synced mark's top bit set); every later frame derives its
  nonce, and stores none.
- A segment block is sealed at its number, and a segment's table at 2^64 − 1, past every block,
  under the segment's salt, which its footer stores in place of the table's nonce.

Each salt seals each position at most once:

- A segment's salt is drawn when its builder opens and truncates the file, and no other builder
  seals under it. A builder writes each block number once. A failed write is retried with the same
  ciphertext, and a retried fold or merge opens a new builder.
- A log's salt lives from its first frame until the log is recycled, emptied or reopened, or a
  write is withdrawn. Within that run, each frame takes the next sequence. Each of those events
  is the only way a sequence is written again, and each one ends the run, so the next frame draws
  and carries a fresh salt:
  - a recycled log's first frame, at offset 0, carries one;
  - a torn tail is cut by the next open, which seals nothing under any earlier open's salt;
  - a withdrawn write is cut, and the next frame draws again.
- A salt is kept only once the frame carrying it is written. A crash between drawing a salt and
  writing it leaves a salt that no frame on disk names, or a torn frame the next open cuts.
  Nothing seals under that salt again, since no later open draws it.

So a nonce repeats only where two salts, or a salt and an open's salt, land within the positions
the other reaches. N salted runs and opens whose units number T in all repeat a nonce with odds
about N·T·2^-96. That is the bound of counted nonces alone, below random 96-bit nonces' T²·2^-97
(NIST SP 800-38D, 8.3) for any T above N.

## Data

A unit's additional data is its kind, the store's 16-byte id and where it lies: a frame's header (its
length, sequence, the sync it records and the salt it carries, if any), a block's segment, offset and header, a table's
segment and offset, an arena record's arena and offset, a manifest slot's slot and length. No unit
reads in another's place, at another offset, in another segment or in another store sealed under the
same key.

Where a unit lies is all it binds, not when it was written: an older copy of a unit put back in its
own place (a manifest slot, a log frame that carries its salt at its sequence, a segment's file
under its id, an arena record at its offset) opens, as an older copy of the whole store does. The
cipher keeps a store's bytes secret and in place, not fresh; whoever can write the files can make
it end (Tamper) or stand on an earlier state, never read it.

## Store

A store's id is sixteen bytes of the entropy of the open that created it, held in its manifest. Every
store publishes its first manifest as it is created, before any log frame, so a manifest is always
there to refuse a foreign key (Foreign).

## Foreign

A manifest slot that holds bytes, none of which open under the store's key, is a store another key or
another layout wrote, refused as a store of another layout is (errors/codes.yaml, Store:
`EMBEDDED_STORE_ENDED`, its outbox, sealed under the lost key, read as holding no file:
storage/outbox.md, Key; storage/layout.md, Emptied), not `EMBEDDED_STORAGE`, which a
retry may clear, nor `EMBEDDED_STORE_INCOMPATIBLE`, an outbox that does not read: the store is
emptied and opens empty, nothing of it read. A store whose key is lost is that store: its data and
its unsent writes are lost by design, as a wiped device's are.

## Tamper

A unit whose tag does not hold, anywhere after the manifest, is refused as a failed checksum is
(storage/end.md, Corrupt; Torn for a log frame): never read as data, never a panic, and the bytes it
covers are left as the file gave them.

## Outbox

The outbox keeps a format frozen for good, and its format 8 is sealed under the store's slot key
(storage/outbox.md, Key): each header copy and each frame one AES-256-GCM message, its nonce counted
from 2^63 by a cipher of the open beside the engine's, so no outbox nonce meets one the engine
draws (storage/outbox.md, Frame).
