# helixnotes-cli

Sync a HelixNotes vault folder with a WebDAV server without the desktop app. It runs the same sync engine as the app, so conflict copies, the sync state in `.helixnotes/sync_state.json` and every safety check behave the same. It needs no GUI libraries.

```sh
cargo build --release -p helix-cli        # from src-tauri/; the binary is target/release/helixnotes-cli
```

## Use

Set a vault up once, from the folder that is to hold it:

```sh
mkdir ~/notes && cd ~/notes
helixnotes-cli init --url https://cloud.example.com/remote.php/dav/files/me/Notes --username me --password-stdin
# or, with a password file you already keep:  --password-file ~/.config/helixnotes/password
```

`init` makes the folder a vault (it creates the `.helixnotes` folder), writes the settings to `./.env` and the password to `.helixnotes/password` (both mode 600), and tests the connection. It will not overwrite an existing `.env` without `--force`. Then, from the vault's root folder, with no flags:

```sh
helixnotes-cli sync                    # sync once
helixnotes-cli sync --watch            # sync every 60 s (--interval N, at least 5)
helixnotes-cli status                  # last sync, last error, is a sync running now?
helixnotes-cli new "Weekly plan"       # create an empty note and print its path
helixnotes-cli conflicts               # list the "Note (conflict …).md" copies sync made
helixnotes-cli forget                  # forget the sync record: the next sync merges, deletes nothing
helixnotes-cli test                    # check the URL and login
```

### Already syncing this vault in the desktop app?

Nothing changes for the app: its WebDAV settings stay where they are, and it keeps syncing as before. To sync the same vault with the CLI as well (or instead):

1. Use the **same vault folder, server URL and username** as in the app's Settings → Sync. The sync record in `.helixnotes/sync_state.json` belongs to that server and user, so the CLI carries on from the app's last sync: nothing is downloaded again and no conflict copies appear. A different URL or user starts a fresh merge, which deletes nothing.
2. The CLI does not read the app's settings. Put the password (or app password) in a file only you can read and pass `--password-file`, or let `init --password-stdin` store it in `.helixnotes/password`. `init` refuses to overwrite an existing `.env`; `--force` replaces it.
3. The app and the CLI **take turns**. Both lock `.helixnotes/sync.lock` while syncing: a CLI sync that finds the app syncing exits with 3 and does nothing, and the app waits up to 30 seconds for a CLI sync to finish (otherwise its next sync tries again). On a file system that cannot lock, the app syncs as it always has, while the CLI refuses with an error.
4. To let the CLI do all the syncing, turn sync off for that vault in the app. To go back, turn it on again: the app also carries on from the shared record.

### Which vault

A command works on `--vault` (or `HELIXNOTES_VAULT`) if you give one, and otherwise on **the current folder, if it is a vault's root** (it has a `.helixnotes` folder). Nothing is searched for further up: from `~/notes/Work` you must say `--vault ~/notes`. That is deliberate. A sync uploads and deletes, so which folder it works on is never a guess.

A **sync only runs in a vault.** A folder with no `.helixnotes` is most often a drive that is not mounted (an empty mount point), or the wrong folder, and syncing it would download the whole server into it. `sync` refuses (exit 2) and says so. `helixnotes-cli init` makes it a vault, and `sync --init` does that and syncs in one step. A vault the desktop app made, or a copy of one, already has the folder.

Every setting is also a flag (`--url`, `--username`, `--password-file`, `--vault`) or an environment variable. The password is never a flag, so it stays out of the process list. It comes from `--password-file`, or else from `HELIXNOTES_WEBDAV_PASSWORD`.

### Progress

On a terminal, `sync` shows what it is doing:

```
⠙ [━━━━━━━━━━━╸───────────────────] 412/1200  ↑3 ↓18 ✕0  Work/Plans/Q4.md
```

It first reads the server and the vault, then steps through every file once: the bar is files looked at, the counters are uploads, downloads and deletions so far, and the last part is the file in hand (`⚠` joins them when both sides changed a note). `-v` also prints a line for each file that is transferred or deleted, with or without a terminal. `--no-progress` turns the bar off. The bar only draws when stderr is a terminal, so pipes, cron and agents see the same output as before, and `--json` output on stdout is never touched. The final summary says how long the sync took (`duration_ms` in JSON).

### Speed

Every folder on the server costs one round trip to list, and sync does that on every run, so a vault with many folders spends most of a small sync waiting. `sync` lists several folders at once (6 by default), the same as the app's Folder Request Parallelism setting. If a request fails while others run, the folders that did not finish are listed again one at a time, unless the error is final (a wrong login, a missing folder).

`--list-parallel N` (or `HELIXNOTES_LIST_PARALLEL`, 1 to 16) changes how many. Use `1` for a server that does not like concurrent requests; raise it for a server with high latency that handles load well. Uploads and downloads still go one file at a time.

### Settings file

Instead of exporting variables, put them in a `.env` file. The CLI reads `./.env` when there is one, or the file named by `--env-file`:

```sh
HELIXNOTES_WEBDAV_URL="https://cloud.example.com/remote.php/dav/files/me/Notes"
HELIXNOTES_WEBDAV_USERNAME="me"
HELIXNOTES_WEBDAV_PASSWORD_FILE="/home/me/.config/helixnotes/password"
HELIXNOTES_VAULT="/home/me/notes"
```

An unrelated `./.env` that cannot be read is skipped with a warning; one you name with `--env-file` must be readable. Because `./.env` is read without being asked for, do not run the tool in a directory whose `.env` you do not trust: it could name a different server. `--env-file` is the explicit alternative.

One `KEY=value` per line; `#` starts a comment; values may be quoted. There is no `$VAR` expansion, so use full paths. Only `HELIXNOTES_*` keys are used, so a shared `.env` cannot change anything else. A flag beats the environment, and the environment beats the file.

The first sync into an empty vault folder downloads everything; into a folder that already has notes, it merges both sides and deletes nothing.

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Done |
| 1 | Failed (the error is printed) |
| 2 | Bad usage, or something missing (no URL, no vault, a folder that is not a vault yet, an unreadable password file). Retrying changes nothing until you fix it |
| 3 | Another sync is already running on this vault; try again shortly |
| 4 | Stopped to protect your notes (see below); nothing was changed |

### JSON output

With `--json` every command prints one JSON object per line, errors included, so a log can be tailed or parsed:

```json
{"ok":true,"ts":"2026-10-27T18:22:28Z","summary":{"uploaded":1,"downloaded":0,"deleted_local":0,"deleted_remote":0,"conflicts":0},"changed":[{"path":"Work/Plan.md","event":"written"}]}
{"ok":false,"ts":"2026-10-27T18:22:29Z","code":"error","error":"Authentication failed (check username / app password)"}
```

`code` is `error`, `usage`, `locked` or `protected`. A usage error (a missing `--vault`, say) is JSON too when `--json` is on the command line. `changed` lists the files sync wrote (created or overwrote, `"written"`) or removed in the vault, relative to it. Without `--json` the summary names the files when there are five or fewer; `-v` names every file.

### If a sync stops to protect your notes (exit code 4)

Sync keeps both sides the same, so a vault that suddenly holds nothing (an unmounted drive, a stray `rm -rf`, a wrong folder) would look like "everything was deleted" and wipe the server, and the other way round. A sync therefore **stops, changing nothing, and exits with 4** in these cases. `--json` reports them as `"code":"protected"`.

**It would delete a lot** (at least 5 files and at least 20% of what it keeps in step, or all of a vault of 3 files or more). The message names a few of the files:

```
Error: Sync aborted to protect your notes: it would delete 20 of the 20 files it keeps in step from the server, because they are missing from this vault (for example Work/a.md, b.md, c.md and 17 more).
Usual causes: the vault folder was emptied, sits on a drive that is not mounted, or --vault points at the wrong folder (`helixnotes-cli status` shows which one it is).
If you removed them on purpose, run `helixnotes-cli sync --allow-deletes`.
```

| Whose files went missing | Most often | What to do |
|---|---|---|
| The vault's | A drive that is not mounted, the wrong `--vault`, an accidental delete | Put the files back (remount, restore, fix the path) and sync again: it carries on normally. If you did remove them on purpose, `sync --allow-deletes` for that run. |
| The server's | The server folder was cleared or restored from an old backup, or the URL points at another folder | Check the URL. To keep this vault's copy, `helixnotes-cli forget` and sync. If they really were removed there on purpose, `sync --allow-deletes`. |

**The server returned no files at all**, although this vault has synced before. No flag helps here, because nothing is being deleted: the server is empty or the URL is wrong. Check `HELIXNOTES_WEBDAV_URL`. If you cleared the server on purpose and want to upload this vault again, run `helixnotes-cli forget`, then sync.

**`forget`** drops what the last sync recorded for the vault (`.helixnotes/sync_state.json`) and nothing else, no notes. The next sync then treats both sides as new: it merges them and **deletes nothing**, and a note that differs on both sides is kept as a conflict copy. It is the way out when the server and the vault disagree about what has been synced. It waits if a sync is running (exit code 3).

Avoid `--allow-deletes` with `--watch`, where it would switch the protection off for good.

**An unmounted drive is not caught by this.** The sync record lives inside the vault, so an unmounted drive leaves an empty mount-point folder with no record. That looks like a brand-new vault, and the first sync downloads the whole server into it, onto the wrong disk. For unattended jobs, check the mount first, for example `mountpoint -q /path/to/vault && helixnotes-cli sync`.

An unreadable `.helixnotes/sync_state.json` is a protective stop too (exit 4); `forget` clears it.

### Edited notes get what the app would save

The app writes an `id` and a current `modified` date into a note every time you save it. A note edited by hand or by an agent has neither, so before each sync the CLI does the same for the notes **edited on this device since the last sync**: it adds front matter and an `id` where they are missing, and sets `modified` when it is older than the edit. Without an `id`, two devices that each save the note invent their own and the next sync makes a conflict copy; with a stale `modified`, the note stays low in the app's list.

Only those lines are written, as text edits, so every other key, comment and line of the note stays as it was. The file keeps its modification time. The sync prints which notes it updated (`--json` lists them under `front_matter`).

Left alone: a note sync downloaded or already uploaded and nobody edited since, however new its file time; a note whose front matter cannot be read safely (broken YAML, a byte-order mark, a multi-line `id`), which is named in the output and still synced; a note no sync has recorded that the server already holds (a copied vault, or one after `forget`), which is left to the sync so that the same file does not become a conflict; and `modified` on a note no sync has seen yet, where only a missing `id` or front matter is added.

When two devices change the same note, the note keeps the server's version and this device's version is saved beside it as `Name (conflict <date>).md`; `conflicts` lists them, and you merge and delete the copy by hand.

### Creating notes

`new` writes a note the way the app does: front matter with a fresh `id`, the file named after the title (`Title 1.md` if the name is taken), and the path printed on its own line, so `path=$(helixnotes-cli new "Idea")` works.

```sh
helixnotes-cli new "Q4 roadmap" --notebook Work/Plans         # folder is created when missing
echo "- [ ] first task" | helixnotes-cli new "Q4 roadmap" --stdin   # note text from stdin
helixnotes-cli new "Idea" --json      # {"ok":true,"path":…,"relative_path":…,"id":…,"title":…}
```

The note is written complete before it appears, so a sync running at that moment never uploads half of it, and several `new` calls at once (an agent starting a few) each get their own file: a taken name becomes `Title 1.md`, `Title 2.md`, and nothing is ever overwritten. Text without its own `# heading` gets the title as one; an empty note stays empty. Text you pipe in that **starts with front matter** is refused (it would end up as text under the app's block): pass the text without it, or write the file yourself at the path `new` prints.

The title is made safe for a file name: a newline, tab or other control character becomes a space (so a title an agent built from several lines still makes one clean note), characters a file name cannot hold become `-`, a leading dot is left out of the file name (the app hides dot-files, so the note would never be shown; the title itself keeps it), a trailing dot or space is dropped, and a very long title is cut to fit. A file name the sync would reject can never be made. The notebook must be a plain folder path inside the vault. `..`, absolute paths, links that lead outside the vault, and hidden folders (`.helixnotes`, `.git`, `node_modules`, ...) are refused, and nothing is created outside the vault along the way.

### Stopping

The first SIGINT or SIGTERM lets the sync in progress finish, then the program exits. A second one exits at once.

## Running it in the background

systemd (`~/.config/systemd/user/helixnotes-sync.service`):

```ini
[Service]
ExecStart=/usr/local/bin/helixnotes-cli sync --watch --interval 60
Environment=HELIXNOTES_VAULT=%h/notes
Environment=HELIXNOTES_WEBDAV_URL=https://cloud.example.com/remote.php/dav/files/me/Notes
Environment=HELIXNOTES_WEBDAV_USERNAME=me
Environment=HELIXNOTES_WEBDAV_PASSWORD_FILE=%h/.config/helixnotes/password
Restart=on-failure

[Install]
WantedBy=default.target
```

cron, if you prefer one sync per run (a run that finds another one going exits with 3 and does nothing):

```
*/5 * * * * HELIXNOTES_WEBDAV_PASSWORD_FILE=$HOME/.config/helixnotes/password helixnotes-cli sync --vault $HOME/notes --url … --username …
```

## Using it with an AI agent

The vault is a folder of Markdown files, so an agent reads and writes notes as ordinary files. The CLI only moves them to and from the server.

- **Starting a note.** `helixnotes-cli new "Title" --notebook Folder --stdin --json` creates a note with the app's front matter and the text you pipe in, and returns its path. Writing the file yourself works too.
- **Format.** A note is a `.md` file, optionally starting with YAML front matter (`id`, `title`, `tags`, `pinned`, `created`, `modified`). A note without front matter takes its title from the file name, so plain Markdown is fine. Sync adds only what the app would add (see above). Folders are notebooks.
- **Leave `.helixnotes/` alone.** It holds the sync state, attachments and app metadata.
- **Write files in one step.** Write to a temporary file in the same folder and rename it. A sync that runs while a file is half written can upload half a note.
- **Sync before reading and after writing.** `helixnotes-cli sync --json` is cheap to call; or leave `--watch` running and use `helixnotes-cli status --json` to see how fresh the vault is.
- **Conflicts.** If the same note changed on two sides, sync keeps both: the server's version under the original name and the local one as `Name (conflict …).md`. List them with `conflicts --json`, merge by hand, delete the copy, and sync again.
- **Deleting is real.** Removing a file removes the note on the server and on every other device at the next sync. Give an agent its own WebDAV folder and account (the URL can point at a subfolder), keep server-side trash or versioning on, and use a read-only account for an agent that should only read.
