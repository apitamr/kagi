# Troubleshooting

The problems people meet first, and the questions they ask.

## It won't open

**macOS says it can't verify Kagi.** Apple hasn't checked 0.17.1 and older, only the versions after. Get the latest one, or click **Done**, then **Open Anyway** in **System Settings › Privacy & Security**.

**Windows protected your PC.** Kagi isn't signed for Windows yet: the certificate costs money every year, and [sponsors](https://github.com/sponsors/apitamr) help pay for it. Click **More info**, then **Run anyway**.

**The AppImage does nothing.** It needs FUSE 2: `sudo apt install libfuse2`, or `libfuse2t64` on Ubuntu 24.04 and later.

## It won't connect

The connecting page names the step that failed. Start there.

| Step | Try |
| --- | --- |
| SSH tunnel | Run `ssh your-server` in a terminal. It has to sign in without asking anything: see [SSH and TLS](ssh-and-tls.md) |
| Signing in | Open the connection's form and type the password again. Check that this user may connect from your address |
| TLS | Try **Require** to see if only the certificate is the trouble. If so, give the server's CA file and go back to **Verify full** |

**Through SSH it can't find the host.** The host is looked up from the SSH server. For a database on that same server, use `localhost`.

**MQTT hangs up.** Check the port: 1883, or 8883 with TLS. A web dashboard's port won't do.

**S3 or MinIO refuses the request.** Check the region. For MinIO, turn on **Path-style**.

## I can't edit the rows

The bar under them says why. Usually the table has no primary key, the query joins tables or groups rows, or the connection is read-only.

## A dump fails

**The tool isn't found.** Install it: see [backup and restore](backup-restore.md#get-the-tools).

**`pg_dump` says the server version doesn't match.** Yours is older than the server. Install a newer one.

## Questions

**What does it cost?** Nothing, at home or at work, on as many computers as you like. There is no paid version.

**Can I change the font?** Yes, in **Settings › Appearance**. The editor has its own, in **Settings › Editor**.

**Is this the search engine?** No. Kagi is Japanese for key, and this Kagi opens databases. It has nothing to do with Kagi Search.

**Something is broken.** [Open an issue](https://github.com/apitamr/kagi/issues). Say which system, which version of Kagi and which database, and leave out passwords and private data. Security problems go [here](https://github.com/apitamr/kagi/security/policy) instead.
