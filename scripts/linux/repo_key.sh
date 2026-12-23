#!/bin/sh
# Once: makes the key that signs Kagi's package repositories (APT, pacman
# and Flatpak, on GitHub Pages). The public half goes to
# packaging/repo/kagi.asc, committed, which the packages carry so systems
# trust what the repositories serve; the private half goes to
# this repository as the REPO_GPG_KEY secret, which a release signs with, and
# to a backup file for a password manager. Without the private key no later
# release can be signed as the same publisher, so keep the backup.
# Needs gpg, and gh logged in to an account that can set the secret.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
public="$root/packaging/repo/kagi.asc"
backup="${1:-$HOME/kagi-repo-key.private.asc}"
[ -f "$public" ] && { echo "repo_key: $public exists; there is one key already" >&2; exit 1; }
[ -e "$backup" ] && { echo "repo_key: $backup exists; not written over" >&2; exit 1; }

# A keyring of its own, so the user's own keys are never touched.
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export GNUPGHOME="$home"
gpg --batch --pinentry-mode loopback --passphrase '' \
    --quick-generate-key "Kagi releases <apitamr@users.noreply.github.com>" ed25519 sign never
fingerprint=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr/ {print $10; exit}')

mkdir -p "$(dirname "$public")"
gpg --armor --export "$fingerprint" > "$public"
(umask 077 && gpg --armor --export-secret-keys "$fingerprint" > "$backup")
gh secret set REPO_GPG_KEY --repo apitamr/kagi < "$backup"
echo "made key $fingerprint"
echo "  public:  $public (commit it)"
echo "  private: $backup (put it in your password manager, then delete the file)"
echo "  REPO_GPG_KEY set on apitamr/kagi"
