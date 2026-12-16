#!/bin/sh
# User-level part of the Regle deploy. Run on the server as the owning user.
# Needs /srv/http/regle to exist and be writable (see README, "Deployment").
set -eu
d=$(dirname "$0")
mkdir -p "$HOME/.config/systemd/user"
cp "$d/regle-daily.service" "$d/regle-daily.timer" "$HOME/.config/systemd/user/"
systemctl --user daemon-reload
systemctl --user enable --now regle-daily.timer
systemctl --user start regle-daily.service   # build today's page now
systemctl --user list-timers regle-daily.timer
