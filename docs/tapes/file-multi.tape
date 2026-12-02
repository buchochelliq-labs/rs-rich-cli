# rich file --multi (#455): mark files in two directories with Tab, then
# Enter prints every marked path, one per line, in the order marked.
Set Title "rich file --multi · pick several paths"
Set Size 100x20
Set TypingDelay 45ms
Hide
Exec "cp -r $REPO/docs/tapes/fixtures/project/. ."
Type "clear"
Enter
Wait /❯\s*$/
Show
Type "rich file --multi --header Review"
Enter
Wait /README\.md/
Sleep 500ms
Type "README"
Wait /1\/\d+ ·/
Tab
Wait /1 marked/
Ctrl+U
Type "src"
Wait /1\/\d+ ·/
Right
Wait /event_loop\.rs/
Type "lib"
Wait /1\/\d+ ·/
Tab
Ctrl+U
Type "render"
Wait /1\/\d+ ·/
Tab
Wait /3 marked/
Ctrl+U
Wait /\.\./
Sleep 500ms
Screenshot marked
Enter
Wait /src\/render\.rs\s*\n[^\n]*❯/
Sleep 500ms
Screenshot answer
