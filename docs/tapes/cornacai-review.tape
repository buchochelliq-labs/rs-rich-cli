# Cornacai's write review, against the scripted agent: the review opens
# on its first hunk, each hunk headed as a panel; `a` accepts it, `]`
# moves on, `r` rejects the next, and `y` writes what was accepted. A
# second edit shows `y` with nothing accepted: it asks, with going back
# in focus, instead of refusing the write without a word.
# A turn has ended when its tab's busy mark is gone: `1 edit the lib …`
# while it runs, `1 edit the lib` once the agent has answered. The tape
# waits on that, never on text that is on screen before the turn ends
# (two `Wait` lines in a row look at every screen since the step before
# the first, so the second cannot wait for a prompt box that was there
# when Enter was pressed).
Set Title "Cornacai · reviewing an edit hunk by hunk"
Set Size 120x40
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
Type "cornacai -- python3 ../agent.py"
Enter
Wait /Scripted Agent 0.9.1/
Wait /mode Ask/
Sleep 500ms
Type "edit the lib"
Enter
Wait /Review the edit/
Sleep 900ms
Screenshot open
Type "a"
Sleep 300ms
Type "]"
Sleep 200ms
Type "r"
Sleep 300ms
Screenshot partial
Type "y"
Wait /1 of 3 hunks/
Wait /1 edit the lib\s[^…]/
Sleep 500ms
Screenshot written
Type "edit again"
Enter
Wait /Review the edit/
Sleep 900ms
Type "y"
Wait /Nothing is accepted yet/
Sleep 900ms
Screenshot nothing-accepted
Type "n"
Wait /Rejected the write/
Wait /1 edit the lib\s[^…]/
Sleep 300ms
Ctrl+Q
Wait /❯\s*$/
