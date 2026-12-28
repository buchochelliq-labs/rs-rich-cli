### Workflows: downloads checked by hash, listings by main's scripts

- **The release workflows install PyYAML by SHA-256,** and binaryen's
  archive is checked against its SHA-256 before it is unpacked, there and in
  the docs build. No workflow script has an input or a branch name written
  into its text; they come from the environment.
- **The marketplace's `check-listings` workflow (kept in
  `docs/marketplace-repo/`) runs from its `main`** and takes only a pull
  request's listings and artifacts; a new `check-scripts` tests a pull
  request's own scripts. `check_artifacts.py --mirror` writes only inside
  its directory, and `jsonschema` is installed by hash.
