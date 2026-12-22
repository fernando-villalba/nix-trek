---
name: cut-a-release
description: How to cut a nix-trek release — gather what changed since the last tag, pick the version (0.x semver), write the CHANGELOG entry (breaking changes, features, improvements, bug fixes), audit every doc against the code, then let scripts/release.sh set the version, run every check, commit and tag locally, and stop for the user before anything is pushed. Use this whenever the user says "release", "cut a release", "tag a version", "bump the version", "prepare the changelog" or "ship 0.x", or asks what has changed since the last release.
---

# Cutting a release

A release is a tag on a green main: no release branches, no binaries (Nix
builds from the tagged source; nixpkgs' Hydra serves the binaries once
it's packaged). The judgement is here; the mechanics are
`scripts/release.sh`. Nothing is pushed until the user says so.

## 1. What changed

```sh
last=$(git describe --tags --abbrev=0)      # none before 0.1.0
git log --reverse --format='%h %s' "$last"..HEAD
```

Read the bodies, not only the subjects (`git show --stat <sha>`, and the
diff where the body doesn't settle it): this repo's bodies say what was
wrong, why and what changed, which is most of an entry. Leave out what a
user never sees: tests, skills, scripts, refactors, CI, typo fixes in
`docs/design/design.md`. Git keeps those.

## 2. The version

nix-trek stays on 0.x until the user says otherwise.

- **Patch (0.1.1)**: only fixes and improvements to what's there.
- **Minor (0.2.0)**: a user can do something new (a page, a command, a
  flag, a key, a question answered), or anything breaks: a flag, a
  command or a JSON field renamed or removed (that also bumps JSON's
  `schema`), output a script reads changed.

The test: "can a user do something they couldn't?" or "could a script
that worked stop working?" Either means minor.

## 3. The entry

At the top of CHANGELOG.md, under its header:

```markdown
## [0.2.0] - 2027-01-20

One or two sentences: what this release is about, for someone deciding
whether to update.

### Breaking changes
- **`--older-than` takes days:** `30d`, not `30`. Scripts passing a bare number get a usage error.

### Features
- **Bold label:** what a user can now do, in their words.

### Improvements
- **Bold label:** what works better than it did (faster, clearer, more
  exact, handles more setups).

### Bug fixes
- **Bold label:** what was wrong, as the user saw it, and that it's right
  now.
```

- **Improvement or fix?** A fix means it was *wrong*: a wrong number, a
  crash, a missing answer, something said that wasn't true. An
  improvement means it was right and is now better. A reader uses this to
  know whether they were affected.
- Leave out empty sections. One line per change a user would notice;
  several commits that are one change are one line.
- Say it as the app does (the words on screen), not as the code does. No
  hashes, no file names, unless the change is about a file the user
  touches (`config.toml`).
- No stats line.

## 4. The docs, against the code

Before tagging, every doc must be true of the code being tagged:

- **For each change in the entry**: README and `docs/guide.md` (the
  pages, keys and commands), `docs/faq.md`, `docs/install.md`,
  `docs/json.md` (every new or changed field, its null or
  absent rule, piped kinds), `nix-trek --help`, `docs/design/design.md`,
  `docs/design/architecture.md`, and `docs/design/roadmap.md` (an idea
  now built comes out).
- **A full pass anyway**, since docs drift without a change to blame: rg
  every command, flag, key, field and path a doc names; read README as a
  newcomer would. Two fresh agents reading `docs/json.md`, and
  `design.md` and `architecture.md`, against the code find what you'd
  skim past; brief them with the file, what to check, and "report,
  don't edit".
- **The demo**: if a page it visits looks different, re-record it (the
  `record-demo` skill).
- **The numbers** (`docs/benchmarks.md`, and the README's "fast" line):
  if the engine changed, rerun the benchmark on a
  quiet machine (the VM shares the Mac's CPU, so a build on the Mac slows
  it by half).

Land those fixes as ordinary commits (`land-a-change`). Push them first,
unless they name the new tag (the install lines in README and
`docs/install.md`): those wait and go
out with it, so no doc points at a tag that isn't there yet.

## 5. The script, then the user

```sh
scripts/release.sh 0.2.0
```

It refuses unless main is on top of origin/main and only CHANGELOG.md is
changed,
then sets the version (Cargo.toml, the crates' dependency, Cargo.lock,
the install lines in README and `docs/install.md`), runs the full `scripts/check.sh`, commits
"Release: 0.2.0" with the entry as its body, and makes the annotated tag.
It pushes nothing.

Show the user the entry and the commit, then stop. On their word:

```sh
git push origin main v0.2.0
scripts/release.sh --notes 0.2.0 | gh release create v0.2.0 --title "nix-trek 0.2.0" --notes-file -
```

Watch CI on the release commit as for any push. If something is wrong
before the push: `git tag -d v0.2.0 && git reset --hard origin/main`
(the script's commit is the only one), fix, run it again. After the push,
don't move a tag: fix forward with a patch release.

## After it's out

- nixpkgs (once nix-trek is packaged there): r-ryantm opens the version
  bump from the GitHub release; the user approves it as maintainer.
  If its PR goes red, or the package itself must change, fix it in
  `target/nixpkgs` (the PR branch's checkout), run `ci/nixpkgs-vet.sh
  master` and build it in the VM before pushing, and push to the `fork`
  remote: `origin` is NixOS/nixpkgs.
