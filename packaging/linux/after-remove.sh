#!/bin/sh
# Runs after the package's files are gone. The arguments differ:
#   .deb  remove, purge, upgrade, failed-upgrade, abort-install, abort-upgrade, disappear
#   .rpm  0 when it is being removed, 1 when another version is replacing it
#   Arch  the version being removed
case "$1" in
  upgrade|failed-upgrade|abort-upgrade|1) exit 0 ;; # another version is taking over
esac
if command -v update-mime-database >/dev/null 2>&1; then update-mime-database /usr/share/mime >/dev/null 2>&1 || true; fi
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database /usr/share/applications >/dev/null 2>&1 || true; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true; fi
case "$1" in
  remove|0|[0-9]*.*)
    echo "WittyPlay has been removed."
    echo "A package can't reach home folders, so your saves and settings are still there, and so are your games."
    echo "They are in the com.wittywilla.wittyplay folder of ~/.local/share, for you to delete."
    ;;
esac
exit 0
