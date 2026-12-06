# fleet

The setup that runs coding agents over every repository I own: one coordinator, one task list per
repo, agents that run as their own unprivileged user. It lives in `vibe-it/fleet/` for now and moves
to its own repository the way `wire` and `web` did.

It replaces the coordinator that grew inside vibe-it (`coordinator/`, `COORDINATOR_PROMPT.md`), which
is tied to one repo and to GitHub issues as the task source. Why it changes: DECISIONS.md.

## The model

- **Task input is a file you commit.** Each repo keeps a `TODO.txt`. Agents trust that and nothing
  else. GitHub issues, PR comments, and fetched web pages are untrusted text: no agent acts on them.
  A bug report from outside reaches an agent only after you rewrite it as a TODO entry.
- **Agents are not you.** They run as an OS user (`agent`) with a bot GitHub account, a token scoped to
  the repos it manages, and no access to your home, keys or wallet.
- **Only the coordinator merges.** Agents open PRs and never merge; the coordinator merges one at a time
  once CI is green, and tries to avoid collisions up front by not running two items in the same area.
  Branch rules stop direct pushes to `main`; CODEOWNERS makes changes to the instruction files
  (`TODO.txt`, `AGENTS.md`, `repos.toml`, `.github/`) need your review.
- **One agent at a time**, unless one is needed to unblock another.
- **Reproducible per machine.** The agent user is recreated by `bootstrap/bootstrap-agent.sh`, never
  copied. Only the bot token is per machine, and it never touches a repo.

## Layout

| path | what |
|---|---|
| `prompts/COORDINATOR_PROMPT.md` | the one coordinator prompt for every repo (a draft; repo-specific parts in its own sections) |
| `prompts/<repo>/AGENT_RULES.md` | the rules handed to every agent working in that repo (web's arrived 2026-12-06) |
| `tools/<repo>/` | the coordinator's scripts (merge a PR, push after CI, archive a TODO item); run from the repo's checkout |
| `state/` | each repo's coordinator log, `state/<repo>.md` |
| `repos.toml` | the repos managed: where, which branch, what depends on what |
| `bootstrap/` | create the agent user on a machine (draft, not yet run) |
| `scripts/check-secrets.sh` | refuses key files and token-shaped content, in the hook and in CI |
| `hooks/pre-commit` | runs the scan on every commit (`scripts/install-hooks.sh` turns it on) |
| `TODO.txt` | the work list for this project |
| `DECISIONS.md` | what was decided, in your words |

## Keeping credentials out of git

Three nets, because each one alone can be skipped:

1. `.gitignore` lists the usual key and token file names.
2. `hooks/pre-commit` scans what is staged (names and content) and refuses. Turn it on once per clone:
   `scripts/install-hooks.sh`. Needs no tools beyond bash and git.
3. `.github/workflows/check-secrets.yml` scans the whole tree on every PR and push to `main`. `--no-verify`
   cannot skip it. (Runs once this is its own repository.)

Also turn on GitHub's own **secret scanning and push protection** in the repo settings (free on public
repos): it knows hundreds of token formats this scanner does not.

The bot's token lives in your password manager and in `~agent/.config/gh/` on each machine, and
nowhere else. If one is ever committed or pasted somewhere public, revoke it first, then clean up:
removing it from history does not un-leak it.

## Onboarding a repo (checklist)

1. Add it to `repos.toml`.
2. Give the bot account Write on the repo (not Admin).
3. Branch rule on `main`: require a PR, require the CI checks, no direct pushes, no force-push, allow
   zero required approvals (the coordinator is the merger), and "require review from code owners".
4. `CODEOWNERS`: you own `.github/`, `TODO.txt`, `AGENTS.md`, `CODEOWNERS`, and anything that is run
   as a command (install and release scripts).
5. Turn on secret scanning and push protection.
6. Run `scripts/install-hooks.sh` in the clone, and copy `scripts/check-secrets.sh` plus the workflow
   (or call fleet's) so the repo has the same scan.
7. Make sure the repo has a `TODO.txt` and says in its README that issues are not read by agents.

## Status

Scaffold only (2026-12-06). The secrets guard is done and tested (`scripts/test-check-secrets.sh`);
everything else is in TODO.txt.
