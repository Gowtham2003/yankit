#!/usr/bin/env bash
# Build yankit and install or update it for the current user.
#   ./install.sh          into ~/.local/bin
#   ./install.sh DIR      into DIR
# If yankitd runs as a systemd user service from there, it is restarted.
set -euo pipefail
dir=$(realpath -m "${1:-$HOME/.local/bin}") # relative to where it was called
cd "$(dirname "$(readlink -f "$0")")"
target=${CARGO_TARGET_DIR:-target}

cargo build --release --workspace
install -Dm755 "$target"/release/{yankitd,yankit,yankit-ui} -t "$dir"
echo "Installed in $dir"

# What a process runs; an updated file shows up as "… (deleted)".
exe() { readlink "/proc/$1/exe" || true; }

pid=$(systemctl --user show -p MainPID --value yankitd 2>/dev/null || true)
running=$(exe "${pid:-0}")
if [ "${running% (deleted)}" = "$dir/yankitd" ]; then
  systemctl --user restart yankitd
  echo "Restarted the yankitd service"
else
  echo "No yankitd service runs from $dir: start yankitd yourself, or see data/yankitd.service"
fi

# The popup stays running while hidden. Close old ones: the next time it opens
# it is the new version. Manager and settings windows may hold unsaved text.
for p in $(pgrep -u "$(id -u)" -x yankit-ui || true); do
  [ "$(exe "$p")" = "$dir/yankit-ui (deleted)" ] || continue
  if tr '\0' '\n' < "/proc/$p/cmdline" | grep -qxE -e '--(manager|settings)'; then
    echo "An old yankit window is still open (process $p): close and reopen it"
  else
    kill "$p" && echo "Closed the old popup (process $p)"
  fi
done
