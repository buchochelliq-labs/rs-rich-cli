### rs-rich-cli: `rich plugin` and marketplace key rotations (0.1.2)

- **A key generation is remembered as soon as it verifies.** It was saved
  only once the index after it was accepted, so a revocation read from a
  marketplace whose index was not signed again yet was forgotten, and the
  revoked key was trusted again elsewhere.
- **A revoked key's serials no longer count.** The state file names the key
  that signed the last accepted index, and once that key is revoked, an
  index by the next key is accepted at any serial. State files written by
  0.1.1 are read as before.
- **`rich plugin install` shows an agent's listing before recording it:**
  its tier, publisher, permissions and launch command, on standard error.
  It still asks nothing, as nothing is downloaded or run.
