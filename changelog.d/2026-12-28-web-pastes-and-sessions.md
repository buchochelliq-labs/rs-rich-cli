### rs-rich-web: a paste is always text, and a closed tab always ends its session (0.1.2)

- **A paste is text, never keys.** Both pages (xterm.js and the DOM
  renderer) take every control character but tab, line feed and carriage
  return out of a paste, as rs-rich-embed's panes do, so a bracketed paste
  cannot end early and have the rest of it read as typed. The server does
  the same with a message that is one bracketed paste.
- **A tab closed while its program was not reading ends its session.**
  With more than 1 MiB of input held, the server had stopped reading the
  page and did not see it go: the program ran on, and its place among
  `max_sessions` stayed taken. The server now pings the page each second
  meanwhile, and the session ends a few seconds after the page goes.
- **An app whose colours keep changing no longer grows the DOM page.** Past
  4,096 styles the server sends every line again with `"reset":true`, and
  the page drops the rules it had. Protocol version 1 still: a page that
  passes over the field draws the same.
- **A session's process group is killed before its leader is reaped**, so
  its id cannot name another group by then.
