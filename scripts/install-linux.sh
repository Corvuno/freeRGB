#!/bin/sh
# Installs, updates or removes freeRGB from the published GitHub releases.
#
#   curl -fsSL https://raw.githubusercontent.com/leotrax3d/freeRGB/main/scripts/install-linux.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/leotrax3d/freeRGB/main/scripts/install-linux.sh | sh -s -- uninstall
#
# Arch and relatives, Debian, Ubuntu and Fedora get the freeRGB package source, so
# that the system updates it; everything else the AppImage in the home folder.
# Run it again to update. sudo is only used for the package steps. FREERGB_METHOD=arch|deb|dnf|appimage overrides the choice.
set -eu

REPO=leotrax3d/freeRGB
RAW=https://raw.githubusercontent.com/$REPO/main/packaging/aur/freergb-bin
# Signed package sources; without them the release file is installed directly.
SOURCE=${FREERGB_SOURCE_URL:-https://github.com/$REPO/releases/download/linux-repo}
RPM_SOURCE=${FREERGB_RPM_URL:-https://leotrax3d.github.io/freeRGB/rpm}
APT_LIST=/etc/apt/sources.list.d/freergb.list
APT_KEY=/etc/apt/keyrings/freergb.asc
DNF_REPO=/etc/yum.repos.d/freergb.repo
PACMAN_CONF=/etc/pacman.conf
BIN=$HOME/.local/bin/freergb.AppImage
DATA=${XDG_DATA_HOME:-$HOME/.local/share}
ENTRY=$DATA/applications/freergb.desktop
ICON=$DATA/icons/hicolor/256x256/apps/freergb.png

say() { printf 'freeRGB: %s\n' "$*"; }
die() { say "$*" >&2; exit 1; }
fetch() { curl -fsSL --proto "=https${FREERGB_SOURCE_URL:+,file}" --retry 3 -o "$2" "$1"; }

# With `curl | sh` stdin is the script, so questions are read from the terminal.
ask() {
    if (: </dev/tty) 2>/dev/null; then "$@" </dev/tty; else "$@"; fi
}

as_root() {
    if [ "$(id -u)" = 0 ]; then ask "$@"; else ask sudo "$@"; fi
}

method() {
    if [ -n "${FREERGB_METHOD:-}" ]; then echo "$FREERGB_METHOD"
    elif command -v pacman >/dev/null; then echo arch
    elif command -v apt-get >/dev/null && command -v dpkg >/dev/null; then echo deb
    elif command -v dnf >/dev/null && [ ! -e /run/ostree-booted ]; then echo dnf
    else echo appimage
    fi
}

# Sets version to the newest release that has the file $1, with @ for the
# version. The release feed, unlike the API, has no hourly request limit.
newest() {
    fetch "https://github.com/$REPO/releases.atom" releases.atom ||
        die 'cannot read the list of releases (are you offline?)'
    # A tilde sorts "1.0.0~beta.2" before "1.0.0".
    for version in $(grep -o 'releases/tag/v[0-9][^"]*' releases.atom |
        sed 's|.*/v||; s/-/~/' | sort -rV | sed 's/~/-/'); do
        file=$(echo "$1" | sed "s/@/$version/")
        if fetch "https://github.com/$REPO/releases/download/v$version/$file.sha256" latest.sha256 2>/dev/null; then
            return
        fi
    done
    die 'no release with a Linux download found'
}

# The checksum is published next to the file; it catches damaged downloads.
download() {
    url=https://github.com/$REPO/releases/download/v$version/$1
    say "downloading $1"
    fetch "$url" "$1" && fetch "$url.sha256" "$1.sha256" || die "download failed: $1"
    sum=$(cut -d' ' -f1 "$1.sha256")
    echo "$sum  $1" | sha256sum -c - >/dev/null 2>&1 || die "checksum of $1 does not match, nothing installed"
}

# True if the signed package source exists; fetches its key.
has_source() { fetch "$SOURCE/freergb.asc" freergb.asc 2>/dev/null; }

source_arch() {
    fingerprint=$(gpg --show-keys --with-colons freergb.asc | awk -F: '$1=="fpr"{print $10; exit}')
    as_root pacman-key --add "$PWD/freergb.asc"
    as_root pacman-key --lsign-key "$fingerprint"
    grep -qx '\[freergb\]' "$PACMAN_CONF" ||
        as_root sh -c 'printf "\n[freergb]\nSigLevel = Required\nServer = %s\n" "$1" >>"$2"' sh "$SOURCE" "$PACMAN_CONF"
    # Arch does not support installing from fresh indexes without upgrading.
    as_root pacman -Syu --needed ${FREERGB_YES:+--noconfirm} freergb-bin
}

source_deb() {
    as_root install -Dm644 freergb.asc "$APT_KEY"
    echo "deb [signed-by=$APT_KEY] $SOURCE ./" >freergb.list
    as_root install -Dm644 freergb.list "$APT_LIST"
    as_root apt-get update
    as_root apt-get install ${FREERGB_YES:+-y} freergb libxkbcommon-x11-0
}

install_dnf() {
    if ! has_source || ! fetch "$RPM_SOURCE/repodata/repomd.xml" repomd.xml 2>/dev/null; then
        say 'there is no dnf source yet, using the AppImage'
        install_appimage
        return
    fi
    printf '[freergb]\nname=freeRGB\nbaseurl=%s\ngpgkey=%s\ngpgcheck=1\nrepo_gpgcheck=1\nenabled=1\n' \
        "$RPM_SOURCE" "$SOURCE/freergb.asc" >freergb.repo
    as_root install -Dm644 freergb.repo "$DNF_REPO"
    as_root dnf install --refresh ${FREERGB_YES:+-y} freergb
    as_root dnf upgrade ${FREERGB_YES:+-y} freergb
}

install_arch() {
    if has_source; then source_arch; return; fi
    [ "$(id -u)" != 0 ] || die 'run this as your normal user, not with sudo'
    newest 'freergb-@-amd64.deb'
    if [ "$(pacman -Q freergb-bin 2>/dev/null | cut -d' ' -f2)" = "$(echo "$version" | tr -d -)-1" ]; then
        say "$version is already installed"
        return
    fi
    command -v makepkg >/dev/null && command -v fakeroot >/dev/null ||
        as_root pacman -S --needed base-devel
    for file in PKGBUILD freergb-bin.install; do
        if [ -n "${FREERGB_PKGBUILD_DIR:-}" ]; then cp "$FREERGB_PKGBUILD_DIR/$file" .
        else fetch "$RAW/$file" "$file" || die "cannot download $file"
        fi
    done
    deb=freergb-$version-amd64.deb
    download "$deb"
    sed -i -e "s/^_upstream=.*/_upstream=$version/" -e "s/^sha256sums=.*/sha256sums=('$sum')/" PKGBUILD
    # makepkg finds the checked download next to the PKGBUILD and calls sudo itself.
    ask env PKGDEST="$PWD" BUILDDIR="$PWD/build" SRCDEST="$PWD" makepkg -si ${FREERGB_YES:+--noconfirm}
}

install_deb() {
    if has_source; then source_deb; return; fi
    newest 'freergb-@-amd64.deb'
    if [ "$(dpkg-query -W -f='${Version}' freergb 2>/dev/null)" = "$(echo "$version" | sed 's/-/~/')" ]; then
        say "$version is already installed"
        return
    fi
    download "freergb-$version-amd64.deb"
    # apt reads the file as the user _apt.
    chmod 755 . && chmod 644 ./*.deb
    # Releases up to beta.10 do not name the X11 keyboard library themselves.
    as_root apt-get install ${FREERGB_YES:+-y} "./freergb-$version-amd64.deb" libxkbcommon-x11-0
}

install_appimage() {
    newest 'freeRGB-@-x86_64.AppImage'
    file=freeRGB-$version-x86_64.AppImage
    if [ -x "$BIN" ] &&
        [ "$(sha256sum <"$BIN" | cut -d' ' -f1)" = "$(cut -d' ' -f1 latest.sha256)" ]; then
        say "$version is already installed"
        return
    fi
    download "$file"
    chmod 755 "$file"
    ./"$file" --appimage-extract 'usr/share/icons/hicolor/256x256/apps/freergb.png' >/dev/null
    mkdir -p "${BIN%/*}" "${ENTRY%/*}" "${ICON%/*}"
    cp squashfs-root/usr/share/icons/hicolor/256x256/apps/freergb.png "$ICON"
    # Replaced in one step, so a running copy keeps its old file.
    cp "$file" "$BIN.new" && mv -f "$BIN.new" "$BIN"
    cat >"$ENTRY" <<ENTRY_END
[Desktop Entry]
Type=Application
Name=freeRGB
Comment=Configure freeRGB lighting
Exec="$BIN"
Icon=freergb
Categories=Settings;HardwareSettings;
Terminal=false
ENTRY_END
    if ! { ldconfig -p 2>/dev/null || /sbin/ldconfig -p; } | grep -q 'libxkbcommon-x11\.so'; then
        say 'on X11 freeRGB also needs libxkbcommon-x11; install it with your package manager'
    fi
}

uninstall() {
    # Devices go back to their own lighting before the files disappear.
    if [ -x "$BIN" ]; then "$BIN" --cli ctl daemon.shutdown >/dev/null 2>&1 || true
    elif command -v freergb >/dev/null; then freergb ctl daemon.shutdown >/dev/null 2>&1 || true
    fi
    if command -v pacman >/dev/null && pacman -Q freergb-bin >/dev/null 2>&1; then
        as_root pacman -R ${FREERGB_YES:+--noconfirm} freergb-bin
    elif command -v dpkg-query >/dev/null && dpkg-query -W -f='${Status}' freergb 2>/dev/null | grep -q ' installed'; then
        as_root apt-get remove ${FREERGB_YES:+-y} freergb
    elif command -v dnf >/dev/null && rpm -q freergb >/dev/null 2>&1; then
        as_root dnf remove ${FREERGB_YES:+-y} freergb
    fi
    for file in "$APT_LIST" "$APT_KEY" "$DNF_REPO"; do
        if [ -f "$file" ]; then as_root rm -f "$file"; fi
    done
    if grep -qsx '\[freergb\]' "$PACMAN_CONF"; then
        as_root sed -i '/^\[freergb\]$/,+2d' "$PACMAN_CONF"
    fi
    if [ -e "$BIN" ]; then rm -f "$BIN" "$ENTRY" "$ICON"; fi
    rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/freergb.desktop"
    say 'removed. Your settings stay in ~/.config/freergb.'
    if [ -f /etc/udev/rules.d/60-freergb.rules ]; then
        say 'device access rule left over: sudo rm /etc/udev/rules.d/60-freergb.rules'
    fi
}

main() {
    case "${1:-install}" in
        uninstall) uninstall; return ;;
        install | update) ;;
        *) die 'usage: install-linux.sh [install|update|uninstall]' ;;
    esac
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die 'there are releases for 64-bit Intel/AMD Linux only'
    command -v curl >/dev/null || die 'curl is required'
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    cd "$work"
    say 'beta software: for testing only, at your own risk'
    case "$(method)" in
        arch) install_arch ;;
        deb) install_deb ;;
        dnf) install_dnf ;;
        appimage) install_appimage ;;
        *) die 'FREERGB_METHOD must be arch, deb, dnf or appimage' ;;
    esac
    say 'done. Open freeRGB from the application menu.'
}

# Called last, so that a download cut off half way does nothing.
main "$@"
