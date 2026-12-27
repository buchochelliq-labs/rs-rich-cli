### Infrastructure: a release tags only the plan that was approved (0.1.2)

- **Actions → start release** plans again after the approval and stops,
  tagging nothing, if `main` or the tags moved and the plan is no longer the
  approved one.
- **Dependabot leaves CI's Rust version alone.** The toolchain action has
  branches for versions not released yet, and Dependabot proposed one;
  `scripts/ci_rust.py --set X.Y.Z` is how it moves.
