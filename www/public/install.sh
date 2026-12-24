#!/bin/sh
# Installs Kagi's latest release on a Mac, or updates it:
#
#   curl -fsSL https://kagidb.com/install.sh | sh
#
# It downloads the .dmg from GitHub, checks it and copies Kagi into
# /Applications. It never uses sudo. Kagi isn't notarized by Apple yet;
# macOS asks about that only for files a browser downloaded.
set -eu

fail() {
	echo "kagi: $1" >&2
	exit 1
}

cleanup() {
	hdiutil detach -quiet "$tmp/image" 2>/dev/null || true
	# Stopped between the two moves: put the old version back.
	if [ -d "$staged/old.app" ] && [ ! -e "$app" ]; then
		mv "$staged/old.app" "$app"
	fi
	rm -rf "$tmp" "$staged"
}

# In a function, so a download cut short runs nothing.
main() {
	releases=https://github.com/apitamr/kagi/releases
	apps=/Applications
	app="$apps/Kagi.app"

	[ "$(uname -s)" = Darwin ] || fail "this is for macOS; for other systems see https://kagidb.com/download"
	# Not uname -m, which says x86_64 in a terminal running under Rosetta.
	[ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || fail "Kagi needs a Mac with Apple silicon"
	[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 13 ] || fail "Kagi needs macOS 13 or later"
	[ -w "$apps" ] || fail "you can't write to $apps; run this from an administrator's account"
	if [ -e "$app" ]; then
		id=$(defaults read "$app/Contents/Info" CFBundleIdentifier 2>/dev/null || true)
		[ "$id" = dev.kagi ] || fail "$app is another app; move it away first"
		if pgrep -f "^$app/Contents/MacOS/" >/dev/null; then
			fail "Kagi is open; quit it and run this again"
		fi
	fi

	# Where "latest" leads names the version, without GitHub's API and its limit.
	latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$releases/latest") || fail "GitHub can't be reached"
	version=${latest##*/v}
	case $version in
	'' | *[!0-9A-Za-z.-]*) fail "no release found at $releases" ;;
	esac

	tmp=$(mktemp -d)
	# Beside the app, so putting it in place is one move on one disk.
	staged=$(mktemp -d "$apps/.kagi-install.XXXXXX") || { rm -rf "$tmp"; fail "can't write to $apps"; }
	trap cleanup EXIT
	trap 'exit 1' HUP INT TERM

	echo "Downloading Kagi $version"
	curl -fL --progress-bar "$releases/download/v$version/kagi-$version.dmg" -o "$tmp/kagi.dmg" || fail "the download failed"
	mkdir "$tmp/image"
	hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/image" "$tmp/kagi.dmg" || fail "the disk image can't be opened"
	ditto "$tmp/image/Kagi.app" "$staged/Kagi.app"
	codesign --verify --deep "$staged/Kagi.app" || fail "the download is damaged"

	[ ! -e "$app" ] || mv "$app" "$staged/old.app"
	mv "$staged/Kagi.app" "$app"
	echo "Kagi $version is in $apps. Open it with: open -a Kagi"
}

main
