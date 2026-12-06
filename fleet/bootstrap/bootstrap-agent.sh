#!/usr/bin/env bash
# Create (or repair) the unprivileged user agents run as, on this machine. Idempotent: run it again any
# time. DRAFT: written on 2026-12-06, not yet run on any machine (TODO.txt FL-BOOT-TEST).
#
#   sudo ./bootstrap-agent.sh [--user NAME] [--token-file FILE] [--owner-home DIR]
#
# What it does:    create the user (no password, no sudo/wheel/docker), its work directory, its git identity;
#                  log `gh` in with a bot token read from a file; refuse if your own home is readable by it.
# What it never does: copy anything from your home, read your keys, or put a token in argv, env or the repo.
# The token is per machine: make a fine-grained token for the bot, scoped to the repos it manages, name it
# after this machine, keep it in your password manager, and revoke just that one if the machine is lost.
set -euo pipefail

agent=agent
token_file=
owner_home=

while [ $# -gt 0 ]; do
  case $1 in
    --user) agent=$2; shift 2 ;;
    --token-file) token_file=$2; shift 2 ;;
    --owner-home) owner_home=$2; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

[ "$(id -u)" -eq 0 ] || { echo "run as root (sudo)" >&2; exit 1; }
[[ $agent =~ ^[a-z_][a-z0-9_-]{0,30}$ ]] || { echo "bad user name: $agent" >&2; exit 1; }

# The invoking human's home: the thing that must stay out of the agent's reach.
if [ -z "$owner_home" ]; then
  owner=${SUDO_USER:-}
  [ -n "$owner" ] && owner_home=$(getent passwd "$owner" | cut -d: -f6)
fi
[ -n "$owner_home" ] && [ -d "$owner_home" ] || { echo "cannot tell your home directory; pass --owner-home" >&2; exit 1; }

# 1. Your home must not be readable or traversable by others (the agent is "others").
mode=$(stat -c %a "$owner_home")
if [ "${mode: -1}" != 0 ]; then
  echo "refusing: $owner_home is mode $mode, so other users (including '$agent') can enter it." >&2
  echo "fix:      chmod 700 $owner_home        (then run this again)" >&2
  exit 1
fi

# 2. The user.
if ! id "$agent" >/dev/null 2>&1; then
  useradd --create-home --shell /bin/bash --comment "coding agents" "$agent"
fi
passwd -l "$agent" >/dev/null 2>&1 || true            # no password login
chmod 700 "$(getent passwd "$agent" | cut -d: -f6)"
for g in wheel sudo adm docker; do  # no privileged groups (video/input may be needed for nested-dwl runs: TODO FL-DISPLAY)
  if id -nG "$agent" | tr ' ' '\n' | grep -qx "$g"; then
    echo "refusing: '$agent' is in group '$g'; remove it (gpasswd -d $agent $g)" >&2; exit 1
  fi
done

home=$(getent passwd "$agent" | cut -d: -f6)
as_agent() { sudo -u "$agent" -H env -i HOME="$home" PATH=/usr/local/bin:/usr/bin:/bin "$@"; }

# 3. Directories and git identity (the identity is a label; the credential below is what GitHub trusts).
as_agent mkdir -p "$home/work" "$home/.config"
as_agent git config --global user.name  "${agent} (bot)"
as_agent git config --global user.email "${agent}@users.noreply.invalid"
as_agent git config --global init.defaultBranch main
as_agent git config --global pull.ff only

# 4. Credentials: read from a file, handed to gh on stdin. Never argv (visible in `ps`), never env.
if [ -n "$token_file" ]; then
  [ -r "$token_file" ] || { echo "cannot read $token_file" >&2; exit 1; }
  command -v gh >/dev/null || { echo "gh is not installed" >&2; exit 1; }
  sudo -u "$agent" -H env -i HOME="$home" PATH=/usr/local/bin:/usr/bin:/bin gh auth login --with-token < "$token_file"
  as_agent gh auth setup-git
  echo "gh is logged in as: $(as_agent gh api user --jq .login)"
  echo "now delete $token_file from wherever you put it, and keep the token only in your password manager."
else
  echo "no --token-file given: the user exists but cannot talk to GitHub yet."
fi

# 5. Tell the human what is still on them.
cat <<EOF

done. User '$agent', home $home, work dir $home/work.
Still manual: branch rules and CODEOWNERS per repo (README.md "Onboarding a repo"), and the build toolchain
(bootstrap/packages.txt). Check the isolation:  sudo -u $agent ls $owner_home   (must fail: Permission denied)
EOF
