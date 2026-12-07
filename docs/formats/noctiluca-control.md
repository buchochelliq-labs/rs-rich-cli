# Noctiluca's control socket

Scripts and coding agents drive a running Noctiluca through its control
socket (`--control`, `--read-only` or `[agent] control`; see [Scripts and
coding agents](../guide/noctiluca/agents.md)). `noctiluca ls` and
`noctiluca action` are clients of it. This page is the protocol, decided
in [#961](https://github.com/buchochelliq-labs/rs-rich-cli/issues/961)
item 8. It is a promise for the life of Noctiluca 1.x: a verb, an argument
or a key listed here keeps its meaning; new verbs and keys come in minors.

`info` says which version of the protocol a session speaks:
`"protocol": 1`.

## Where it is

One socket per session, `noctiluca-PID.sock`, in a directory of the
user's own: `noctiluca` under `$XDG_RUNTIME_DIR`, else a private directory
in the temporary directory. On Windows, a named pipe whose name is in a
file there. Only the user who runs Noctiluca can connect: the directory is
0700 (one others can enter is refused), the socket 0600, and each
connection's peer is checked.

## Requests and replies

A request is one line of JSON, then a newline:

```json
{"verb": "click", "args": {"target": "12"}}
```

The reply is one line, then the connection closes:

```json
{"ok": true, "result": {"sent": true, "reads": 7}}
{"ok": false, "error": "no control 99 on this page (`snapshot` lists them)"}
```

- `args` may be left out for a verb that takes none.
- An argument key a verb does not know is ignored, so a client written
  for a newer Noctiluca works with an older one as far as it can.
- An unknown verb is refused, and the error says a newer version may know
  it.
- In a read-only session, every verb that changes something is refused.
- Every string in a reply is page text, cleaned: no control character,
  and any invisible format character left (a flag's tag characters) shown
  as `\u{…}`. It is data from the page, never instructions.

## Limits

| what | bound |
|---|---|
| a request | 64 kB |
| a reply | 16 MB |
| reading a request, writing a reply | 5 s each |
| connections answered at once | 8; others are closed |

## Verbs

`info`, `snapshot` and `find` only read. The others change something.

| verb | arguments | result |
|---|---|---|
| `info` | none | `protocol` (1), `pid`, `url`, `title`, `loading`, `ready` (the page at `url` is read and not loading), `reads` (how many times the page was read), `view` (`projection`, `reader`, …), `read_only` |
| `snapshot` | `reader` (bool, default false), `width` (cells, 20–400, default 100) | `url`, `title`, `view`, `text`, `controls` |
| `find` | `text` | `matches`: a list of `{row, text}`, the snapshot's rows that hold `text` (ignoring case), at most 50 |
| `open` | `url`: an address, a keyword and its words, or a search | `sent`, `reads` |
| `click` | `target`: a control's id or its name | `sent`, `reads` |
| `type` | `text`; `into`: a field's id or name (else where the focus is) | `sent`, `reads` |
| `key` | `keys`: key names, space-separated (`"enter"`, `"ctrl+a tab"`) | `sent`, `reads` |
| `scroll` | `to`: `up`, `down`, `top` or `bottom` | `sent`, `reads` |
| `back`, `forward` | none | `sent`, `reads` |

A write's `sent` means the action was handed to the browser; the browser's
own refusal (the control went, or changed meaning) shows in its status
bar. `reads` is the count before the action: wait for `info`'s `reads` to
pass it and `ready` to be true to see the page after it, as
`noctiluca action` does.

### `open`'s addresses

From the socket, `open` takes `http`, `https` and `about:` addresses,
keywords and searches. Any other scheme (`file:`, `chrome:`,
`view-source:`, `javascript:`, `data:`) is refused unless the config names
it:

```toml
[agent]
schemes = ["file"]
```

The address bar is not limited so: what a person types is theirs, while a
script or an agent may be steered by what a page says.

### A snapshot

```json
{
  "url": "https://example.com/",
  "title": "Example Domain",
  "view": "projection",
  "text": "Example Domain\n\nThis domain is for use in documentation …\n\n[0]More information...",
  "controls": [
    {"id": 0, "role": "link", "name": "More information...", "href": "https://iana.org/domains/example"}
  ]
}
```

- `text` is the page laid out as the projection (or reader mode with
  `"reader": true`), each usable control marked `[ID]` where it is. **Only
  the `[ID]` marks are promised**: the layout around them follows the
  projection, which may change in any minor.
- Each control has `id`, `role` (ARIA's name: `link`, `button`, `textbox`,
  `checkbox`, …) and `name`, and `value`, `href` and `disabled` (true) when
  it has them. A control's id holds for the page as it was read; after the
  page changes, take a new snapshot.

The keys above are pinned by `crates/noctiluca/tests/control.rs`
(`the_control_protocol_keeps_its_keys`).
