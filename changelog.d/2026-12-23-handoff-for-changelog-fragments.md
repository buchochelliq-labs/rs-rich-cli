### Infrastructure: a changelog fragment asks for a release handoff (0.1.2)

- A pull request that adds a file under `changelog.d/` needs a current
  release handoff note, as one that edited `CHANGELOG.md` did before
  fragments (#1048). `.github/release-readiness.json` gains
  `releaseFilePrefixes`, read by the `release readiness` check.
