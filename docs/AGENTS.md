## Documentation content

- `docs.json` is the declarative site and navigation configuration.
- `content/**.md` is the canonical documentation source.
- Keep every content page in the configured sidebar.
- Documentation framework code, generated files, search indexing, and deployment live in
  `estifanos-sh/estifanos-sh`.
- Do not add a package manifest, application code, generated output, or deployment credentials here.
- `spec/**` is the normative specification for contributors (mapped by `spec/index.md`). The docs
  engine publishes it under `/spec/` from `docs.json`'s `specification` (each rule beside the
  `lean/` declarations that cite it or that it names), and adds its sidebar group itself.
- `engineering/*.yaml` is the code's rules: tracked here, never published.
