#!/usr/bin/env bash
# Refuse to let credentials into git.
#
#   check-secrets.sh --staged   what is staged (the pre-commit hook)   [default]
#   check-secrets.sh --all      every tracked or untracked-but-not-ignored file (CI, manual audit)
#
# Two checks: a file NAME that looks like a key or credential store, and file CONTENT that looks like
# a private key or a known token format. Exit 1 on any hit, naming file and rule but never printing
# the matched text (the output ends up in logs).
#
# The patterns below are written so that this file does not match itself (`[-]{5}` instead of five
# dashes, and so on); keep it that way, or --all fails on this script.
#
# Deliberately narrow: only formats with an unmistakable shape. A generic "looks like a password"
# rule would cry wolf, and a hook that cries wolf gets bypassed with --no-verify.
set -euo pipefail

mode=--staged
case "${1:-}" in
  ""|--staged) mode=--staged ;;
  --all) mode=--all ;;
  *) echo "usage: $0 [--staged|--all]" >&2; exit 2 ;;
esac

# File names that must never be committed. Matched against the basename, case-insensitively.
# `.pub` public keys and `.example`/`.sample` templates are allowed (see the allow rule below).
name_re='^(id_(rsa|dsa|ecdsa|ed25519)(_[a-z0-9_-]+)?|identity|\.env(\..+)?|\.netrc|\.git-credentials|\.npmrc|\.pypirc|\.pgpass|hosts\.yml|credentials(\.[a-z]+)?|secrets?(\.[a-z]+)?|.*\.(pem|key|p12|pfx|jks|keystore|kdbx|gpg|asc|ovpn)|wallet\.dat|.*\.(token|secret)|token(\.txt)?|.*seed.*phrase.*|.*mnemonic.*)$'
allow_re='\.(pub|example|sample|template)$'

# Content patterns (extended regex, grep -E).
content_rules=(
  'private key block|[-]{5}BEGIN [A-Z0-9 ]*PRIVATE KEY( BLOCK)?[-]{5}'
  'GitHub token|gh[pousr]_[A-Za-z0-9]{36,}'
  'GitHub fine-grained token|github_pat_[A-Za-z0-9_]{50,}'
  'Anthropic API key|sk-ant-[A-Za-z0-9_-]{20,}'
  'OpenAI-style API key|sk-[A-Za-z0-9]{40,}'
  'AWS access key id|(AKIA|ASIA)[0-9A-Z]{16}'
  'Slack token|xox[abposr]-[A-Za-z0-9-]{10,}'
  'Google API key|AIza[0-9A-Za-z_-]{35}'
  'credentials in a URL|[a-z][a-z0-9+.-]*://[^/[:space:]:@]+:[^/[:space:]@]{6,}@[^/[:space:]]+'
)

combined_re=$(printf '%s\n' "${content_rules[@]}" | sed 's/^[^|]*|//' | paste -sd'|' -)

top=$(git rev-parse --show-toplevel)
cd "$top"

bad=0
report() { printf 'check-secrets: %s: %s\n' "$1" "$2" >&2; bad=1; }

# The files in scope, NUL-separated. Staged mode checks the index; --all checks the working tree.
if [ "$mode" = --staged ]; then
  mapfile -d '' files < <(git diff --cached --name-only --diff-filter=ACMR -z)
  grep_scope=(--cached)
else
  mapfile -d '' files < <(git ls-files -z --cached --others --exclude-standard)
  grep_scope=(--untracked)
fi
[ "${#files[@]}" -gt 0 ] || exit 0

# 1. File names (bash regex, no process per file).
for f in "${files[@]}"; do
  lower=${f##*/}; lower=${lower,,}
  if [[ $lower =~ $name_re && ! $lower =~ $allow_re ]]; then
    report "$f" "file name looks like a key or credential store"
  fi
done

# 2. Content: one git grep over everything (staged mode reads the index, not the working tree, since
#    they can differ). Then, per hit only, find out which rule fired.
mapfile -d '' hits < <(git grep -aEzl "${grep_scope[@]}" -e "$combined_re" -- "${files[@]}" || true)
for f in "${hits[@]}"; do
  for rule in "${content_rules[@]}"; do
    if git grep -aEq "${grep_scope[@]}" -e "${rule#*|}" -- "$f"; then
      report "$f" "content looks like: ${rule%%|*}"
    fi
  done
done

if [ "$bad" -ne 0 ]; then
  cat >&2 <<'EOF'

check-secrets: refusing. Credentials never go in git, not even briefly (history is forever).
  - If it is a real secret: remove it from the index (git rm --cached <file>), keep it outside the
    repo, and if it was ever pushed, treat it as leaked and revoke it.
  - If it is a harmless false positive: rename or reshape the file; only if that is impossible,
    narrow the rule in fleet/scripts/check-secrets.sh in a reviewed change. Do not use --no-verify.
EOF
  exit 1
fi
