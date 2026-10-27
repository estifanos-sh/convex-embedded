# Transfer

How a host moves a file's bytes into and out of the store.

## Lent

The core lends a host a transfer, as for a POST or a download: `stage` opens one to append to, `open`
one to read a digest's bytes (none when absent); chunks move by `transfer.append` and
`transfer.chunk` in the size it answers.

## Ends

`write` publishes the stage and ends the transfer, dropping the stage if refused; `release` ends one,
dropping an unwritten stage. A transfer outlives the replication client of its lending.

## Dropped

A stage is also dropped when its lending exclusive call ends or the store moves partition, so a dead
host leaks none and no stage publishes into another partition.
