# Moving from TablePlus or DBeaver

Bring your saved connections over, so you don't type them again.

## Import the connections

1. Press **+** beside the sidebar's search and choose **Import connections…**.
2. Pick the file from the table below.
3. Look over the list Kagi read, and save the ones you want.

| From | The file |
| --- | --- |
| TablePlus | `Connections.plist`, on a Mac in `~/Library/Application Support/com.tinyapp.TablePlus/Data/` |
| DBeaver | `data-sources.json`, in its workspace's `General/.dbeaver/` folder |
| Anything else | A text file with a connection URL on each line |
| Another computer's Kagi | The file its **Export connections…** wrote |

Names, hosts, ports, users, databases and SSH tunnels come along. Connections of a kind Kagi doesn't open are left out, and the list says which.

## What stays behind

- **Passwords.** No import or export carries them. Kagi asks the first time you connect, then keeps the password in your system's keychain.
- **From TablePlus:** TLS modes, colors and groups. Check TLS before you connect to anything that matters.

## Where things are

| You're looking for | In Kagi |
| --- | --- |
| A search over everything | `Cmd+P` |
| Saving your edits | `Cmd+S`, after **Review** if you like |
| Safe mode | The lock beside the connection's name |
| Query history | `Cmd+Y`, or `Ctrl+Shift+H` on Windows and Linux |
| The schema's diagram | `Cmd+Shift+D` |
| Different shortcuts | **Settings › Keymap** |
