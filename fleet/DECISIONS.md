# Decisions

## 2026-12-06: no GitHub issues as task input

wire and web moved to their own repositories. User: "I'm not sure github issues are safe in the long
run because users can do prompt injection there. I'm thinking of each repo maintaining its own
TODO.txt file, having a single agent assigning the todos and merging the PRs as we did before."
And: "I like the process of refining the tasks, but a public repo means that everyone can attempt
prompt injection."

- Each repo's `TODO.txt` is the only task input agents trust. Issues, PR text and fetched pages are
  untrusted data. The refining conversation happens with the user, in the coordinator session; its
  outcome goes into the TODO entry (and into `todo/<id>.md` when it is long).
- A label only the owner can set is not a trust signal: the issue can be edited after labeling, and an
  agent that holds the user's token can label as the user. So no issue path is machine-readable.

## 2026-12-06: agents are a separate identity

The agent used the user's own account, so a hijacked agent could act as the user. User: "I think it's
best to have a separate user as this can protect from exposing credentials or even my wallet from my
own account."

- A separate OS user on each machine, and a separate bot GitHub account with Write (never Admin) on
  the repos it manages, using a fine-grained token.

## 2026-12-06: agents merge their own PRs

User: "I'd like to have the option for agents to merge their own PRs".

- Superseded the same day, see "only the coordinator merges" below. What stays: the gate is GitHub's, not
  the agent's (protected `main`, required CI).
- The instruction files (`TODO.txt`, `AGENTS.md`, `repos.toml`, `.github/`, `CODEOWNERS`) need the
  user's review via CODEOWNERS. Otherwise an injected agent could rewrite its own instructions and
  every later agent would read them as trusted.

## 2026-12-06: the agent user is recreated, not copied

User: "I need a way to copy this user across machines though. Don't want to restrict my setup on a
single computer."

- A bootstrap script in this repo makes the same user on any machine. Copying a home directory would
  spread the bot's credentials and stale state. The token is per machine, so one lost machine means
  revoking one token.
- Script first, container later if wanted: the nested-dwl screenshot runs need display access, which
  is easy for a user and fiddly for a container.

## 2026-12-06: credentials never enter the repo

User: "Make sure we don't accidentally add private keys to the repo."

- `.gitignore`, a pre-commit scan, and a CI scan (any one can be bypassed; all three together are hard
  to). The scan is narrow on purpose (key files, key blocks, known token shapes): a noisy hook gets
  skipped with `--no-verify`.
- Also GitHub secret scanning and push protection on every repo.

## 2026-12-06: name and place

Built as `vibe-it/fleet/` first, to be moved to its own repository the way wire and web were. User:
"create a vibe-it project just for this. We'll move it on its own in the same way as we did with wire
and web." Called `fleet` so it is not confused with the existing `coordinator/`.

## 2026-12-06: fleet owns the coordinator prompts

User: "do you think fleet should also own the coordinator_prompts for the projects? I think it should"

- The coordinator prompts live in fleet. (Revised below: for now one prompt, not one per repo.) A prompt inside the project it governs can be rewritten by an agent working
  there, then merged, and every later agent would trust it. In fleet, only a reviewed change to fleet
  alters it.
- Each repo keeps what the project is and what to do next: `README.md`, `DECISIONS.md`, `TODO.txt`
  and, if needed, an `AGENTS.md` with code conventions. Those still need CODEOWNERS review.

## 2026-12-06: one coordinator prompt for now

User: "I suppose we could have a single coordinator prompt in fleet for now"

- `prompts/COORDINATOR_PROMPT.md` covers every repo, with a section at the end per repo for what is
  specific to it (web's came from its old prompt). Per-repo prompts and a `common.md` can come back
  if one prompt grows unwieldy. `prompts/<repo>/AGENT_RULES.md` stays per repo: web's rules name its
  commands and limits and would mislead an agent in wire.
- It is a draft: the user reads it before it governs anything. It drops the GitHub-issues section
  (superseded by "no GitHub issues as task input") and says one agent at a time, as in the README.

## 2026-12-06: only the coordinator merges

User: "Only the coordinator should merge PRs, the subagens might be too simple for this and the
coordinator can make a best effort to avoid collisions in the first place"

- Subagents open PRs and never merge. The coordinator merges, one PR at a time, through `merge_pr.sh`.
  This replaces "agents merge their own PRs" for fleet (the 2026-11-17 setting that allowed it in vibe-it
  is not carried over).
- Collisions are avoided at assignment time, not repaired at merge time: one agent at a time, never two
  items in the same area, and look at the files open PRs touch before assigning the next item.
