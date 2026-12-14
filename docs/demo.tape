# The README's demo. Re-record it in the dev VM, where there are
# generations, garbage and build results to show:
#
#   scripts/vm.sh scripts/demo.sh
#
# It stops at the cleanup question and answers esc: in a real terminal, y
# would delete.

Output docs/demo.gif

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
Type "nix-trek" Enter
Sleep 2.5s
Show

# Home: what's worth a look, the store as a map, the generations.
Sleep 4s

# Space: every path counted once, by what keeps it.
Type "4" Sleep 2.5s
Down Sleep 1s
Enter Sleep 3s

# Why is this here, and the Nix commands behind the view.
Type "w" Sleep 3.5s
Escape Sleep 1s
Type "c" Sleep 2.5s
Down Sleep 0.8s
Down Sleep 2s
Escape Sleep 1s

# Generations: compare two, with what changed and its size.
Type "3" Sleep 2.5s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 0.8s
Type "d" Sleep 1.5s
Enter Sleep 3.5s
Down Sleep 0.8s
Enter Sleep 3s

# Search the store and all of nixpkgs, by name or by command.
Type "s" Sleep 1.5s
Type@110ms "pg_isready" Sleep 3.5s
Escape Sleep 1s

# Clean up: tick a generation, see exactly what would run. Then no.
Type "x" Sleep 3s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 0.8s
Space Sleep 2s
Type "x" Sleep 5s
Escape Sleep 1.5s

# Help: every key of the page, and what each part means.
Type "?" Sleep 3.5s
Escape Sleep 1s
Type "q"
Sleep 0.5s
