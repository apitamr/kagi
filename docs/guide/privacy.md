# Privacy

What Kagi sends, and where it goes.

Kagi has no account, no ads and no telemetry. This is everything the app contacts:

| Who | What for | When |
| --- | --- | --- |
| Your servers | Your queries and edits, straight there or through your own SSH server | When you connect |
| GitHub | Is there a new version? | At start, then every six hours. Turn it off in **Settings › About** |
| OpenStreetMap | Street tiles under a map | Only if you turn on **Settings › Data › Street map** |
| MongoDB | Its backup tools | Only if you ask Kagi to download them |
| The AI service you set up | Your question, with your tables' and columns' names and your query, [never rows](assistant.md#what-is-sent) | Only when you ask the [assistant](assistant.md), which is off until you set it up |

A request to GitHub, OpenStreetMap or MongoDB shows them your IP address, as any request does. OpenStreetMap also learns which area you look at. None of your data goes along to those three.

If you scheduled a backup, Kagi also connects to that database when the backup is due.

## On your computer

- Passwords and the AI service's key are in [your system's keychain](passwords.md).
- Connections, settings, open tabs, query history and chats with the assistant are in Kagi's data folder, as plain text.

## This website

It counts page views with Vercel Web Analytics, without cookies. It also asks GitHub for the latest version's number.
