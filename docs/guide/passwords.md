# Passwords and keychain

Where your passwords are, and what to do when they can't be saved.

Kagi keeps passwords in your system's keychain. They are never written to its own files, to a log or to an error message.

| System | Kept in | See or remove them with |
| --- | --- | --- |
| macOS | The Keychain | Keychain Access, under `kagi` |
| Windows | The Credential Manager | Credential Manager |
| Linux | The keyring (Secret Service) | Passwords and Keys, or KWalletManager |

On a Mac, all of them are in one entry, so the Keychain asks once. Click **Always Allow**. Kagi isn't signed by Apple yet, so macOS asks again after an update.

## When passwords can't be saved

- **Snap:** give Kagi the keyring with `sudo snap connect kagi:password-manager-service`.
- **Linux without a keyring:** install and unlock one, such as GNOME Keyring or KWallet.

## What isn't in the keychain

Hosts, users, database names and settings are in Kagi's data folder, in files you can read:

| System | Folder |
| --- | --- |
| macOS | `~/Library/Application Support/kagi` |
| Windows | `%APPDATA%\kagi` |
| Linux | `~/.local/share/kagi` |

Your query history is there too, as plain text. A password you type **inside a statement** is part of that statement, so it lands in the history.

Exporting connections never includes passwords.
