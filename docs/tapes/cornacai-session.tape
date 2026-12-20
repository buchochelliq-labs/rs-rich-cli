# A Cornacai session, against the scripted agent: the welcome of an empty
# session, tool calls as one line each with what came of them, the plan
# on one line and the status bar's context use and cost, the help (`?` in
# the empty prompt), the agent's slash commands, a paste of two lines,
# PageUp and Home scrolling the conversation from the prompt, a prompt queued with
# Enter while the agent works, and Ctrl+C asking before it quits.
# A turn has ended when its tab's busy mark is gone: `1 tools please …`
# while it runs, `1 tools please` once the agent has answered. The tape
# waits on that, never on text that is on screen before the turn ends
# (two `Wait` lines in a row look at every screen since the step before
# the first, so the second cannot wait for a prompt box that was there
# when Enter was pressed).
Set Title "Cornacai · a session: welcome, tools, help, commands"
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
Screenshot welcome
Type "tools please"
Enter
Wait /1 tools please\s[^…]/
Sleep 500ms
Screenshot tools
Type "?"
Wait /Cornacai · keys/
Sleep 300ms
Screenshot help
Escape
Sleep 300ms
Type "/"
Wait /Summarise the conversation/
Sleep 300ms
Screenshot slash
Escape
Ctrl+U
Paste "first pasted line\nsecond pasted line"
Sleep 400ms
Screenshot paste
Ctrl+A
Ctrl+K
Up
Ctrl+A
Ctrl+K
Type "markdown"
Enter
Wait /the agent is working/
Sleep 100ms
Wait /1 tools please\s[^…]/
Sleep 500ms
PageUp
Sleep 200ms
Home
Sleep 400ms
Screenshot scrolled
End
Sleep 200ms
Type "slow"
Enter
Wait /the agent is working/
Type "and then this"
Enter
Wait /1\. and then this/
Sleep 200ms
Screenshot queued
Ctrl+C
Wait /The turn was cancelled/
Sleep 300ms
Ctrl+C
Wait /Quit Cornacai/
Sleep 900ms
Screenshot ctrl-c
Type "y"
Wait /❯\s*$/
