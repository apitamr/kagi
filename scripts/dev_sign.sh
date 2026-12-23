#!/bin/sh
# Signs a development build with the "Kagi dev" certificate (see
# scripts/dev_cert.sh) under a fixed identifier, so the macOS keychain
# recognises every rebuild as the same app. Without the certificate the build
# stays unsigned and the keychain asks again after each rebuild.
set -eu

NAME="Kagi dev"
binary=$1

[ "$(uname)" = Darwin ] || exit 0
if security find-identity -p codesigning | grep -q "\"$NAME\""; then
	# A failure (keychain locked, access denied) leaves the build unsigned
	# but runnable, so say why and carry on.
	codesign --force --sign "$NAME" --identifier dev.kagi "$binary" ||
		echo "note: signing failed, the build stays unsigned (the keychain will ask again)" >&2
else
	echo "note: unsigned build; run 'make dev-cert' once so the keychain stops asking after every rebuild" >&2
fi
