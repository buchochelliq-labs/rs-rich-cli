# rich image's real pixels (docs/guide/art/images.md#kitty-and-iterm2).
# This terminal names no graphics protocol, so `auto` draws half blocks;
# RICH_GRAPHICS then says it speaks Kitty, and iTerm2, as kitty and iTerm2
# would be detected from TERM and TERM_PROGRAM. The recorder draws both
# protocols into its PNG, GIF and video; the text and SVG screenshots hold
# only the cells (blank under an iTerm2 picture, placeholders under a Kitty
# one), as any export would. RICH_CELL_PIXELS is the recorder's own cell
# size, so the pictures keep their shape and nothing queries the terminal.
# Each picture gets a cleared screen (cleared out of view): iTerm2
# pictures do not scroll with the text.
Set Title "rich image · Kitty, iTerm2 and the fallback"
Set Size 100x20
Set TypingDelay 35ms
Set Env RICH_CELL_PIXELS 8x16
Hide
Exec "cp $REPO/crates/rich-art/examples/assets/ball.gif ."
Type "clear"
Enter
Wait /❯\s*$/
Show
Type "rich image ball.gif --width 24"
Enter
Wait /❯\s*$/
Sleep 600ms
Screenshot cells
Hide
Type "clear"
Enter
Wait /❯\s*$/
Show
Type "RICH_GRAPHICS=kitty rich image ball.gif --width 24"
Enter
Wait /❯\s*$/
Sleep 600ms
Screenshot kitty
Hide
Type "clear"
Enter
Wait /❯\s*$/
Show
Type "RICH_GRAPHICS=iterm rich image ball.gif --width 24"
Enter
Wait /❯\s*$/
Sleep 600ms
Screenshot iterm
