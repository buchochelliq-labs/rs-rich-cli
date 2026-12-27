### Infrastructure: CI names its Rust version (0.1.2)

- **CI builds, lints and publishes with Rust 1.101.0**, written out, rather
  than whatever `stable` is: a new Rust release's lints no longer fail every
  open pull request. `scripts/ci_rust.py --set X.Y.Z` upgrades it, in a pull
  request of its own. The minimum supported Rust is unchanged.
