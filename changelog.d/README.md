# Changelog fragments

A change adds its changelog entry as a file here, not as an edit to
`CHANGELOG.md`. Every pull request used to write at the same place, the
top of `## [Unreleased]`, so two open pull requests conflicted there
almost every time. Two pull requests never write the same file.

## Adding an entry

Create `changelog.d/<date>-<a-few-words>.md`, for example
`changelog.d/2026-12-22-noctiluca-diff-tints.md`. The name is lower-case
words, digits, dots and hyphens; the date keeps the entries in order. The
file holds exactly what would have gone under `## [Unreleased]`:

```markdown
### Noctiluca: a diff's added and removed lines keep their tints (0.1.2)

- **What changed, for the reader.** Why, and what proves it.
```

One or more `### ` sections; no `#` or `##` heading. To change an entry
that is still a fragment, edit its file. `CHANGELOG.md` is edited directly
only for released sections and by the release.

## Checking and collecting

```bash
python3 scripts/changelog.py check     # CI runs this
python3 scripts/changelog.py collect   # the release runs this
```

`collect` moves every fragment, in the order of their names, to the end of
`CHANGELOG.md`'s `## [Unreleased]` section and deletes the files. The
release then renames that section, as before (see `docs/BRANCHING.md`).
