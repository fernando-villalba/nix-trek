#!/usr/bin/env python3
"""Every link between the repo's documents leads somewhere.

For each Markdown file git tracks: every relative link must name a file or
folder that exists, and a link to a heading (`#…`) a heading that file has,
as GitHub spells its anchors. Paths written as code (`crates/…`, `docs/…`,
`scripts/…`, `.claude/…`, or a root document such as `README.md`) must
exist too, in Markdown and in Rust comments alike: they are how an agent
or a reader finds a file. A moved document breaks these silently
otherwise.

    scripts/check-docs.py
"""
import os
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
os.chdir(ROOT)

FENCE = re.compile(r"^\s*(```|~~~)")
# A link or an image: its text may wrap onto the next line, and its target
# may carry a title ("…").
LINK = re.compile(r"!?\[(?:[^\]]|\][^(\[])*?\]\(\s*<?([^)\s>]+)>?(?:\s+\"[^\"]*\")?\s*\)")
# A reference link's definition: `[name]: target`.
REFERENCE = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*<?(\S+?)>?(?:\s+\"[^\"]*\")?\s*$", re.M)
CODE_PATH = re.compile(r"`((?:crates|docs|scripts|\.claude)/[\w./-]+|[A-Z]+\.md)`")
# One of the root's documents, named bare.
ROOT_DOC = re.compile(r"(?<![\w/.-])([A-Z]{2,}\.md)\b")


def tracked(pattern):
    out = subprocess.run(["git", "ls-files", pattern], capture_output=True, text=True, check=True)
    return [f for f in out.stdout.split("\n") if f and os.path.exists(f)]


KNOWN = None


def known():
    """Every file git knows of (tracked, or new and not ignored), and every
    folder holding one: what a fresh checkout, CI's, will have."""
    global KNOWN
    if KNOWN is None:
        out = subprocess.run(
            ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
            capture_output=True, text=True, check=True,
        ).stdout.split("\n")
        KNOWN = set()
        for f in filter(None, out):
            parts = f.split("/")
            for i in range(1, len(parts) + 1):
                KNOWN.add("/".join(parts[:i]))
    return KNOWN


def ignored(path):
    """A place git ignores, made at run time (`.claude/worktrees/`): named
    in the docs, never in a checkout."""
    return subprocess.run(["git", "check-ignore", "-q", path]).returncode == 0


def exists(path):
    """In a fresh checkout too, spelt exactly so (a Mac's disk ignores case,
    GitHub doesn't); or a place git ignores, which only exists at run time."""
    path = os.path.normpath(path)
    if path == ".":
        return True
    if path.startswith(".."):
        return os.path.exists(path)
    if path not in known():
        return ignored(path)
    if not os.path.exists(path):
        return False
    here = "."
    for part in os.path.normpath(path).split(os.sep):
        if part in ("", ".", ".."):
            here = os.path.join(here, part)
            continue
        if part not in os.listdir(here):
            return False
        here = os.path.join(here, part)
    return True


def prose(text):
    """The text outside fenced code blocks and HTML comments, the rest blanked
    out so that offsets still give line numbers."""
    out, fenced = [], False
    for line in text.split("\n"):
        if FENCE.match(line):
            fenced = not fenced
            out.append("")
        else:
            out.append("" if fenced else line)
    text = "\n".join(out)
    return re.sub(r"<!--.*?-->", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)


def no_inline_code(text):
    """Inline code is shown as written, not followed: links in it don't count."""
    return re.sub(r"`[^`\n]*`", lambda m: " " * len(m.group(0)), text)


def slug(heading):
    """A heading's anchor, as GitHub makes it: markup gone, lower case,
    punctuation but - and _ dropped, spaces as -."""
    h = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", heading)  # a link's text
    h = re.sub(r"[`*~]|(?<!\w)_+|_+(?!\w)", "", h).strip().lower()
    h = "".join(c for c in h if c.isalnum() or c in "-_ ")
    return h.replace(" ", "-")


anchors = {}


def anchors_of(path):
    if path not in anchors:
        seen, found = {}, set()
        for line in prose(open(path, encoding="utf-8").read()).split("\n"):
            m = re.match(r"^#{1,6}\s+(.+?)\s*#*\s*$", line)
            if not m:
                continue
            s = slug(m.group(1))
            n = seen.get(s, 0)
            seen[s] = n + 1
            found.add(s if n == 0 else f"{s}-{n}")
        anchors[path] = found
    return anchors[path]


problems = []


def check_target(f, n, target):
    if re.match(r"[a-z][a-z0-9+.-]*:", target):
        return
    path, _, anchor = unquote(target).partition("#")
    dest = os.path.normpath(os.path.join(os.path.dirname(f), path)) if path else f
    if not exists(dest):
        problems.append(f"{f}:{n}: no such file: {target}")
    elif anchor and dest.endswith(".md") and anchor not in anchors_of(dest):
        problems.append(f"{f}:{n}: {dest} has no heading #{anchor}")


for f in tracked("*.md"):
    text = no_inline_code(prose(open(f, encoding="utf-8").read()))
    line_of = lambda at: text.count("\n", 0, at) + 1  # noqa: E731
    for m in LINK.finditer(text):
        check_target(f, line_of(m.start()), m.group(1))
    for m in REFERENCE.finditer(text):
        check_target(f, line_of(m.start()), m.group(1))
    for m in ROOT_DOC.finditer(text):
        if not exists(m.group(1)):
            problems.append(f"{f}:{line_of(m.start())}: no such document: {m.group(1)}")
    code = prose(open(f, encoding="utf-8").read())
    for m in CODE_PATH.finditer(code):
        if not exists(m.group(1).rstrip("/")):
            problems.append(f"{f}:{code.count(chr(10), 0, m.start()) + 1}: no such path: {m.group(1)}")

for f in tracked("*.rs"):
    for n, line in enumerate(open(f, encoding="utf-8").read().split("\n"), 1):
        # A comment: // at the start of the line or after a space, not a URL's.
        m = re.search(r"(?:^|\s)//(.*)", line)
        if not m:
            continue
        comment = m.group(1)
        for p in re.findall(r"\b((?:docs|scripts)/[\w./-]+\.\w+)", comment) + ROOT_DOC.findall(comment):
            if not exists(p):
                problems.append(f"{f}:{n}: no such path: {p}")

for p in problems:
    print(p)
sys.exit(1 if problems else 0)
