# Cornacai as the screen of another program, against the scripted agent:
# crates/cornacai/examples/plan_host.rs hands over a plan. Its prompt goes
# by itself, shown as the host's. The person reviews the agent's edit, and
# writes it. The agent says it is done; the host looks for itself, finds
# the README without the command, and asks for it in the same session.
# The person reviews that edit too, the host's check passes, and it closes
# the app and says so.
# A prompt takes no keys for half a second after it opens: the tape waits
# longer than that before answering one.
Set Title "Cornacai · a host program's job"
Set Size 110x34
Set TypingDelay 30ms
Set Timeout 40s
Mask /[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]/ "⠋"
Mask /\d+\.\d s/ "0.0 s"
Hide
Exec "sh $REPO/docs/tapes/fixtures/cornacai/scripted.sh $REPO"
Exec "mkdir -p bin && ln -sf \"$(dirname \"$(command -v rich)\")/examples/plan_host\" bin/plan_host"
Type "export HOME=$PWD XDG_CONFIG_HOME=$PWD/config XDG_STATE_HOME=$PWD/state PATH=$PWD/bin:$PATH; cd project; clear"
Enter
Wait /❯\s*$/
Show
Type "cat PLAN.md"
Enter
Sleep 800ms
Type "plan_host PLAN.md README.md 'cargo run -- Ada' --mode ask -- python3 ../agent.py"
Enter
Wait /From the host program:/
Wait /Review the edit/
Sleep 1500ms
Screenshot review
Type "a"
Sleep 400ms
Type "y"
Wait /I left out the README/
Sleep 1s
Screenshot follow-up
Wait /wants to change README.md/
Sleep 1500ms
Type "a"
Sleep 400ms
Type "y"
Wait /Done: README.md has/
Sleep 1500ms
Screenshot done
