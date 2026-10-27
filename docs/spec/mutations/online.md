# Online

A replicated mutation whose device run throws while online (`crates/kernel/src/dispatch.rs`,
`decides`).

## Deployment

Online the outcome is the deployment's: a returning run is decided by its replay, and a throwing one
commits and records nothing and sends the call itself as a hosted run, answering what the deployment
answers; its writes arrive by pages.

## Partial

Online the store is only part of what a handler reads (released, unlisted or manifest-only data), so
the device's throw is no answer.

## Barrier

The call is a barrier in the push queue, not the run queue: sent once earlier pushes settle, later
pushes sent once it is answered, while later mutations still run and resolve on the device.

## Offline

Offline, or out of reach before sending, the mutation runs on the device again and its outcome is the
answer.

## Sent

A sent call waits for its answer as a hosted mutation does; nothing else waits on it.

## Own

The device's own refusals (a bound, what a device does not run) stay the device's.

## Manifest

A run refused on a manifest-only field goes to the deployment online, and is refused offline
(fields/disclosure.md, Manifest).
