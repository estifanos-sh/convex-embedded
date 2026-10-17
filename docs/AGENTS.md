## Documentation content

- `docs.json` is the declarative site and navigation configuration.
- `content/**/+page.md` is the canonical documentation source.
- Keep every content page in the configured sidebar.
- Documentation framework code, generated files, search indexing, and deployment live in
  `estifanos-sh/estifanos-sh`.
- Do not add a package manifest, application code, generated output, or deployment credentials here.
- `laws/*.md` are the protocol's normative laws for contributors (indexed by `laws/README.md`):
  tracked here, never published, and outside `docs.json`'s sidebar.
