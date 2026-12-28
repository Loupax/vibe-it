#!/bin/sh
# Summarize the Regle beacon log: games, win rate and probes used, per jammer count.
#   metrics.sh [puzzle-id-or-empty] [logfile]
set -eu
id=${1:-}
log=${2:-/var/log/nginx/regle-metrics.log}
awk -v id="$id" '
id != "" && $3 != id { next }
$2 == "start" { s[$4]++; next }
$2 == "end" {
  j = $4; n[j]++
  if ($6 == "1") { w[j]++; tw[j] += $7; if ($8 == "lock") lw[j]++ }
  if ($8 == "lock") lk[j]++
  if ($7 >= 1 && $7 <= 8) tc[j, $7]++
}
END {
  printf "%-4s %7s %7s %7s %6s %6s %7s %10s %9s\n", "jam", "starts", "ends", "done%", "wins", "losses", "win%", "avg_probes", "lockin%"
  for (j in n) {
    printf "%-4s %7d %7d %6.0f%% %6d %6d %6.0f%% %10.2f %8.0f%%\n", j, s[j], n[j],
      s[j] ? 100*n[j]/s[j] : 0, w[j], n[j]-w[j], 100*w[j]/n[j], w[j] ? tw[j]/w[j] : 0, 100*lk[j]/n[j]
  }
  print ""
  print "probes used at game end (all outcomes), by jammer count:"
  for (j in n) { printf "j=%s:", j; for (t = 1; t <= 8; t++) printf " %d:%d", t, tc[j, t]; print "" }
}' "$log"
