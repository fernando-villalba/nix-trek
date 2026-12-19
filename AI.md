# How nix-trek is built

nix-trek is written with AI. Every commit was made with Claude, and I
direct it. The research, the design, the architecture, the UX, and
feedback on every change are mine. Whatever is good or bad about it is
my responsibility, not the tool's.

## Why I build it this way

- **It's a tool, and most developers use one now.** I understand the
  animosity and the fear around AI, but I think working without it is a
  handicap, and it will only be used more from here. Building this way
  from the start keeps the project ready for that.
- **It's faster.** Even if you write code better than a model does,
  explaining your reasoning to one gets you the result you want much
  faster, so there's little point writing it by hand.
- **Used well, it makes fewer mistakes than people do.** "Used well"
  matters: every change has tests that fail without it, the numbers are
  checked against Nix's own commands on a real store, and fresh reviews
  read the code looking for what's wrong.

## Why the commits don't say "Co-authored-by: Claude"

Every commit would carry it, and I'm not hiding anything: `CLAUDE.md`,
the skills in `.claude/skills/` and this file are all in the repo. You
can assume every commit was made with AI, the same way you'd assume it
was made with an editor.

I also don't want every commit to be an ad for Claude. A co-author line
on each one is free advertising for the company that makes the tool,
which I doubt is what people who ask for the line want either.

And I don't think the line would be accurate. What's in each commit
comes from hundreds of decisions I made, and I answer for them. I see
Claude as the tool I made them with, not their author.

## The factory

A lot of this repository is a kind of development factory: instructions
(`CLAUDE.md`) and skills (`.claude/skills/`) that let an AI agent build
and change nix-trek safely and well, such as how to land a change, how
to prove a number against Nix, and how to look at the app before
showing it. My work goes into improving that factory, into the design
and architecture decisions, and into continuous feedback on the app.

## Contributing with AI

AI-assisted contributions are encouraged over hand-written ones,
because the factory here can check them: an agent working from
`CLAUDE.md` and the skills runs the same tests, checks and reviews as
every change in this repo. Hand-written contributions are welcome too.

The big caveat: I'm not asking for automated AI slop. I want to see
judicious thinking behind every contribution, so think it through,
verify it, and make sure it's well written and makes sense before you
send it. The same goes for issues.

Either way, you answer for what you submit: it needs to pass
`scripts/check.sh` and follow [CONTRIBUTING.md](CONTRIBUTING.md).
