### rs-rich-record: the emulator's work is bounded by the screen (0.1.2)

- **Counts larger than the screen cost no more than its size.** Inserting
  characters or lines, or scrolling down, with a very large count took a
  second or more for each sequence, so a few bytes of a program's output
  could hold up a recording, or an app with a terminal pane. The result on
  the screen is the same.
- **An inline image keeps only the cells on the screen,** whatever size it
  is given. A very large size could take all of the memory and end the
  program.
- **A Sixel image without a declared size is decoded in linear time.**
