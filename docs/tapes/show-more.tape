# Truncation and show-more (#433): `rich choose` with lines longer than the
# terminal. A row that does not fit ends in `…` and the footer offers
# Ctrl+E, which shows the focused row in full under the list.
Set Title "rich choose · show more"
Set Size 64x16
Set TypingDelay 30ms
Hide
Exec "printf '%s\n' 'fix(record): a tape that waits for text drawn across two rows now matches it' 'docs: say which keys hide a column' 'feat(interact): ctrl+e shows the focused row in full, folded to the width, under the list' > commits.txt"
Type "clear"
Enter
Wait /❯\s*$/
Show
Type "rich choose --header Revert < commits.txt"
Enter
Wait /ctrl\+e more/
Sleep 500ms
Screenshot cut
Ctrl+E
Wait /ctrl\+e less/
Sleep 500ms
Screenshot full
Down
Down
Wait /│ feat/
Sleep 500ms
Screenshot follows
Enter
Wait /under the list\s*\n[^\n]*❯/
