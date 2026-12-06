# Every command and setting of tape version 0.1, once at least: a golden
# fixture (tests/tape_golden.rs). It is parsed, never run.
Set TapeVersion 0.1
Set Size 80x24
Set Title "Every command"
Set Caption "A caption"
Set WindowFrame off
Set KeyOverlay on
Set Shell zsh
Set Env GREETING "hello world"
Set Framerate 30
Set FontSize 12
Set KittyKeyboard on
Set KeyRepeat 250ms 30ms
Set Audio on
Set TypingDelay 10ms
Set Timeout 5s
Write data.json '{"a": 1}\n'
Write sub/dir/notes.txt "tab\there"
Exec "sed -i s/1/2/ data.json"
Type "echo hi"   # a comment after a step
Type unquoted words  joined
Enter
Tab 2
Space
Backspace
Delete
Insert
Escape
Up
Down 3
Left
Right
Home
End
PageUp
PageDown
Shift+Tab
F1
F12
F24
Ctrl+C
Alt+x
Alt+Left
Ctrl+Shift+PageDown
Shift+F5
KeyDown Up
KeyUp Up
KeyDown w
KeyUp w
Hold Ctrl+F 100ms
Click 3 1
RightClick 0 0
MiddleClick 1 1 2
DoubleClick 5 2
Drag 1 1 3 2
ScrollUp 4 4
ScrollDown 4 4 3
MouseMove 9 9
Sleep 500ms
Wait "done"
Wait "done" 2s
Wait /x\s+y/
Wait /^(?![\s\S]*░)[\s\S]*PAUSED/ 3s # lookahead, then a comment
Screenshot first
Hide
Show
Resize 40x10
Mask /\/tmp\/\S+/ "<tmp>"
Mask /(\d+)ms/ "$${1}0ms" # a group, and a literal $
Screenshot second-shot
Output gif png
Output media/demo.html
