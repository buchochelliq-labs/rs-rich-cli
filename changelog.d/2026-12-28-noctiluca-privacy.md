### Noctiluca: what it keeps is yours alone, and nothing is left behind (0.1.2)

- **The history, the session and the bookmarks can be read by their owner
  only** (0600, in a directory that is 0700). They were written with the
  umask's permissions, which on most systems let other users read them.
  Files and a data directory made earlier are tightened when Noctiluca
  next opens a page. The privacy guide now names the three files, says
  that the history and the session are kept by default and how to turn
  them off.
- **A `--dump` stopped by `Ctrl+C`, SIGTERM or SIGHUP removes its temporary
  profile** and ends its browser, as a session does, and still ends with
  that signal's status. So does any run stopped before its session starts.
- **What you search for in a page stays out of its reach.** `/` ran among
  the page's own scripts, which could see the words and change what was
  found; it now runs in the isolated world.
- **Fewer invisible characters reach the screen or an agent.** Variation
  selectors and joiners stay one at a time, where an emoji or a script
  needs them, so a run of them cannot carry a hidden message; letters
  drawn as a blank, such as the Hangul filler, are dropped.
- **A page's value in a field's conflict line is plain text.** Square
  brackets in it were read as markup.
- **A page's dialogs no longer stop it, and its windows are said.** An
  `alert`, `confirm` or `prompt` made the page seem to hang; it is now
  dismissed, and the status bar says what it asked. A window the page
  opens is not opened, and the status bar has its address. It used to run
  on unseen.
- **A long history is read back.** One that grew past 8 MiB was not read
  at the next start, and was then overwritten; the oldest visits now go
  first.
- **`--ssh` watches its port.** Noctiluca checks whose program listens on
  the tunnel's port for as long as it runs, not only at the start, and
  holds the port itself while ssh is down.
- **`--raster` uses the kept profile** and the browser `RICH_EMBED_CHROME`
  names, and refuses `--no-js`, `--control`
  and `--read-only`, which it passed over in silence.
