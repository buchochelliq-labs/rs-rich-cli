### Infrastructure: one changelog file per change (0.1.2)

- **A change's changelog entry is a file under `changelog.d/`**, not an
  edit to `CHANGELOG.md`. Every pull request wrote at the same place, the
  top of `## [Unreleased]`, so two open pull requests conflicted there
  almost every time (three times on 2026-12-22). `scripts/changelog.py
  check` (in CI) keeps the fragments well formed, and `collect` moves them
  into `## [Unreleased]` when a release is prepared. See
  [changelog.d/README.md](changelog.d/README.md).
- **Tapes are re-recorded from the latest `main`.** AGENTS.md now says to
  merge `main` before recording, and, when both sides of a merge recorded
  the same tape, to take `main`'s files and record again.
