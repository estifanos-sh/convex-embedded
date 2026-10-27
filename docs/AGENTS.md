## Documentation content

- `docs.json` is the declarative site and navigation configuration.
- `content/**/+page.md` is the canonical documentation source.
- Keep every content page in the configured sidebar.
- Documentation framework code, generated files, search indexing, and deployment live in
  `estifanos-sh/estifanos-sh`.
- Do not add a package manifest, application code, generated output, or deployment credentials here.
- `spec/**/*.md` is the normative specification for contributors (mapped by `spec/index.md`), and
  `engineering/*.md` the code's rules: tracked here, never published, and outside `docs.json`'s
  sidebar.
