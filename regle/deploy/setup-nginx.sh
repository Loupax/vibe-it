#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
usage: setup-nginx.sh [options]

Set up nginx to serve Regle Jam's daily index.html, either as a system-wide
nginx site (root/sudo) or as an unprivileged user-level nginx service.
Can be run locally on the server or remotely from your machine via --ssh.

options:
  --ssh <dest>          Run this script on a remote host via SSH (e.g. user@host)
  --scope <user|system> Install scope (default: system if root, otherwise user)
  --server-name <name>  nginx server_name (default: _)
  --port <port>         Listen port (default: 80 for system, 8080 for user)
  --web-root <dir>      Directory holding index.html
                        (default: /var/www/regle for system,
                                  ~/.local/share/regle/www for user)
  --owner <user>        (system scope) Owner of --web-root so a non-root timer
                        can write index.html (e.g. --owner deploy)
  --site-name <name>    Config / unit name prefix (default: regle)
  --dry-run             Print generated config(s) and exit without making changes
  -h, --help            Show this help

examples:
  # System-wide nginx on a remote server (serving port 80, writable by user 'regle'):
  ./deploy/setup-nginx.sh --ssh admin@server --scope system --server-name regle.example.com --owner regle

  # Unprivileged user-level nginx on a remote server (no root required, port 8080):
  ./deploy/setup-nginx.sh --ssh regle@server --scope user --port 8080
EOF
}

SSH_TARGET=""
SCOPE=""
SERVER_NAME="_"
PORT=""
WEB_ROOT=""
OWNER=""
SITE_NAME="regle"
DRY_RUN=0
PASSTHROUGH=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ssh)
      SSH_TARGET="${2:?missing value for --ssh}"
      shift 2
      ;;
    --scope)
      SCOPE="${2:?missing value for --scope}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --server-name)
      SERVER_NAME="${2:?missing value for --server-name}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --port)
      PORT="${2:?missing value for --port}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --web-root)
      WEB_ROOT="${2:?missing value for --web-root}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --owner)
      OWNER="${2:?missing value for --owner}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --site-name)
      SITE_NAME="${2:?missing value for --site-name}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --dry-run)
      DRY_RUN=1
      PASSTHROUGH+=("$1")
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

# Self-transport over SSH (keeps stdin attached to TTY so sudo prompts work).
if [[ -n "$SSH_TARGET" ]]; then
  SCRIPT_B64="$(base64 < "$0" | tr -d '\n')"
  QUOTED_ARGS=""
  for a in "${PASSTHROUGH[@]}"; do
    QUOTED_ARGS+=" $(printf '%q' "$a")"
  done
  SSH_OPTS=()
  if [[ -t 0 ]]; then
    SSH_OPTS+=("-t")
  fi
  exec ssh "${SSH_OPTS[@]}" "$SSH_TARGET" \
    "bash -c 'tmp=\$(mktemp /tmp/regle-setup-nginx.XXXXXX); trap \"rm -f \\\"\$tmp\\\"\" EXIT; printf %s \"\$1\" | base64 -d > \"\$tmp\"; chmod 700 \"\$tmp\"; shift; \"\$tmp\" \"\$@\"' _ $(printf '%q' "$SCRIPT_B64")${QUOTED_ARGS}"
fi

if [[ -z "$SCOPE" ]]; then
  if [[ "$EUID" -eq 0 ]]; then
    SCOPE="system"
  else
    SCOPE="user"
  fi
fi

if [[ "$SCOPE" != "user" && "$SCOPE" != "system" ]]; then
  echo "error: --scope must be 'user' or 'system'" >&2
  exit 2
fi

XDG_DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
XDG_CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
XDG_STATE="${XDG_STATE_HOME:-$HOME/.local/state}"

if [[ "$SCOPE" == "system" ]]; then
  PORT="${PORT:-80}"
  WEB_ROOT="${WEB_ROOT:-/var/www/$SITE_NAME}"
else
  PORT="${PORT:-8080}"
  WEB_ROOT="${WEB_ROOT:-$XDG_DATA/$SITE_NAME/www}"
fi
case "$WEB_ROOT" in
  "~")   WEB_ROOT="$HOME" ;;
  "~/"*) WEB_ROOT="$HOME/${WEB_ROOT#~/}" ;;
esac

find_nginx() {
  if command -v nginx >/dev/null 2>&1; then
    command -v nginx
  elif [[ -x /usr/sbin/nginx ]]; then
    echo /usr/sbin/nginx
  elif [[ -x /sbin/nginx ]]; then
    echo /sbin/nginx
  else
    return 1
  fi
}

render_server_block() {
  cat <<EOF
server {
    listen ${PORT};
    listen [::]:${PORT};
    server_name ${SERVER_NAME};

    root ${WEB_ROOT};
    index index.html;

    gzip on;
    gzip_types text/html text/css application/javascript;

    # Never serve a stale yesterday puzzle from browser cache
    location = / {
        add_header Cache-Control "no-cache, must-revalidate" always;
        try_files /index.html =404;
    }

    location = /index.html {
        add_header Cache-Control "no-cache, must-revalidate" always;
    }

    location / {
        try_files \$uri \$uri/ =404;
    }
}
EOF
}

if [[ "$SCOPE" == "system" ]]; then
  SUDO=()
  if [[ "$EUID" -ne 0 ]]; then
    SUDO=(sudo)
  fi

  SERVER_BLOCK="$(render_server_block)"

  if [[ -d /etc/nginx/sites-available && -d /etc/nginx/sites-enabled ]]; then
    CONF_PATH="/etc/nginx/sites-available/${SITE_NAME}.conf"
    LINK_PATH="/etc/nginx/sites-enabled/${SITE_NAME}.conf"
  else
    CONF_PATH="/etc/nginx/conf.d/${SITE_NAME}.conf"
    LINK_PATH=""
  fi

  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "# [dry-run] scope=system conf=${CONF_PATH} web_root=${WEB_ROOT}"
    printf '%s\n' "$SERVER_BLOCK"
    exit 0
  fi

  NGINX_BIN="$(find_nginx)" || {
    echo "error: nginx not found. Install nginx first (e.g. pacman -S nginx or apt install nginx)." >&2
    exit 1
  }

  "${SUDO[@]}" mkdir -p "$WEB_ROOT" "$(dirname "$CONF_PATH")"
  if [[ -n "$OWNER" ]]; then
    "${SUDO[@]}" chown "$OWNER" "$WEB_ROOT"
  fi
  "${SUDO[@]}" chmod 755 "$WEB_ROOT"

  printf '%s\n' "$SERVER_BLOCK" | "${SUDO[@]}" tee "$CONF_PATH" >/dev/null
  if [[ -n "$LINK_PATH" ]]; then
    "${SUDO[@]}" ln -sfn "$CONF_PATH" "$LINK_PATH"
  fi

  # Arch Linux's stock /etc/nginx/nginx.conf does not always include conf.d/*.conf.
  if [[ -z "$LINK_PATH" && -f /etc/nginx/nginx.conf ]] && ! grep -Eq 'include[[:space:]]+.*conf\.d/' /etc/nginx/nginx.conf; then
    cat >&2 <<'EOF'
warning: /etc/nginx/nginx.conf does not appear to include conf.d/*.conf.
Add this line inside the http { ... } block of /etc/nginx/nginx.conf:
    include conf.d/*.conf;
EOF
  fi

  "${SUDO[@]}" "$NGINX_BIN" -t
  if command -v systemctl >/dev/null 2>&1; then
    if "${SUDO[@]}" systemctl is-active --quiet nginx; then
      "${SUDO[@]}" systemctl reload nginx
    else
      "${SUDO[@]}" systemctl enable --now nginx
    fi
  else
    echo "note: systemctl not found; reload nginx manually." >&2
  fi

  echo "nginx (system) configured:"
  echo "  config:   $CONF_PATH"
  echo "  web root: $WEB_ROOT"
  echo "  listen:   $SERVER_NAME:$PORT"
  exit 0
fi

# ================= USER SCOPE (no root required) =================
CONF_DIR="$XDG_CONFIG/$SITE_NAME/nginx"
STATE_DIR="$XDG_STATE/$SITE_NAME/nginx"
UNIT_DIR="$XDG_CONFIG/systemd/user"
CONF_PATH="$CONF_DIR/nginx.conf"
UNIT_PATH="$UNIT_DIR/${SITE_NAME}-nginx.service"

if [[ -f /etc/nginx/mime.types ]]; then
  MIME_DIRECTIVE="include /etc/nginx/mime.types;"
else
  MIME_DIRECTIVE="types { text/html html htm; text/css css; application/javascript js; }"
fi

NGINX_BIN="$(find_nginx || echo /usr/sbin/nginx)"

USER_NGINX_CONF="$(cat <<EOF
worker_processes auto;
pid ${STATE_DIR}/nginx.pid;
error_log ${STATE_DIR}/error.log warn;

events {
    worker_connections 256;
}

http {
    ${MIME_DIRECTIVE}
    default_type application/octet-stream;
    sendfile on;

    access_log ${STATE_DIR}/access.log;
    client_body_temp_path ${STATE_DIR}/tmp/client_body;
    proxy_temp_path       ${STATE_DIR}/tmp/proxy;
    fastcgi_temp_path     ${STATE_DIR}/tmp/fastcgi;
    uwsgi_temp_path       ${STATE_DIR}/tmp/uwsgi;
    scgi_temp_path        ${STATE_DIR}/tmp/scgi;

$(render_server_block | sed 's/^/    /')
}
EOF
)"

USER_SERVICE="$(cat <<EOF
[Unit]
Description=Regle Jam static web server (user nginx)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=${NGINX_BIN} -c ${CONF_PATH} -p ${STATE_DIR}/ -g 'daemon off;'
ExecReload=${NGINX_BIN} -c ${CONF_PATH} -p ${STATE_DIR}/ -s reload
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF
)"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "# [dry-run] scope=user conf=${CONF_PATH} unit=${UNIT_PATH} web_root=${WEB_ROOT}"
  printf '%s\n' "$USER_NGINX_CONF"
  echo "--- ${UNIT_PATH} ---"
  printf '%s\n' "$USER_SERVICE"
  exit 0
fi

NGINX_BIN="$(find_nginx)" || {
  echo "error: nginx not found. Install nginx first (e.g. pacman -S nginx or apt install nginx)." >&2
  exit 1
}

mkdir -p "$WEB_ROOT" "$CONF_DIR" "$STATE_DIR/tmp" "$UNIT_DIR"
printf '%s\n' "$USER_NGINX_CONF" > "$CONF_PATH"
printf '%s\n' "$USER_SERVICE" > "$UNIT_PATH"

"$NGINX_BIN" -t -c "$CONF_PATH" -p "$STATE_DIR/"

if command -v systemctl >/dev/null 2>&1; then
  systemctl --user daemon-reload
  systemctl --user enable --now "${SITE_NAME}-nginx.service"
  systemctl --user restart "${SITE_NAME}-nginx.service"
  if command -v loginctl >/dev/null 2>&1; then
    LINGER="$(loginctl show-user "$USER" -p Linger --value 2>/dev/null || true)"
    if [[ "$LINGER" != "yes" ]]; then
      echo "note: user lingering is disabled; run 'sudo loginctl enable-linger $USER' so the service stays up after logout." >&2
    fi
  fi
else
  echo "note: systemctl not found; start manually with: $NGINX_BIN -c $CONF_PATH -p $STATE_DIR/" >&2
fi

echo "nginx (user) configured:"
echo "  config:   $CONF_PATH"
echo "  service:  $UNIT_PATH"
echo "  web root: $WEB_ROOT"
echo "  listen:   $SERVER_NAME:$PORT"
