# `provenance.json`

`rich record` writes `provenance.json` beside each tape's media: where the
recording came from, and which screenshots it wrote, so the next write
removes only the ones the tape no longer takes. This page is its format, a
promise for the life of rs-rich-record 1.x, decided in
[#956](https://github.com/buchochelliq-labs/rs-rich-cli/issues/956) item 8.
The golden files are in `crates/rich-record/tests/formats/provenance/`.

```json
{
  "schema": 1,
  "tape": "docs/tapes/s.tape",
  "tape_fnv1a64": "61f196e15bc8190b",
  "recorder": "rs-rich-record 0.1.0",
  "rich": "rich (rs-rich-cli) 0.0.0",
  "commit": "0123456789abcdef0123456789abcdef01234567",
  "screenshots": [
    "shot"
  ],
  "note": "Every frame is real output of the program under test on a PTY."
}
```

| Key | Value |
|---|---|
| `schema` | `1`. A file with no `schema` is the format before it (rs-rich-record 0.0.x), read the same way |
| `tape` | The tape's path as the caller gave it. `rich record` writes it relative to the directory it was started in (the repository) when the tape is inside it, so no home directory reaches a committed file |
| `tape_fnv1a64` | FNV-1a, 64-bit, of the tape's bytes, as 16 lowercase hex digits: a change detector, not an integrity check |
| `recorder` | `rs-rich-record` and its version |
| `rich` | The `rich` that drove the recording, as `rich --version` prints it; `null` when the caller did not say |
| `commit` | The commit the tape was recorded at; `null` when the caller did not say |
| `screenshots` | The screenshots written, in the order taken |
| `note` | A sentence for a reader of the file |

The library runs no program to fill in `rich` and `commit`: the caller
passes them (`Provenance::rich`, `Provenance::commit`). `rich record` fills
in its own version and the commit `git rev-parse HEAD` gives in its working
directory.

**Reading it back.** Only `screenshots` is read, by the next write and by
`--check`, which reports a screenshot listed there that the tape no longer
takes. Any other key, and any `schema`, is ignored; a name that is not
letters, digits, `-` and `_` (one that could leave the directory) is
dropped. The file is not trusted: it may have been edited, and a file that
is not JSON reads as listing nothing.

**Changing it.** A new key may be added in a minor release, with the same
`schema`. Removing a key, or changing what one means, is a new `schema`
number, and readers keep reading every earlier one.
