#!/bin/sh
# Once: makes the self-signed certificate that signs Kagi's macOS releases
# until there is a Developer ID. With every release signed by the same one,
# the keychain takes an update for the same app, and "Always Allow" on the
# saved passwords sticks. It does nothing for Gatekeeper's warning.
#
# The key and certificate go to this repository as the MAC_SIGNING_KEY secret
# and to a backup file for a password manager. Without them, everyone is asked
# for their passwords again after the next update, so keep the backup.
# Needs gh logged in to an account that can set the secret.
#
#   scripts/release_cert.sh [BACKUP]     (default ~/kagi-mac-signing-key.pem)
set -eu

repo=apitamr/kagi
backup="${1:-$HOME/kagi-mac-signing-key.pem}"
[ -e "$backup" ] && { echo "release_cert: $backup exists; not written over" >&2; exit 1; }
secrets=$(gh secret list --repo "$repo")
if echo "$secrets" | grep -q '^MAC_SIGNING_KEY'; then
	echo "release_cert: $repo has a MAC_SIGNING_KEY already; there is one certificate" >&2
	exit 1
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cat >"$dir/cert.cnf" <<EOF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = Kagi releases
[ext]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 7300 \
	-config "$dir/cert.cnf" -keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null

(umask 077 && cat "$dir/key.pem" "$dir/cert.pem" > "$backup")
gh secret set MAC_SIGNING_KEY --repo "$repo" < "$backup"
echo "MAC_SIGNING_KEY set on $repo"
echo "backup: $backup (put it in your password manager, then delete the file)"
