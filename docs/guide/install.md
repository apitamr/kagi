# Install

Get the package for your system from the [latest release](https://github.com/apitamr/kagi/releases/latest) and get past the first start's warning.

Kagi runs on Macs with Apple silicon, on Windows on x64, and on Linux on x86_64 and ARM64. The Arch package is for x86_64 only.

## macOS

In Terminal:

```sh
curl -fsSL https://kagidb.com/install.sh | sh
```

It puts the latest Kagi into **Applications**, and macOS doesn't warn about it.

Or by hand:

1. Open the `.dmg` and drag **Kagi** into **Applications**.
2. Open Kagi. macOS says it can't verify it: click **Done**, not Move to Trash.
3. In **System Settings › Privacy & Security**, under **Security**, click **Open Anyway** next to the message about Kagi, and confirm.

Instead of steps 2 and 3, you can run this in Terminal: `xattr -dr com.apple.quarantine /Applications/Kagi.app`

After each update by hand you may need to allow it again. The first time you update from 0.15.0 or older, macOS also asks once more before Kagi reads your saved passwords: click **Always Allow**. (Right-click › Open no longer works for this on macOS 15 and later.)

## Windows

Run the `.msi`. If **Windows protected your PC** shows, click **More info**, then **Run anyway**. Kagi is then in the Start menu.

## Ubuntu (Snap Store)

```sh
sudo snap install kagi
```

or search for Kagi in the App Center. Until the Snap Store connects them by itself, give it the keyring (to save passwords) and your SSH keys (for tunnels); Kagi shows these commands where it needs them:

```sh
sudo snap connect kagi:password-manager-service
sudo snap connect kagi:ssh-keys
```

## Debian and Ubuntu (.deb)

```sh
sudo apt install ./kagi_*_amd64.deb
```

or open it in your software centre. It adds Kagi's APT repository, so Software Updater brings new versions.

## Arch and Omarchy

```sh
curl -fsSL https://apitamr.github.io/kagi/arch/setup.sh | sh
```

It trusts Kagi's signing key, adds the `[kagi]` repository to `/etc/pacman.conf` and installs `kagi-bin`, so `pacman -Syu` (and Omarchy's Update) keep it current. On Omarchy it follows your theme, light or dark.

Optional: `openssh` for SSH tunnels, `postgresql` or `mariadb-clients` for dumps and restores. To remove it: `sudo pacman -R kagi-bin`.

## Flatpak (any distribution)

```sh
flatpak install --user https://apitamr.github.io/kagi/kagi.flatpakref
```

or install the release's `.flatpak` file. It updates from Kagi's repository. In its sandbox:

- SSH tunnels work with your SSH agent's keys or a key file you pick; `~/.ssh` isn't reachable.
- Files open and save through the file picker.
- Dumps and restores don't work (no `pg_dump` or `mysqldump` inside); use another package for those.
- Connect to local servers over `localhost`, not Unix sockets.

## AppImage (any distribution)

```sh
chmod +x kagi-*-x86_64.AppImage
./kagi-*-x86_64.AppImage
```

It needs FUSE 2: `sudo apt install libfuse2` (`libfuse2t64` on Ubuntu 24.04 and later) or `sudo pacman -S fuse2`.

## Updates

Kagi looks for a new version when it starts and every six hours, and says when one is out. Turn that off in **Settings › About**.

The first time a new version opens, **What's new** shows the notes of every version since the one you had. That has a switch there too. To read this version's notes later, click **Release notes** in the same place.

| Installed as | How it updates |
| --- | --- |
| macOS, Windows `.msi`, AppImage | From the **Update** button in the title bar |
| `.deb`, Arch, Flatpak | From the **Update** button, or with your system's updates |
| Snap | By itself within a few hours, or now with `sudo snap refresh kagi` |

On a Mac, Kagi has to be in an **Applications** folder for this. 0.15.0 and older open the release page instead: update those once with the command above.

Next: [your first connection](first-connection.md).
