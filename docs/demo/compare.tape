# A clip for the README's "The app": comparing two generations. Its command is
# in the record-demo skill.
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
Type "3" Sleep 1s
Caption "What did that update change? Compare any two generations"
Camera wide
Show
Sleep 0.8s
Down Sleep 0.3s
Down Sleep 0.3s
Down Sleep 0.4s
Key "d"
Type "d" Sleep 0.6s
Up Sleep 0.3s
Up Sleep 0.3s
Up Sleep 0.4s
Key "d"
Type "d" Sleep 1s
Camera 0.24 0.37 2.0
Sleep 3s
Camera wide
Sleep 0.8s
