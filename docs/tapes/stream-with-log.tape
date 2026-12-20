# Noctiluca on a live stream page (0.0.23): the stream playing in its
# region, a role=log chat beside it with its authors in their colours and
# its badges by name and its emotes as small pictures, scrolled up and back, the about
# page's terminal adaptations and codecs, and the faithful projection one
# key away. All of it is drawn by Noctiluca and intuiTUIve, the pictures by
# rs-rich-art. The tape job has no browser it may run with its sandbox on,
# so this replays what Chrome supplied for the fixture page
# (NOCTILUCA_FAKE_ENGINE, built with the test-only `__fake-engine` feature):
# its saved snapshot, the page's own picture files, and Chrome's recorded
# frames of the video; the log is as Chrome read it, not live. The live
# tests run against Chrome in CI's browser job.
Set Title "Noctiluca · a live log beside a stream"
Set Size 110x32
Set TypingDelay 40ms
Mask /\d:\d\d \/ \d:\d\d/ "<time>"
Mask /\d:\d\d \/ live/ "<time>-live"
# The pictures are Sixel, which leaves no text in a grid; a slow machine's
# pacer steps a region down to half-block cells for a while, which does.
# So each half-block cell is blanked one for one in the text grids (every
# column stays where it is, and the layout around the pictures is still
# checked); the PNG and SVG captures keep the pictures. A row left with
# only those blanks at its end is trimmed, as a row with no text is.
Mask /▀/ " "
Mask /(?m) +$/ ""
Hide
Type "export NOCTILUCA_FAKE_ENGINE=$REPO/crates/noctiluca/tests/snapshots XDG_CONFIG_HOME=$PWD/config; clear"
Enter
Wait /❯\s*$/
Show
Type "noctiluca --images sixel https://fixture.example/stream-with-log.html"
Enter
Wait /hello from the harbour/
# The video's first frame (a debug build takes longer to reach it): a
# frame fills the stream's region with half blocks, a placeholder with ░.
Wait /▀{30}/
# The chat's emotes are pictures too: until one is decoded its place holds
# `:…`. The screenshot waits for the row whose emotes have all arrived.
Wait /bea:\s+#5/
Sleep 1s
Screenshot stream
Type "{"
Wait /paused/
Sleep 600ms
Screenshot paused
Type "}"
Wait /following/
Sleep 400ms
Type "?"
Wait /About Noctiluca/
Sleep 800ms
Screenshot about
Escape
Sleep 300ms
Type "a"
Wait /faithful/
# The faithful view draws the stream again from its next frame, beside
# the chat: wait for that layout's own row (the view before it still shows
# half blocks the moment the key is read), then for the frame to settle.
Wait /▀{30}[▀ ]*Chat/
Sleep 800ms
Screenshot faithful
Type "q"
Wait /❯\s*$/
