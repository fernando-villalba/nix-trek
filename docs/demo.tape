# The README's demo. Record it again in the dev VM, which has generations,
# garbage and build results to show:
#
#   scripts/vm.sh scripts/demo.sh
#
# nix-trek runs inside tmux, whose status line is the caption: `Caption`
# below is shorthand that scripts/demo.sh turns into hidden keystrokes.
# The tape stops at the cleanup question and answers esc: in a real
# terminal, y would delete.

Output "/tmp/nixtrekdemo/demo.mp4"

Set Shell bash
Set FontFamily "JetBrains Mono"
Set FontSize 15
Set Width 1240
Set Height 760
Set Padding 16
Set Theme "Catppuccin Mocha"
Set TypingSpeed 90ms
Set Framerate 24

Hide
Type "clear" Enter
Type "tmux -f /tmp/nixtrekdemo/tmux.conf new-session nix-trek" Enter
Sleep 3s
Show

Caption "Your Nix store, explained: what's worth a look comes first"
Sleep 5s

Caption "Where did my disk go? Every path counted once, by what keeps it"
Type "4" Sleep 4s
Down Sleep 1.5s
Enter Sleep 3s

Caption "Why is this still here? Every root that keeps it"
Type "w" Sleep 4.5s
Escape Sleep 0.5s

Caption "At every stop, c shows the Nix command behind what you see"
Type "c" Sleep 3s
Down Sleep 1s
Down Sleep 3s
Escape Sleep 0.5s

Caption "What did that update change? Compare any two generations"
Type "3" Sleep 3s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 1s
Type "d" Sleep 1.5s
Enter Sleep 4s
Down Sleep 1s
Enter Sleep 3.5s

Caption "Search your store and all of nixpkgs, even by command"
Type "s" Sleep 1s
Type@110ms "pg_isready" Sleep 4s
Escape Sleep 0.5s

Caption "What can I safely delete? See exactly what will run, first"
Type "x" Sleep 3.5s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 1s
Space Sleep 2s
Type "x" Sleep 6s
Escape Sleep 1s

Caption "And ? explains every page, with this machine's numbers"
Type "?" Sleep 5s
Escape Sleep 1s
Type "q"
Sleep 0.5s
