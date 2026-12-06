#!/usr/bin/env bash
# Tests for check-secrets.sh, in a throwaway git repo. Fake secrets are assembled at run time so this
# file contains none.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
check="$here/check-secrets.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q .
git config user.email t@example.invalid; git config user.name t

pass=0; fail=0
expect() { # expect <blocked|allowed> <description>  (checks the staged state)
  local want=$1 what=$2 rc=0
  "$check" --staged >/dev/null 2>&1 || rc=$?
  if { [ "$want" = blocked ] && [ "$rc" -eq 1 ]; } || { [ "$want" = allowed ] && [ "$rc" -eq 0 ]; }; then
    pass=$((pass+1))
  else
    fail=$((fail+1)); echo "FAIL: $what (wanted $want, exit $rc)"
  fi
  git reset -q; rm -f -- ./* ./.[!.]* 2>/dev/null || true
}
dashes=$(printf -- '-----')

printf 'hello\n' > a.txt; git add a.txt;                                  expect allowed "plain file"
printf 'x\n' > id_ed25519; git add id_ed25519;                            expect blocked "ssh private key name"
printf 'x\n' > id_ed25519.pub; git add id_ed25519.pub;                    expect allowed "ssh public key"
printf 'x\n' > .env; git add .env;                                        expect blocked ".env"
printf 'x\n' > .env.example; git add .env.example;                        expect allowed ".env.example"
printf 'x\n' > server.PEM; git add server.PEM;                            expect blocked "pem, any case"
printf 'x\n' > hosts.yml; git add hosts.yml;                              expect blocked "gh hosts.yml"
printf 'x\n' > bot.token; git add bot.token;                              expect blocked "token file"
printf '%sBEGIN OPENSSH PRIVATE KEY%s\nabc\n' "$dashes" "$dashes" > notes.md; git add notes.md
                                                                          expect blocked "key block in a text file"
printf 'key: %s%s\n' 'ghp_' 'abcdefghijklmnopqrstuvwxyz0123456789' > c.yml; git add c.yml
                                                                          expect blocked "classic GitHub token"
printf 'key: %s%s\n' 'github_pat_' "$(printf 'A%.0s' $(seq 1 60))" > c.yml; git add c.yml
                                                                          expect blocked "fine-grained token"
printf 'k=%s%s\n' 'sk-ant-' 'abcdefghijklmnopqrstuvwxyz' > c.env.txt; git add c.env.txt
                                                                          expect blocked "Anthropic key"
printf 'remote = https://%s:%s@example.com/x.git\n' bot hunter2hunter2 > c.txt; git add c.txt
                                                                          expect blocked "credentials in URL"
printf 'see https://example.com/path and ghp_ prefix\n' > c.txt; git add c.txt
                                                                          expect allowed "prose mentioning prefixes"

# Staged content is what counts, not the working tree.
printf 'clean\n' > d.txt; git add d.txt
printf '%sBEGIN RSA PRIVATE KEY%s\n' "$dashes" "$dashes" > d.txt
expect allowed "staged copy clean even if working tree is not"

# --all mode sees untracked files.
printf 'x\n' > id_rsa
rc=0; "$check" --all >/dev/null 2>&1 || rc=$?
if [ "$rc" -eq 1 ]; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL: --all missed an untracked key"; fi

echo "check-secrets tests: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
