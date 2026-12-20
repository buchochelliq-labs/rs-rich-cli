# Cornacai's prompts, against the scripted agent
# (crates/cornacai/tests/agents/scripted_agent.py): every question is one
# component. A permission prompt for a command (the options as a list, the
# refusal in focus, the keys said once), the same prompt carrying a diff,
# a read of a secret-looking file, and a terminal command. Enter on any of
# them refuses: the last one is refused that way.
# A prompt takes no keys for half a second after it opens: the tape waits
# longer than that before answering one.
# A turn has ended when its tab's busy mark is gone: `1 perm please …`
# while it runs, `1 perm please` once the agent has answered. The tape
# waits on that, never on text that is on screen before the turn ends
# (two `Wait` lines in a row look at every screen since the step before
# the first, so the second cannot wait for a prompt box that was there
# when Enter was pressed).
Set Title "Cornacai · one prompt for every question"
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
Type "perm please"
Enter
Wait /wants to run a command/
Sleep 900ms
Screenshot permission
Type "y"
Wait /128 tests pass/
Wait /1 perm please\s[^…]/
Sleep 300ms
Type "permdiff"
Enter
Wait /wants to change a file/
Sleep 900ms
Screenshot permission-diff
Type "n"
Sleep 500ms
Type "read files"
Enter
Wait /secret-looking file/
Sleep 900ms
Screenshot secret-read
Type "n"
Sleep 800ms
Type "term"
Enter
Wait /wants to run a command/
Sleep 900ms
Screenshot command
Enter
Wait /Refused the command/
Wait /1 perm please\s[^…]/
Sleep 500ms
Screenshot refused
Ctrl+Q
Wait /❯\s*$/
