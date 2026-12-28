### rs-rich-record: a character wider than the screen, and bytes after an invalid one (0.1.2)

Found by the nightly fuzzing of the terminal emulator (2026-12-26).

- **A character wider than the whole screen shows as `?`.** On a
  two-column screen U+17D8 (three cells), and on a one-column screen any
  wide character, made vt100 panic. The panic was caught, but the screen
  was lost: `Terminal::process` failed from then on.
- **The byte after an invalid one is read as any other.** After a stray
  byte in a program's output, the character or escape that followed was
  passed on unread: an emoji sequence was split into its parts, and a
  query (such as the cursor's position) got no answer.
