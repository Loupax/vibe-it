#!/usr/bin/env bash
# Point this clone's core.hooksPath at fleet/hooks, so every commit (yours and agents') is scanned.
# Run once per clone, and once per machine the agent user works on. Idempotent.
set -euo pipefail
dir=$(cd "$(dirname "$0")/.." && pwd)
top=$(git -C "$dir" rev-parse --show-toplevel)
rel=${dir#"$top"}; rel=${rel#/}
hooks=${rel:+$rel/}hooks
chmod +x "$dir/hooks/pre-commit" "$dir/scripts/check-secrets.sh"
git -C "$top" config core.hooksPath "$hooks"
echo "core.hooksPath = $hooks (in $top)"
