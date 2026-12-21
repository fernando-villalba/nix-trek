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
#   Fast 16               play 16 times faster from here (Fast 1 ends it),
#                         for waiting on Nix
#
# The camera's rule: the whole terminal whenever a key changes the screen,
# so you see what changed; then in, or across, to what it shows.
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
Sleep 2.2s
Camera 0.25 0.2 1.9
Sleep 2.2s

Caption "How each generation grew, and what your config brings onto the disk"
Camera 0.25 0.52 1.9
Sleep 2.2s
Camera 0.74 0.84 1.9
Sleep 2.0s
Camera wide
Sleep 0.8s

Caption "What's installed, who asked for it, and why it's still here"
Key "2"
Type "2" Sleep 1s
Down Sleep 0.3s
Down Sleep 0.5s
Camera 0.25 0.30 2.1
Sleep 1.7s
Camera 0.71 0.69 2.0
Sleep 2s
Camera wide
Sleep 0.8s
Key "w"
Type "w" Sleep 1s
Camera 0.3 0.4 1.6
Sleep 1.9s
Camera wide
Sleep 0.8s

Caption "At every stop, c shows the Nix command behind what you see"
Key "c"
Type "c" Sleep 1s
Camera 0.5 0.38 1.55
Sleep 2.4s
Camera wide
Sleep 0.8s
Escape Sleep 0.2s
Escape Sleep 0.3s

Caption "Where does a command come from? Search your system and all of nixpkgs"
Key "s"
Type "s" Sleep 0.3s
Type@100ms "pg_isready" Sleep 1s
Camera 0.24 0.30 2.0
Sleep 1.8s
Camera 0.74 0.27 2.0
Sleep 2s
Camera wide
Sleep 0.8s
Escape Sleep 0.3s

Caption "What did that update change? Compare any two generations"
Key "3"
Type "3" Sleep 0.8s
Down Sleep 0.3s
Down Sleep 0.3s
Down Sleep 0.4s
Key "d"
Type "d" Sleep 0.8s
Up Sleep 0.3s
Up Sleep 0.3s
Up Sleep 0.4s
Key "d"
Type "d" Sleep 1s
Camera 0.24 0.37 2.0
Sleep 2.6s
Camera wide
Sleep 0.8s
Escape Sleep 0.3s

Caption "What would an update bring? See it before you make it"
Up Sleep 0.2s
Up Sleep 0.2s
Up Sleep 0.2s
Up Sleep 0.3s
Enter Sleep 3s
Down Sleep 0.3s
Down Sleep 0.5s
Enter
Fast 16
Sleep 36s
Fast 1
Camera 0.24 0.55 1.8
Sleep 3.6s
Camera wide
Sleep 0.8s
Escape Sleep 0.3s

Caption "Where did my disk go? Every byte counted once, by what keeps it"
Key "4"
Type "4" Sleep 1s
Camera 0.24 0.35 1.9
Sleep 2.5s
Camera wide
Sleep 0.8s
Down Sleep 0.3s
Enter Sleep 0.6s

Caption "Clean up with care: see exactly what will run, before it does"
Key "x"
Type "x" Sleep 1s
Down Sleep 0.2s
Down Sleep 0.2s
Down Sleep 0.2s
Down Sleep 0.3s
Space Sleep 0.5s
Key "x"
Type "x" Sleep 0.8s
Camera 0.5 0.5 1.45
Sleep 3s
Camera wide
Sleep 0.8s
Escape Sleep 0.3s

Caption "And ? explains every page, with this machine's numbers"
Key "?"
Type "?" Sleep 1s
Camera 0.5 0.37 1.6
Sleep 3.0s
