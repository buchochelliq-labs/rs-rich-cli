### Infrastructure: a release starts from the Actions tab (0.1.2)

- **The `start release` workflow** plans a release and, once a reviewer of
  the `release` environment approves the plan, tags it and waits for
  `release.yml` to publish it. `release.py tag` on a maintainer's machine
  still works.
