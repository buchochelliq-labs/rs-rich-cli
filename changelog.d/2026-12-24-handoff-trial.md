### Infrastructure: a trial of Verlato drafting the release handoff (0.1.2)

- **The `handoff trial` workflow** drafts a pull request's release handoff
  note with `verlato handoff`, built from a pinned commit, into the job
  summary. It says whether the note would satisfy
  `.github/release-readiness.json`. It posts no comment and its token can
  write nothing; the note is still posted as before.
