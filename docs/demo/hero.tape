# The README's first picture: a short loop of what nix-trek is for. Its
# lines are as in demo.tape (see there). Its command, which also makes
# the social preview, is in the record-demo skill.
#
# It stops at the cleanup question: in a real terminal, y would delete.
Output "/tmp/nixtrekdemo/raw.mp4"
Set Shell bash
Set FontFamily "JetBrains Mono"
Set FontSize 24
Set Width 2560
Set Height 1344
Set Padding 32
Set Theme "Catppuccin Mocha"
Set TypingSpeed 90ms
Set Framerate 30

Hide
Type "clear" Enter
Type "tmux -L nixtrekdemo -f /tmp/nixtrekdemo/tmux.conf new-session nix-trek" Enter
Sleep 3s
Caption "Your whole Nix system on one screen, and what's worth a look"
Camera wide
Show
Sleep 1.6s
Camera 0.25 0.2 1.9
Sleep 2.2s
Camera wide
Sleep 0.6s

Caption "Why is this still here? Who asked for it, and every root that keeps it"
Key "2"
Type "2" Sleep 0.8s
Down Sleep 0.3s
Down Sleep 0.4s
Key "w"
Type "w" Sleep 0.9s
Camera 0.3 0.35 1.6
Sleep 2.6s
Camera wide
Sleep 0.6s
Escape Sleep 0.3s

Caption "Clean up with care: see exactly what will run, before it does"
Key "4"
Type "4" Sleep 0.8s
Down Sleep 0.3s
Enter Sleep 0.5s
Key "x"
Type "x" Sleep 0.8s
Down Sleep 0.2s
Down Sleep 0.2s
Down Sleep 0.2s
Down Sleep 0.3s
Space Sleep 0.4s
Key "x"
Type "x" Sleep 0.8s
Camera 0.5 0.5 1.45
Sleep 2.8s
Camera wide
Sleep 0.8s
Hide
Escape
