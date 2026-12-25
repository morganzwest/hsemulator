# Regenerate with https://github.com/charmbracelet/vhs from an empty folder,
# with hsemulate and Node.js on PATH: vhs demo.tape
Output demo.gif

Set Width 1000
Set Height 640
Set FontSize 17
Set Padding 24
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "export PS1='$ ' && clear"
Enter
Show

Type "hsemulate init js"
Enter
Sleep 1.5s

Type "hsemulate run"
Enter
Sleep 3.5s

Type "clear"
Enter
Type "# Break something, then run it again"
Enter
Type "sed -i 's/success: true/success: false/' actions/action.js"
Enter
Sleep 500ms
Type "hsemulate run"
Enter
Sleep 5s
