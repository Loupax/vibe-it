#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
usage: setup-timer.sh [options]

Install a systemd service + timer unit that compiles today's puzzle JSON
(<puzzles-dir>/**/YYYY-MM-DD.json) into <web-root>/index.html via 'regle build'.
Supports both user-level (~/.config/systemd/user) and system-wide
(/etc/systemd/system) setups, locally or remotely via --ssh.

options:
  --ssh <dest>          Run this script on a remote host via SSH (e.g. user@host)
  --scope <user|system> Install scope (default: system if root, otherwise user)
  --user <username>     (system scope) User account to run the service as
                        (also used to resolve default ~/.local/share & bin paths)
  --puzzles-dir <dir>   Root directory to search for YYYY-MM-DD.json
                        (default: ~/.local/share/regle/puzzles)
  --web-root <dir>      Directory where index.html is written
                        (default: /var/www/regle for system,
                                  ~/.local/share/regle/www for user)
  --regle-bin <path>    Path to the regle binary (default: auto-detected)
  --on-calendar <spec>  systemd OnCalendar schedule (default: *-*-* 00:00:05)
  --unit-name <name>    systemd unit base name (default: regle-daily)
  --no-run-now          Install and enable the timer without running it immediately
  --dry-run             Print generated unit files and exit without making changes
  -h, --help            Show this help

examples:
  # User-level timer on a remote server (no root required):
  ./deploy/setup-timer.sh --ssh regle@server --scope user

  # User-level timer writing into a system nginx web root:
  ./deploy/setup-timer.sh --ssh regle@server --scope user --web-root /var/www/regle

  # System-wide timer running as 'regle' reading /home/regle/.local/share/regle/puzzles:
  ./deploy/setup-timer.sh --ssh admin@server --scope system --user regle
EOF
}

SSH_TARGET=""
SCOPE=""
RUN_USER=""
PUZZLES_DIR=""
WEB_ROOT=""
REGLE_BIN=""
ON_CALENDAR="*-*-* 00:00:05"
UNIT_NAME="regle-daily"
RUN_NOW=1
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
    --user)
      RUN_USER="${2:?missing value for --user}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --puzzles-dir)
      PUZZLES_DIR="${2:?missing value for --puzzles-dir}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --web-root)
      WEB_ROOT="${2:?missing value for --web-root}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --regle-bin)
      REGLE_BIN="${2:?missing value for --regle-bin}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --on-calendar)
      ON_CALENDAR="${2:?missing value for --on-calendar}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --unit-name)
      UNIT_NAME="${2:?missing value for --unit-name}"
      PASSTHROUGH+=("$1" "$2")
      shift 2
      ;;
    --no-run-now)
      RUN_NOW=0
      PASSTHROUGH+=("$1")
      shift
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
    "bash -c 'tmp=\$(mktemp /tmp/regle-setup-timer.XXXXXX); trap \"rm -f \\\"\$tmp\\\"\" EXIT; printf %s \"\$1\" | base64 -d > \"\$tmp\"; chmod 700 \"\$tmp\"; shift; \"\$tmp\" \"\$@\"' _ $(printf '%q' "$SCRIPT_B64")${QUOTED_ARGS}"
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

resolve_home() {
  local u="$1"
  if [[ -n "$u" ]]; then
    local h=""
    if command -v getent >/dev/null 2>&1; then
      h="$(getent passwd "$u" | cut -d: -f6 || true)"
    fi
    if [[ -n "$h" ]]; then
      echo "$h"
      return
    fi
  fi
  echo "$HOME"
}

TARGET_HOME="$(resolve_home "$RUN_USER")"
XDG_DATA="${XDG_DATA_HOME:-$TARGET_HOME/.local/share}"
XDG_CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"

if [[ -n "$RUN_USER" && "$TARGET_HOME" != "$HOME" ]]; then
  XDG_DATA="$TARGET_HOME/.local/share"
fi

expand_tilde() {
  local p="$1"
  case "$p" in
    "~")   echo "$TARGET_HOME" ;;
    "~/"*) echo "$TARGET_HOME/${p#~/}" ;;
    *)     echo "$p" ;;
  esac
}

if [[ -z "$PUZZLES_DIR" ]]; then
  PUZZLES_DIR="$XDG_DATA/regle/puzzles"
else
  PUZZLES_DIR="$(expand_tilde "$PUZZLES_DIR")"
fi

if [[ -z "$WEB_ROOT" ]]; then
  if [[ "$SCOPE" == "system" ]]; then
    WEB_ROOT="/var/www/regle"
  else
    WEB_ROOT="$XDG_DATA/regle/www"
  fi
else
  WEB_ROOT="$(expand_tilde "$WEB_ROOT")"
fi

if [[ -z "$REGLE_BIN" ]]; then
  if [[ -x "$TARGET_HOME/.local/bin/regle" ]]; then
    REGLE_BIN="$TARGET_HOME/.local/bin/regle"
  elif command -v regle >/dev/null 2>&1; then
    REGLE_BIN="$(command -v regle)"
  elif [[ -x /usr/local/bin/regle ]]; then
    REGLE_BIN="/usr/local/bin/regle"
  else
    REGLE_BIN="$TARGET_HOME/.local/bin/regle"
  fi
else
  REGLE_BIN="$(expand_tilde "$REGLE_BIN")"
fi

USER_LINE=""
if [[ "$SCOPE" == "system" && -n "$RUN_USER" ]]; then
  USER_LINE="User=${RUN_USER}"$'\n'
fi

# Note: %%F is escaped for systemd so it passes literal +%F to date(1).
SERVICE_CONTENT="$(cat <<EOF
[Unit]
Description=Publish today's Regle Jam daily puzzle HTML

[Service]
Type=oneshot
${USER_LINE}Environment="PUZZLES_DIR=${PUZZLES_DIR}"
Environment="WEB_ROOT=${WEB_ROOT}"
Environment="REGLE_BIN=${REGLE_BIN}"
ExecStart=/bin/sh -eu -c 'today=\$(date +%%F); src="\$PUZZLES_DIR/\$today.json"; if [ ! -f "\$src" ]; then src=\$(find "\$PUZZLES_DIR" -type f -name "\$today.json" 2>/dev/null | sort | head -n 1); fi; if [ -z "\$src" ] || [ ! -f "\$src" ]; then echo "regle-daily: no puzzle found for \$today under \$PUZZLES_DIR" >&2; exit 1; fi; exec "\$REGLE_BIN" build -out "\$WEB_ROOT/index.html" "\$src"'
EOF
)"

TIMER_CONTENT="$(cat <<EOF
[Unit]
Description=Daily Regle Jam puzzle publish timer

[Timer]
OnCalendar=${ON_CALENDAR}
Persistent=true
Unit=${UNIT_NAME}.service

[Install]
WantedBy=timers.target
EOF
)"

if [[ "$SCOPE" == "system" ]]; then
  UNIT_DIR="/etc/systemd/system"
else
  UNIT_DIR="$XDG_CONFIG/systemd/user"
fi

SERVICE_PATH="$UNIT_DIR/${UNIT_NAME}.service"
TIMER_PATH="$UNIT_DIR/${UNIT_NAME}.timer"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "# [dry-run] scope=${SCOPE} service=${SERVICE_PATH} timer=${TIMER_PATH}"
  echo "--- ${SERVICE_PATH} ---"
  printf '%s\n' "$SERVICE_CONTENT"
  echo "--- ${TIMER_PATH} ---"
  printf '%s\n' "$TIMER_CONTENT"
  exit 0
fi

if [[ ! -x "$REGLE_BIN" ]]; then
  echo "error: regle binary not found or not executable at $REGLE_BIN (install via 'make install' or pass --regle-bin)." >&2
  exit 1
fi

if [[ "$SCOPE" == "system" ]]; then
  SUDO=()
  if [[ "$EUID" -ne 0 ]]; then
    SUDO=(sudo)
  fi
  "${SUDO[@]}" mkdir -p "$UNIT_DIR" "$WEB_ROOT"
  if [[ -n "$RUN_USER" ]]; then
    "${SUDO[@]}" chown "$RUN_USER" "$WEB_ROOT"
  fi
  printf '%s\n' "$SERVICE_CONTENT" | "${SUDO[@]}" tee "$SERVICE_PATH" >/dev/null
  printf '%s\n' "$TIMER_CONTENT"   | "${SUDO[@]}" tee "$TIMER_PATH"   >/dev/null
  "${SUDO[@]}" systemctl daemon-reload
  "${SUDO[@]}" systemctl enable --now "${UNIT_NAME}.timer"

  if [[ "$RUN_NOW" -eq 1 ]]; then
    if ! "${SUDO[@]}" systemctl start "${UNIT_NAME}.service"; then
      echo "note: initial publish failed (check that today's $(date +%F).json exists under $PUZZLES_DIR; see 'journalctl -u ${UNIT_NAME}.service')." >&2
    fi
  fi
else
  mkdir -p "$UNIT_DIR" "$WEB_ROOT"
  printf '%s\n' "$SERVICE_CONTENT" > "$SERVICE_PATH"
  printf '%s\n' "$TIMER_CONTENT"   > "$TIMER_PATH"
  systemctl --user daemon-reload
  systemctl --user enable --now "${UNIT_NAME}.timer"

  if [[ "$RUN_NOW" -eq 1 ]]; then
    if ! systemctl --user start "${UNIT_NAME}.service"; then
      echo "note: initial publish failed (check that today's $(date +%F).json exists under $PUZZLES_DIR; see 'journalctl --user -u ${UNIT_NAME}.service')." >&2
    fi
  fi

  if command -v loginctl >/dev/null 2>&1; then
    LINGER="$(loginctl show-user "$USER" -p Linger --value 2>/dev/null || true)"
    if [[ "$LINGER" != "yes" ]]; then
      echo "note: user lingering is disabled; run 'sudo loginctl enable-linger $USER' so the timer fires when logged out." >&2
    fi
  fi
fi

echo "systemd timer (${SCOPE}) configured:"
echo "  service:     $SERVICE_PATH"
echo "  timer:       $TIMER_PATH"
echo "  schedule:    $ON_CALENDAR"
echo "  puzzles dir: $PUZZLES_DIR"
echo "  web root:    $WEB_ROOT"
echo "  regle bin:   $REGLE_BIN"
