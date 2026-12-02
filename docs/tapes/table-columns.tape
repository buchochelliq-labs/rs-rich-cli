# TableSelect's columns (#432), through the components example (cargo
# build -p rs-rich-interact --examples): at 60 columns the least important
# columns are dropped to fit; Alt+P shows a preset, Alt+S every column
# again, and Alt+H hides the focused column (Ctrl+Right focused `kind`,
# bringing it back).
Set Title "rs-rich-interact · table columns"
Set Size 60x16
Set TypingDelay 45ms
Hide
Exec "mkdir -p bin && ln -sf \"$(dirname \"$(command -v rich)\")/examples/components\" bin/c"
Type "export PATH=\"$PWD/bin:$PATH\"; clear"
Enter
Wait /❯\s*$/
Show
Type "c table"
Enter
Wait /2 hidden to fit/
Sleep 500ms
Screenshot fit
Alt+p
Wait /columns: names/
Sleep 500ms
Screenshot preset
Alt+s
Wait /every column/
Ctrl+Right
Alt+h
Wait /hid kind/
Down
Wait /1 hidden · alt\+s show/
Sleep 500ms
Screenshot hidden
Enter
Wait /"rs-rich-ext"\s*\n[^\n]*❯/
