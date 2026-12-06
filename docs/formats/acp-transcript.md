# ACP transcripts

A transcript records a conversation between an ACP client and an agent, for
rs-rich-acp's fake agent (`rich_acp::replay`) to play back: the agent's
messages, and what the client must send. Tests use them to drive a client
with no agent installed and no network; Cornacai's `CORNACAI_FAKE_AGENT`
and its docs tape use them to show the app. This page is the format, decided
in [#960](https://github.com/buchochelliq-labs/rs-rich-cli/issues/960) item
16. It is a promise for the life of rs-rich-acp 1.x.

The ten transcripts in `crates/rich-acp/tests/fixtures/` are golden: each
parses, and replays against the client its test drives, in every release of
1.x (`tests/replay.rs`).

## Lines

A transcript is JSON Lines: one step per line, each a JSON object with
exactly one key. Blank lines are skipped. Steps are numbered from 1, the
format line and blank lines not counted; an error names the step.

| Step | Meaning |
|---|---|
| `{"agent": {...}}` | The agent writes this message, as one line. |
| `{"client": {...}}` | The client must send a message that matches this one: every field given must be equal, recursively for objects; fields left out are not checked; arrays and scalars compare whole. It waits `ReplayOptions::step_timeout` (10 s by default, or for ever). |
| `{"raw": "..."}` | The agent writes this text as a line, as is: for messages that are not JSON. |
| `{"quiet": ms}` | The client must send nothing for `ms` milliseconds. |
| `{"close": "input"}` | The agent stops reading its input: what the client sent that it had not read is dropped, and what the client sends from then on fails to write. |
| `{"close": "output"}` | The agent closes its output, as one that exited: the client sees the connection close. |
| `{"note": "..."}` | A comment; nothing happens. |

After the last step the agent's output stays open, as a real agent's does
between turns, until the fake agent is finished or dropped.

`Transcript::var` replaces a placeholder in every string of every step, so a
recording can name the test's own directory: the fixtures use
`$WORKSPACE`.

## Versions

The first line may name the format:

```json
{"transcript": 1}
```

This crate reads format **1** (`rich_acp::replay::TRANSCRIPT_VERSION`), the
first written down: every step above is in it. A newer format is refused
before anything replays, naming both. Without the line, a transcript is
read as format 1.

## Strict reading

A transcript is a test oracle, so it is read strictly, unlike ACP messages
themselves:

- a step this version does not know is an error at `Transcript::parse`,
  naming the step and saying that a newer rs-rich-acp is needed
  (`ReplayErrorKind::UnknownStep`). Skipping it would let a test pass
  without checking what the step said;
- a step of the wrong shape (a `quiet` that is not a whole number, a
  `close` other than `"input"` or `"output"`, an object with two keys) is
  an error too (`Malformed`);
- `note` is the place for comments.

A later format may add steps; a transcript that uses one says so on its
first line.

## Recording one

`crates/rich-acp/examples/agent.rs` drives a real agent and, with
`RICH_ACP_RECORD=<file>`, writes each line that passes as a step in this
format. A recording is then trimmed by hand: notes added, the agent's
session ids and paths made stable (`$WORKSPACE`).
