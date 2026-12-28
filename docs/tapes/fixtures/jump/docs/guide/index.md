# Harbour: release from the terminal

Harbour builds a release, asks who must approve it, and publishes it. It is
a made-up project: the tape for `rich jump` searches these pages, so the
recording does not change when the real guide does.

## Install

Run `cargo install harbour`, then `harbour init` in your repository.

## A first release

1. Write the changes in `CHANGES.md`.
2. Run `harbour plan` and read what it would do.
3. Run `harbour ship`.

## Where to go next

- [Approvals](approvals.md): who must say yes, and how they are asked.
- [Keys](keys.md): every key in the review screen.
- [Troubleshooting](troubleshooting.md): when a release stops half way.
