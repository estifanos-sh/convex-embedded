# Signing

A pack's manifest may carry the developer's Ed25519 signature, verified under the public half the
application's own code carries.

## Signed

A build given a key (`pack: { signingKey }`, a PKCS #8 PEM from an environment variable in CI, alike
on every bundler adapter and `Bundle.compile`) appends the public half and its signature of every
preceding byte; a build without one writes a manifest marked unsigned.

## Trusted

The trusted key is the public half the build writes into the application's code (`pack.key` in the
browser and React Native registry, `packKey` in the Node and Bun contract), never one read from or
fetched with a pack, handed to the core as `CoreInput::Install`'s `key`.

## Verify

The core verifies the manifest under it at every open of the pack, before the store is set up for its
schema or any of its bytes runs.

## Refused

No signature, another key's, or any byte changed since signing is refused `EMBEDDED_DEFINITION`: the
install answers it, no handler is installed, and every call answers that the pack is not installed.

## Served

A pack a development server serves is verified before any section is fetched, its manifest streamed
first and renamed into place last.

## Unsigned

An application built without a key hands none, and its device installs its pack unverified, trusting
the platform's delivery (code signature, signed APK or bundle, page origin).

## Native

The Swift and Gradle plugins take the key as a file path (`CONVEX_EMBEDDED_SIGNING_KEY_FILE`, the Gradle
extension's `signingKeyFile`), never the PEM, which a build tool may write to disk with its environment and write its public half as `<name>.key` beside the bundled pack, which the Swift and
Kotlin hosts hand the core; a build without a key writes none.

## Build

No host has an option for any of this: changing the key takes a new build.

## Seed

The packer reads the key's seed from a named file, never an argument, which the bundler deletes when
the packer ends.

## Cost

Verifying costs one encoding of the manifest (one allocation) and one Ed25519 verification, twice an
install.
