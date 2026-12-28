### rs-rich-embed: a pane's memory stays bounded, and what a program started ends with it (0.1.2)

- **A pane keeps at most 4,096 styles made.** It kept one for each pair of
  colours the program had ever drawn, so a program that kept changing
  24-bit colours grew the app for as long as it ran.
- **What a program started goes with it.** When a program that was hung up
  on (`kill`, a pane that leaves the tree) ended within a second, what it
  had started in its process group and ignores `SIGHUP` was left running.
  The rest of the group is now killed 200 ms after the program ends, and
  the program's exit is reported then. A program that ends on its own
  leaves its group alone, as before.
