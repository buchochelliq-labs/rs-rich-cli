### Infrastructure: Verlato writes the release handoff note (0.1.2)

- **The `handoff` workflow** posts each pull request's release handoff note
  as one comment, updated on every push. `verlato handoff`, built from a
  pinned commit, drafts it from the pull request's commits and its state on
  GitHub, and the workflow fails if a field of
  `.github/release-readiness.json` is missing. A note posted by hand still
  counts: the readiness check takes the latest one that names the current
  head.
