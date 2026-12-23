#!/bin/sh
# Sets an Arch system (Omarchy too) up for Kagi's pacman repository, then
# installs Kagi from it; `pacman -Syu` (and Omarchy's Update) update it
# from then on, as Kagi's own Update button does. Run as yourself:
#
#   curl -fsSL @SITE@/arch/setup.sh | sh
#
# It trusts the repository's key, @FINGERPRINT@, adds [kagi] to
# /etc/pacman.conf, and asks for your password through sudo.
set -eu

site=@SITE@
fingerprint=@FINGERPRINT@
key=$(mktemp)
trap 'rm -f "$key"' EXIT
curl -fsSL "$site/kagi.asc" -o "$key"
sudo pacman-key --add "$key"
sudo pacman-key --lsign-key "$fingerprint"
# Set up before Kagi moved here: the same entry under the new address.
sudo sed -i 's#^Server = https://apitamr.github.io/kagi-releases/#Server = https://apitamr.github.io/kagi/#' /etc/pacman.conf
if ! grep -q '^\[kagi\]' /etc/pacman.conf; then
    printf '\n[kagi]\nSigLevel = PackageRequired DatabaseOptional\nServer = %s/arch/$arch\n' "$site" |
        sudo tee -a /etc/pacman.conf >/dev/null
fi
sudo pacman -Sy --needed --noconfirm kagi-bin
echo "Kagi is installed; pacman -Syu keeps it up to date."
