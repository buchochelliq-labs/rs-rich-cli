### Cornacai: a prompt shows all it asks before it can be allowed (0.1.2)

- **A long question scrolls.** A command or a change taller than the screen
  used to push the warnings and the options off it. Now what is asked
  scrolls (Page Down, Page Up, Home, End, the wheel), and the warnings, the
  options and the number of lines out of view stay on screen. The options
  that allow take no answer until the end was shown; refusing always works.
  Short prompts look and answer as before.
- **A call's input is shown whatever its shape.** A command given as a list
  of arguments is shown quoted, a command beside a diff is shown too, and
  input the prompt does not show otherwise appears as JSON. A call's title
  is no longer shown as the command it runs.
- **Permission prompts warn of files that control what runs,** beside the
  options, as the review of a write does.
- **A prompt uncovered by an answer waits half a second** before it takes
  keys, as one that just opened does.
- **Writes, reads and commands go where you were asked about.** When a
  folder on the path was replaced by a link meanwhile, nothing is done, and
  the agent is told.
- **An agent that stops reading no longer holds the app.** Esc returns at
  once, and a restart or quitting ends the agent.
- **Lower limits:** a message from the agent is at most 16 MiB (it was
  64 MiB), and updates waiting for a session to open 4 MiB in all.
