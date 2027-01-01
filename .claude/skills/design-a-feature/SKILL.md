---
name: design-a-feature
description: How to take a new feature or visible change in nix-trek from idea to merged — research, an ASCII mockup checked against docs/design/design.md's design rules, the user's approval, a branch, engine first, every face, before/after pictures, a fresh-agent review, then merge. Use this whenever the user asks for a new page, view, panel, visualisation, key or CLI command, asks "how could we show…", wants something redesigned, or says to build something "on a branch" or "get it right" — and before writing any code for a change people will see.
---

# Designing a feature

Most of the work that went back and forth in this repo was a design
argued in code: built, shown, rejected, rebuilt. The cheap place to get a
design right is a mockup in a message; the expensive place is a branch
the user has to build and run. And the user forgets nothing they've
already told you, so a mockup that breaks an agreed rule (a hierarchy
drawn flat, a colour borrowed from another meaning) costs trust as well
as time.

## 1. Understand the question

What question will the feature answer for the user, in one sentence?
nix-trek's pages each answer one ("why is this here?", "what would an
update take?"). If you can't say it, ask before drawing.

Read `docs/design/roadmap.md` first: the idea, or one like it, may be
there already, or dropped, with why. Look for prior art: how does Nix
answer it today (and what's wrong with that), and has another field
solved the same shape of problem (memory profilers solved "why is this
object alive", the same question as "why is this path here")? Say what
you borrowed.

## 2. Mock it up, against the rules

Draw it in a message as it would look, in a code block, at a realistic
width, with real names from the dev VM's store (`see-the-app` skill for
what's there). Before proposing a key, check it's free on that page:
`tui/keys.rs` builds every page's bar and `tui/help.rs` lists every key
(a cost page was once proposed on `c`, which is "the Nix commands" on
every page). Then check it against **`docs/design/design.md`'s "Design rules"** one by
one, and say which ones it touches:

- answer first; plain words;
- hierarchy as a staircase, never flat lines;
- shape for kind, colour for state, and it still works without colour;
- nothing blank at any size, words cut at a word;
- nothing left out that Nix would show;
- the same in the app, the CLI's text, piped lines and JSON;
- read-only until a key says otherwise, and every command shown first;
- within the speed budgets (`docs/design/design.md` section 11);
- leaves nothing behind it doesn't need (rule 12): name every file it
  writes, where, how big, why it's read again, and what removes it.

**Then a fresh reader, before the user sees it.** Give a fresh agent only
the drawing and `docs/design/design.md`'s design rules, not your reasoning, and ask:
(a) what does this screen tell you, in one sentence? (b) what does it do
with the worst real inputs: a name that matches many paths, nothing
found, the biggest closure, 60x16? Redraw if it gets (a) wrong or hedges,
or (b) finds a case the drawing doesn't handle. why --all's "as above"
and lettered steps, and a CLI form that broke on a name matching eight
paths, reached the user and were rejected; this catches that kind. It
won't catch taste: that's still the user's. If two drawings have been
rejected, the question in step 1 is wrong, not the drawing: restate it
before drawing a third.

**Size it, with the mockup.** The user decides whether a feature is worth
it now, later, or smaller, and can't without its cost: a "cost line on the
build page" grew, one reasonable step at a time, into a command, a page,
two paths through the engine and every face, roughly ten times what the
user had pictured, and they learned that only mid-build. Say:

- about how many lines, tests included, and which files and faces it
  touches (calibrate from a similar past change: `git log --stat`);
- what it adds that has to be kept up: a new page or key, a new command
  or JSON document, network or store access, states to handle (offline,
  nothing found, several matches);
- whether it makes nix-trek harder to understand for someone using it;
- a smaller version that would answer most of the question, with its size.

When the design grows while it's discussed, say the new size before
building, not after.

Explain it simply first (three sentences), then the mockup, its size,
then what it fixes. Offer one recommendation, not a menu. **Wait for the
user's approval before writing code.**

## 3. Build it on a branch

```sh
git switch -c <feature>   # the user tests it from this checkout
```

Tell the user the branch's name: they build from this checkout, so don't
switch branches under them while they're trying it.

Order of work, because the engine decides and the faces lay out:

1. **Engine** (`crates/trek-core`): the data and every decision, with unit
   tests on small graphs built like real ones (see `routes.rs`' tests).
2. **Check it against Nix** (`check-against-nix` skill) on the VM's store.
3. **CLI**: text, piped lines, `--json`, `docs/json.md`.
4. **App**: rows, keys, help page (`tui/help.rs`), the key bar
   (`tui/keys.rs`), the inspector where it applies.
5. **`docs/design/design.md`**: the decision and why, short and in present tense,
   written over what it replaces (no dates, no "until …"; a rejected
   design as one clause of why); add a design rule only if it's new and
   general.

## 4. Show it

- Pictures at every size and colour mode (`see-the-app` skill), before
  and after.
- A **fresh-agent review**: give a general-purpose agent the branch's
  diff (`git diff main...`) and `docs/design/design.md`'s design rules, and ask it to
  find what's wrong (bugs, rules broken, faces left behind, colour modes),
  without telling it what you think of it. It sees what you've stopped
  seeing: today's colour bugs were found this way. Fix what it finds, or
  say why not.
- Then the user: the pictures, what the review found and what you did,
  and how to try it (`git switch <feature>`, `nix run .#quick`).
- **Hand it over as a checklist to try:** `- [ ]` items, one per thing
  to look at, each with the exact command or keys to copy and what
  should happen (`--theme github-light` in a dark terminal: all light, no black
  gaps). Cover every surface it touches (the app, the CLI, piped, no
  colour, sizes), so nothing is missed and no command has to be looked
  up. The same when handing over anything to try (land-a-change).
- **Before they try it, commit the branch** (or at least `git add` new
  files) and run `nix build --no-link .#quick` yourself. A flake only sees
  files git knows about: cargo builds the folder and passes, while the
  user's `nix run` fails on a module it can't find.

## 5. Merge

Only when the user says so: squash the branch into one commit on `main`
with the whole story, following the `land-a-change` skill (full check,
CI). Delete the branch, and take the idea out of `docs/design/roadmap.md`
if it was there.

If the user drops the idea instead, add it to the roadmap's "Dropped, and
why" in a few lines, so it isn't proposed again.

## When the feature changes how a skill works

If the feature makes a skill out of date (a new snapshot key, a new page
the demo should show), update the skill in the same branch.
