#!/bin/sh
# Root part of the Regle deploy: web root owned by the invoking user, nginx vhost, reload.
#   sudo ./install-nginx.sh
set -eu
[ "$(id -u)" = 0 ] || { echo "run with sudo" >&2; exit 1; }
owner=${SUDO_USER:?run via sudo, not as a root login}
install -d -o "$owner" -g "$owner" /srv/http/regle
install -m 644 "$(dirname "$0")/regle.nginx.conf" /etc/nginx/sites-available/regle.loupax.com.conf
ln -sf /etc/nginx/sites-available/regle.loupax.com.conf /etc/nginx/sites-enabled/regle.loupax.com.conf
nginx -t
systemctl reload nginx
echo "regle vhost installed and nginx reloaded"
