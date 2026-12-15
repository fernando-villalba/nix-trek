# The README's demo. Record it again in the dev VM, which has generations,
# garbage and build results to show:
#
#   scripts/vm.sh scripts/demo.sh [--music song.mp3] [demo.mp4]
#
# Three kinds of line here aren't VHS: scripts/demo.py reads them and edits
# the video after it's recorded.
#
#   Caption "text"        the caption from here on
#   Camera wide           show the whole terminal
#   Camera cx cy zoom     move in: cx, cy are the centre, as fractions of
#                         the terminal's width and height; zoom 2 shows half
#   Key "label"           show a key being pressed
#
# Lines in a row make one moment. Each moment becomes a hidden mark in
# tmux's status line, so the edit lands exactly where it's written, however
# long the app took before it.
#
# The tape stops at the cleanup question and answers esc: in a real
# terminal, y would delete.
Output "/tmp/nixtrekdemo/raw.mp4"
Set Shell bash
Set FontFamily "JetBrains Mono"
Set FontSize 30
Set Width 2560
Set Height 1344
Set Padding 32
Set Theme "Catppuccin Mocha"
Set TypingSpeed 90ms
Set Framerate 30

Hide
Type "clear" Enter
Type "tmux -f /tmp/nixtrekdemo/tmux.conf new-session nix-trek" Enter
Sleep 3s
Caption "Your whole Nix system on one screen, and what's worth a look"
Camera wide
Show
Sleep 3s
Camera 0.24 0.33 1.9
Sleep 3s

Caption "What's installed, who asked for it, and why it's still here"
Key "2"
Type "2" Sleep 0.6s
Camera 0.25 0.30 2.1
Sleep 0.8s
Down Sleep 0.4s
Down Sleep 0.4s
Down Sleep 0.8s
Camera 0.71 0.69 2.0
Sleep 2.8s
Key "w"
Camera 0.3 0.4 1.6
Type "w" Sleep 3.5s

Caption "At every stop, c shows the Nix command behind what you see"
Key "c"
Camera 0.5 0.38 1.55
Type "c" Sleep 2.5s
Down Sleep 2s
Escape Sleep 0.3s
Escape Sleep 0.3s

Caption "Where does a command come from? Search your system and all of nixpkgs"
Key "s"
Camera 0.24 0.30 2.0
Type "s" Sleep 0.5s
Type@110ms "pg_isready" Sleep 1.5s
Camera 0.74 0.27 2.0
Sleep 2.5s
Escape Sleep 0.3s

Caption "What did that update change? Compare any two generations"
Key "3"
Camera wide
Type "3" Sleep 1s
Down Sleep 0.3s
Down Sleep 0.3s
Down Sleep 0.6s
Key "d"
Type "d" Sleep 1s
Enter Sleep 0.6s
Camera 0.24 0.37 2.0
Sleep 4.5s
Escape Sleep 0.3s

Caption "What would an update bring? See it before you make it"
Camera wide
Up Sleep 0.3s
Up Sleep 0.3s
Up Sleep 0.3s
Up Sleep 0.3s
Enter Sleep 4s
Camera 0.24 0.25 2.0
Sleep 3.5s
Escape Sleep 0.3s

Caption "Where did my disk go? Every byte counted once, by what keeps it"
Key "4"
Camera wide
Type "4" Sleep 0.8s
Camera 0.24 0.35 1.9
Sleep 4s
Down Sleep 0.4s
Enter Sleep 0.8s

Caption "Clean up with care: see exactly what will run, before it does"
Key "x"
Camera wide
Type "x" Sleep 1.5s
Down Sleep 0.3s
Down Sleep 0.3s
Down Sleep 0.3s
Down Sleep 0.5s
Space Sleep 0.8s
Key "x"
Type "x" Sleep 0.5s
Camera 0.5 0.5 1.45
Sleep 3.5s
Escape Sleep 0.5s

Caption "And ? explains every page, with this machine's numbers"
Key "?"
Camera wide
Type "?" Sleep 0.8s
Camera 0.5 0.37 1.6
Sleep 4s
