# A clip for the README's "The app": an update's preview, before making
# it. Nix works it out for real, so the wait plays faster. Its command is in
# the record-demo skill.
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
Type "3" Sleep 0.6s
Up Sleep 0.2s
Up Sleep 0.2s
Up Sleep 0.2s
Up Sleep 0.3s
Enter Sleep 2s
Caption "What would an update bring? See it before you make it"
Camera wide
Show
Sleep 0.8s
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
