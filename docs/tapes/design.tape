# intuiTUIve's design language on one screen (examples/design.rs): the
# roles, the four levels, buttons, fields and a selected row, in the
# default theme, then a dialog over it (backdrop and shadow), then the
# light theme and the forms for 256 and 16 colours, chosen from the
# environment as a user would. Nothing in it runs on a clock.
Set Title "intuiTUIve · the design language"
Set Size 100x30
Set TypingDelay 40ms
Hide
Exec "mkdir -p bin && ln -sf \"$(dirname \"$(command -v rich)\")/examples/design\" bin/design"
Type "export PATH=\"$PWD/bin:$PATH\"; clear"
Enter
Wait /❯\s*$/
Show
Type "design"
Enter
Wait /intuiTUIve design/
Sleep 400ms
Screenshot dark
Alt+M
Wait /cannot be undone/
Sleep 300ms
Screenshot dialog
Escape
Ctrl+Q
Wait /❯\s*$/
Type "clear"
Enter
Type "INTUITUIVE_THEME=tide-light design"
Enter
Wait /intuiTUIve design/
Sleep 400ms
Screenshot light
Ctrl+Q
Wait /❯\s*$/
Type "clear"
Enter
Type "INTUITUIVE_COLORS=256 design"
Enter
Wait /intuiTUIve design/
Sleep 400ms
Screenshot colours-256
Ctrl+Q
Wait /❯\s*$/
Type "clear"
Enter
Type "INTUITUIVE_COLORS=16 design"
Enter
Wait /intuiTUIve design/
Sleep 400ms
Screenshot colours-16
Ctrl+Q
