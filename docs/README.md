# nix-trek's documentation

Start with the [README](../README.md): what nix-trek is, and how to run
it. What changed in each release is in the [changelog](../CHANGELOG.md).

## Using it

| Document | What's in it |
|---|---|
| [guide.md](guide.md) | Every page, key and command; scripts and `--json`; settings; what goes over the network |
| [install.md](install.md) | Every way to install it, the binary cache, the newest commit, and what works on which system |
| [faq.md](faq.md) | Questions people ask: root, hidden roots, flakes and Home Manager, why its number differs from `du` |
| [benchmarks.md](benchmarks.md) | How fast it opens and how much memory it holds, against nix-tree, nix-tree-rs and Nix's own commands |
| [json.md](json.md) | The JSON contract: every command's `--json` document and piped columns, field by field, for scripts, agents and widgets |
| [SECURITY.md](../SECURITY.md) | What a cleanup runs, exactly, and how to report a security problem |

## Working on it

For people changing nix-trek. Start with [CONTRIBUTING.md](../CONTRIBUTING.md).

| Document | What's in it |
|---|---|
| [design/design.md](design/design.md) | The product as it is now, and why: what every screen answers, what every size means, the layout, the commands, the performance budgets |
| [design/architecture.md](design/architecture.md) | The ideas the code rests on, and where each part lives |
| [design/roadmap.md](design/roadmap.md) | What might come next, the questions still open, and the ideas dropped, with why |
| [demo/](demo/) | The tapes the README's demo is recorded from |
| [AI.md](../AI.md) | How nix-trek is built, with AI, and what that means for contributions |
