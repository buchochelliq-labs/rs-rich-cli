# Privacy and security

Noctiluca is a terminal in front of a real Chrome. Chrome does the
browsing, with its sandbox on. Noctiluca reads what Chrome laid out,
cleans it, and draws it. This page says what is kept, what is sent, and
what a page can and cannot do to your terminal.

## The browser profile

A browser profile holds cookies, site storage, the cache and history.

**By default, each run gets a new temporary profile**: a private folder
(only your user can read it) in your system's temporary directory, named
`rich-embed-chrome-…`. It is removed when Noctiluca ends: when you quit,
on `Ctrl+C`, on SIGTERM, SIGHUP or SIGQUIT (closing the terminal, say),
and when Noctiluca panics; a `--dump` stopped by one of these removes it
too. So each run starts signed out of everything, and leaves none of the
browser's cookies, storage or cache behind. (Noctiluca's own
[history and session](#what-noctiluca-keeps) are kept.) Only a process
that cannot clean up (killed with SIGKILL, or a machine that loses power) leaves its folder
in the temporary directory, readable only by you, for you or the system
to delete.

**A kept profile is opt-in.** `--profile NAME`, or `name = "NAME"` under
`[profile]`, keeps one profile, with its cookies and storage, between
runs, so you stay signed in. It lives in Noctiluca's data directory under
`profiles/NAME` (`~/.local/share/noctiluca/profiles/NAME` on Linux), made
private to your user. A name is letters, digits, `-` and `_`. Delete the
folder to forget everything in it.

A kept profile is only ever kept there. When there is no data directory
(no `HOME` and no absolute `XDG_DATA_HOME`, as in some services and
containers), `--profile` is refused rather than placed in a shared
directory. An existing profile folder that is not your user's, or that
other users can enter, is refused too.

## What Noctiluca keeps

Apart from the browser's profile, Noctiluca keeps three files in its data
directory (`~/.local/share/noctiluca` on Linux):

| File | What is in it | When it is written |
|---|---|---|
| `history.tsv` | The address, title and time of each page you open, the newest 5,000 and at most 8 MiB | On every page you open. **On by default** |
| `session.tsv` | The addresses and titles of your open tabs, and of the last 25 closed | When a tab changes. **On by default** |
| `bookmarks.toml` | The addresses and titles you bookmark | When you add or remove one |

`history = false` under [`[startup]`](config.md#startup) keeps neither the
history nor the session: nothing is read and nothing is written. What was
kept before stays until you delete the files. A kept profile does not
change this, nor does a temporary one: they hold Chrome's data, not
Noctiluca's. `--dump` adds nothing to them.

On Linux and macOS the three files can be read by your user only (mode
0600), and so can the directory (0700). Files and a data directory that
an earlier version made with wider permissions are tightened the next
time Noctiluca opens a page. If you made the data directory a link to
one of your own, its permissions are yours to set.

## Dialogs and new windows

A page's `alert`, `confirm` or `prompt` is dismissed as it opens, so the
page goes on, and the status bar says what it said, shortened and cleaned
like any page text. (The question some pages ask before you leave them is
answered yes: you asked to leave.)

A window or tab a page opens, from a script or a link that asks for a new
one, is not opened: the status bar says so with its address, which you can
open yourself.

## Downloads

**Downloads are refused**: Chrome is told to deny every one, and nothing
is written. There is no switch to allow them yet, in the binary or the
library.

What is designed for later: a download goes into a private quarantine
folder, under its download id so a page cannot choose its name or place,
Noctiluca asks you first, and nothing there is opened or run.

## The sandbox

Chrome runs as a separate, headless process with its sandbox on.
Noctiluca never turns the sandbox off, and drops any switch that would.
The sandbox does not run as root, so neither does Noctiluca: run it as a
normal user.

Noctiluca talks to Chrome over DevTools through a pipe on Linux and
macOS, with no network port. On Windows it uses a port on `127.0.0.1`,
which other users of the same machine could reach: Noctiluca allows that
port explicitly there (rs-rich-embed's engine refuses it otherwise), so
on Windows run it on a machine you do not share.

Chrome starts with no extensions, no sync, no first-run screens and its
background networking switched off, and muted unless you ask for sound.
Only switches on rs-rich-embed's reviewed list are passed to it; the
library has no way to add others.

## Page text is cleaned

Everything a page says is untrusted: its text, title, addresses, link
targets, alt text, option labels, download names, and the titles in your
bookmarks file. Before any of it reaches your terminal, Noctiluca strips:

- control characters (C0 and C1) and DEL, so no escape sequence can pass:
  a page cannot move your cursor, change your terminal's title, clear the
  screen or make a terminal link;
- bidirectional overrides, embeddings, isolates and marks, so text cannot
  read in a false order (`exe.png` shown for `gnp.exe`);
- invisible format characters, as a browser hides them: zero-width
  spaces, word joiners, invisible operators, the byte order mark, soft
  hyphens, and tag characters (which a person cannot see but a language
  model reads);
- letters that are drawn as nothing or as a blank, such as the Hangul
  filler.

What emoji and some scripts need stays, one at a time: a joiner between
characters, a variation selector after a character that has such forms,
the tags of a subdivision flag. A run of them, which could carry a
message nobody sees, does not.

What leaves the screen (a control socket reply, `Ctrl+G`'s line) shows
any format character still in it as `\u{…}`, and any variation selector
other than an emoji's, so an agent reads nothing you could not see.

Square brackets in page text are shown as they are, never read as rich
markup, so a page cannot style itself in your terminal either.

## What runs in the page

No page script runs in Noctiluca's process. Noctiluca reads the page with
two DevTools calls the page cannot observe: a snapshot of the laid-out
document and the accessibility tree.

To know when to read again, one small script of Noctiluca's runs in an
**isolated world**: the page cannot see it or its globals. It only says
"something changed", at most every 50 ms, and never what. It also notices
a field's value changing with no event, by comparing the values every
half second inside Chrome; password fields are left out. `/` searches
from there too, so a page does not learn what you look for in it.

**Password fields** are never read at all. Their values never reach the
screen, the model or `--dump`.

`--no-js` turns the page's own scripts off.

## Bot checks

To hear the isolated script, Noctiluca turns on DevTools' `Runtime`
domain. Some sites' bot checks notice that, and may treat Noctiluca as
automation: you may see a challenge page, or be refused.

This is accepted. Noctiluca does not hide that it drives Chrome, and it
never tries to get past bot checks, CAPTCHAs or sign-in walls. If a site
refuses it, use another browser for that site.

## What is sent where

- **Noctiluca sends nothing of its own.** It has no telemetry, no update
  check and no account.
- **Chrome loads the pages you open**, as any browser does, with the
  cookies of the profile it runs in.
- **Searches** go to your search engine: by default DuckDuckGo's HTML
  search, with no tracking parameters added. Only what the address bar
  does not read as an address or a keyword is searched. Change it with
  `[search] url`.
- **Keywords** open the address their template makes, and nothing else.
- **Your config, bookmarks, history and session** stay on your machine:
  see [what Noctiluca keeps](#what-noctiluca-keeps). Noctiluca writes the
  config only when you bind or remove a site key. Each file is written in
  one atomic step.
- **Sound** plays on the machine Chrome runs on.
- **With `--control` or `--read-only`**, a socket of your own user takes
  requests from your scripts and agents, and nothing else listens: no
  network port. A snapshot it sends is the page's text. See
  [Scripts and coding agents](agents.md#what-is-protected).
- **With `--ssh HOST`**, every request goes through HOST, which sees
  them as your network would, and HOST resolves every name. The tunnel
  listens on `127.0.0.1` only. See [Over SSH](ssh.md#what-it-means-for-privacy).
