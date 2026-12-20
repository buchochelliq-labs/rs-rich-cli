# Cornacai at other sizes, against the scripted agent: tool cards and the
# hints row at 80x24 (help and quit keep their place), the shell pane
# beside the conversation and zoomed (Alt+Z), five tabs sharing the row,
# prose kept to its measure at 200x60, and the notice a terminal too
# small gets (40x10).
# A turn has ended when its tab's busy mark is gone: `1 tools please …`
# while it runs, `1 tools please` once the agent has answered. The tape
# waits on that, never on text that is on screen before the turn ends
# (two `Wait` lines in a row look at every screen since the step before
# the first, so the second cannot wait for a prompt box that was there
# when Enter was pressed).
Set Title "Cornacai · sizes, the shell pane and tabs"
Set Size 80x24
Set TypingDelay 20ms
Set Timeout 40s
Output png svg
Mask /[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]/ "⠋"
Mask /\d+\.\d s/ "0.0 s"
Hide
Exec "sh $REPO/docs/tapes/fixtures/cornacai/scripted.sh $REPO"
Type "export HOME=$PWD XDG_CONFIG_HOME=$PWD/config XDG_STATE_HOME=$PWD/state; cd project; clear"
Enter
Wait /❯\s*$/
Show
Type "PS1='$ ' cornacai --shell sh -- python3 ../agent.py"
Enter
Wait /Scripted Agent 0.9.1/
Wait /mode Ask/
Sleep 500ms
Type "tools please"
Enter
Wait /1 tools please\s[^…]/
Sleep 500ms
Screenshot tools-80x24
Ctrl+T
Wait /─ Shell ─/
Sleep 500ms
Type "echo hello from the shell"
Enter
Sleep 500ms
Screenshot shell-80x24
Alt+z
Sleep 400ms
Screenshot shell-zoomed
Alt+z
Sleep 200ms
Ctrl+T
Sleep 300ms
Ctrl+N
Wait /2 Session 2/
Ctrl+N
Wait /3 Session 3/
Ctrl+N
Wait /4 Session 4/
Ctrl+N
Wait /5 Session 5/
Sleep 500ms
Screenshot tabs-80x24
Resize 200x60
Sleep 500ms
Type "markdown"
Enter
Wait /5 markdown\s[^…]/
Sleep 500ms
Home
Sleep 500ms
Screenshot wide-200x60
Resize 40x10
Sleep 500ms
Screenshot too-small
Resize 80x24
Sleep 300ms
Ctrl+Q
Wait /❯\s*$/
