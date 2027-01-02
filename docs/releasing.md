# Packaging and releasing

For maintainers. `.github/workflows/release.yml` builds every package and publishes it as a release of this repository.

## Cutting a release

1. Set the version in the root `Cargo.toml`, and name the changelog's `Unreleased` section after it. That section becomes the release's notes, and what Kagi shows after updating.
2. Run `make check`, commit and push.
3. Run `make release`. On `main`, it runs the checks (Linux, Windows, macOS, the databases) and builds the packages at the same time. Only when all of it passes does it make the tag `v<version>` and publish. When GitHub has no machine for a job, `retry.yml` starts it again, up to three times. If a part fails, nothing is published: rerun the failed jobs, or push a fix and run `make release` again. Don't push a change to `.github/workflows/` while it runs: GitHub then refuses to make the tag.
4. Run `make www-deploy`, so the website's links name the new version.

To try the packages without publishing, run the workflow by hand on any branch with publish off.

The workflow reads these secrets. Without the Mac ones nothing is published; without another, its part is skipped with a warning:

| Secret | For |
| --- | --- |
| `MAC_DEVELOPER_ID` | Signing the macOS app: the Developer ID's private key and certificate, as PEM |
| `NOTARY_KEY`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID` | Having Apple notarize it: an App Store Connect team key with the Developer role |
| `REPO_GPG_KEY` | Signing the APT, pacman and Flatpak repositories |
| `SNAPCRAFT_STORE_CREDENTIALS` | Uploading the snap to the Snap Store |
| `TAP_DEPLOY_KEY` | Updating the Homebrew cask: a deploy key with write access to apitamr/homebrew-tap, and to nothing else |

`make downloads` shows how often each file was downloaded.

## Packages

| Package | Built by | Updates |
| --- | --- | --- |
| macOS `.dmg` (Apple silicon) | `make bundle`, `make notarize`, `make dmg` | Kagi installs it |
| Homebrew cask | [apitamr/homebrew-tap](https://github.com/apitamr/homebrew-tap), which the release updates | Kagi installs it |
| Windows `.msi` | `make msi` | Kagi installs it |
| Linux tarball, `.deb`, AppImage, Arch | `scripts/linux/package.sh` | APT and pacman repositories, or Kagi |
| Flatpak | `scripts/linux/flatpak.sh` | The Flatpak repository, or Kagi |
| Snap | `scripts/linux/snap.sh` | The Snap Store |

Linux packages are built for x86-64 and ARM64, except Arch's, which is x86-64 only.

The `.dmg`'s window is laid out by `packaging/macos/dmg_settings.py` with dmgbuild, which `make dmg` runs through [uv](https://docs.astral.sh/uv/). Its background is `dmg-background.svg` there; the comment in it says how to render the two PNGs.

**File names are a contract.** The updater finds its package by name (`Release::asset_for`), so change both together:

- `kagi-<version>-<x86_64|aarch64>.AppImage`
- `kagi_<version>_<amd64|arm64>.deb`
- `kagi-<version>-x64.msi`
- `kagi-<version>.dmg`, with `Kagi.app` at its root
- `kagi-bin-<version>-1-x86_64.pkg.tar.zst`
- `kagi-<version>-<x86_64|aarch64>.flatpak`

## Signing

- **macOS:** `make dev-cert`, once per Mac, makes a certificate for local builds, so the keychain remembers "Always Allow". Releases are signed with a Developer ID and notarized by `scripts/ci/mac_release.sh`, so Gatekeeper opens them. **Always sign with the same Apple team**: under another, everyone would be asked for their passwords again. To do it on a Mac, pass `SIGN_IDENTITY="Developer ID Application: …"` and `NOTARY_PROFILE=<notarytool profile>` to `make bundle notarize dmg`.
- **Renewing the Developer ID** (this one ends on 1 February 2028; what it signed keeps opening): make a key and a request, have [Apple](https://developer.apple.com/account/resources/certificates/add) make a Developer ID Application certificate (G2 Sub-CA) from the request, set the secret, and keep both files in a password manager.

  ```sh
  openssl req -new -newkey rsa:2048 -nodes -keyout developer-id.key -out developer-id.csr -subj "/CN=Kagi Developer ID"
  { cat developer-id.key; openssl x509 -inform DER -in developerID_application.cer; } | gh secret set MAC_DEVELOPER_ID
  ```
- **Linux repositories** are signed with one key, made once by `scripts/linux/repo_key.sh`. Its public half is `packaging/repo/kagi.asc`; the private half is the `REPO_GPG_KEY` secret. Without it, packages still build and the repositories aren't published.

## Linux repositories

GitHub Pages serves an APT, a pacman and a Flatpak repository, made again after each release by `scripts/linux/repos.sh` from the last three releases. The `.deb` and the Flatpak carry their repository's address, so both update with the system.

- **Flatpak:** the app's id is `io.github.apitamr.kagi_releases.Kagi`, from when Kagi was published in kagi-releases. It stays, as another id would be another app to the copies already installed. It has no dump tools inside, so dumps say they are missing.
- **Snap:** strict confinement. `password-manager-service` and `ssh-keys` are connected by hand until the Store connects them itself. Each release replaces the listing's icon, summary and description with the snap's, so change those in this repository, not in the dashboard; its links and licence are set in the dashboard.

## The updater

`kagi_core::update` reads the latest release and decides what this copy can do; `platform/updater/` does it. An AppImage, the `.msi` and the `.dmg` are installed after their SHA-256 is checked. The Mac app updates itself only from an Applications folder; it is replaced as Kagi restarts. The `.deb` and the Arch package are installed through `pkexec`. A Flatpak goes through its portal. Any other copy is only told.

## Generated files

Never edit these by hand:

| File | Made by |
| --- | --- |
| `packaging/THIRD-PARTY-LICENSES.txt` | `make licenses`, whenever dependencies change |
| `brand/icon/*.svg` | `scripts/kagi_icon.py`, then `make icon` |
| `brand/engines/*.svg` | `scripts/engine_tiles.py` |
| `crates/kagi-ui/src/theme/terminal_themes.rs` | `crates/kagi-ui/scripts/terminal_themes.py` |
| `crates/kagi/assets/basemap/world.wkt` | `scripts/basemap.py` |
| `www/public/assets/` icons and logos | `make www` |

## The website

`www/` is the landing page: see [its README](../www/README.md). It says **Kagi DB**, as does its search metadata, because Kagi Search owns the bare name in search results. The app and its packages say Kagi.

## Moving from kagi-releases

Up to 0.14.0, Kagi was published in [apitamr/kagi-releases](https://github.com/apitamr/kagi-releases), and those copies look for updates there. The first version released here has to be published there too, once, so they can reach it. After that version, a copy looks here.

Before the first release:

1. Make this repository public. `make release` refuses until it is.
2. In Settings › Pages, set the source to GitHub Actions.
3. Set `REPO_GPG_KEY` to the **same** key as before, from the backup `repo_key.sh` made: GitHub doesn't show a secret again, and installed copies trust only this key. Set `SNAPCRAFT_STORE_CREDENTIALS` as well.
4. Turn on Discussions and private vulnerability reporting, and add a `database` label: the issue forms use them.

Then release, check it, and publish the same version in the old repository one last time:

```sh
make release
gh workflow run build.yml --repo apitamr/kagi-releases -f tag=v<version> -f publish=true
```

| Installed from | What happens |
| --- | --- |
| AppImage, `.msi`, macOS | Kagi offers the version from the old repository, then looks here |
| `.deb` | The new package replaces the APT source with this one |
| Flatpak | The old repository redirects to this one (`repos.sh`) |
| Snap | Nothing changes: the Snap Store serves it |
| Arch | Kagi's Update button works; `pacman -Syu` needs `setup.sh` run again |

Last, point the old README here and archive the old repository. **Never delete it**: an archived one still serves its release and its Pages to copies that haven't updated yet.
