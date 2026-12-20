# Cornacai, a terminal client for coding agents, against a fake
# agent: rs-rich-acp's replay of docs/tapes/fixtures/cornacai/demo.jsonl,
# which needs the binary built with the test-only `__fake-agent` feature. A
# prompt with an `@` file mention completed from the workspace, a plan and
# an answer streaming in as Markdown, the agent's edit reviewed as a diff,
# accepted (`a`) and written with `y`, a permission prompt for a command
# (what it runs, the agent's reason and what each option means), and the
# finished turn, its plan folded to one line.
# The same transcript is driven by the crate's test `the_docs_tape_replays`.
# A running tool call's spinner turns on the real clock, and a finished
# one says how long it took: both are masked.
# A prompt takes no keys for half a second after it opens: the tape waits
# longer than that before answering one.
Set Title "Cornacai · a session with a coding agent"
Set Size 110x34
Set TypingDelay 40ms
Mask /[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]/ "⠋"
Mask /\d+\.\d s/ "0.0 s"
Hide
Exec "sh $REPO/docs/tapes/fixtures/cornacai/setup.sh $REPO"
Type "export CORNACAI_FAKE_AGENT=$PWD/demo.jsonl XDG_CONFIG_HOME=$PWD/config HOME=$PWD; clear"
Enter
Wait /❯\s*$/
Show
Type "cornacai"
Enter
Wait /demo-agent 1.0/
Wait /mode Ask/
Sleep 500ms
Type "Greet by name in @src/ma"
Wait /src\/main.rs/
Sleep 800ms
Screenshot mention
Enter
Type "please"
Sleep 300ms
Enter
Wait /Review the edit/
Sleep 800ms
Screenshot review
Type "a"
Sleep 300ms
Type "y"
Wait /wants to run a command/
Sleep 800ms
Screenshot permission
Type "y"
Wait /and the tests pass/
Wait /1 Greeting by name\s[^…]/
Sleep 1s
Screenshot done
Ctrl+Q
Wait /❯\s*$/
