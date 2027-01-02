# Desktop client

The desktop client `loom` runs on Linux with Wayland.

## Client configuration

The client reads `~/.config/loom/client.yaml`. It has these sections:

| Section | Contents |
| --- | --- |
| `hosts` | The oracles that the client paired with. See [Add an oracle](#add-an-oracle). |
| `appearance` | The theme, the UI and monospace fonts and sizes, and fallback fonts. A fallback font shows the glyphs that the monospace font does not have, for example Hangul in terminals. `wrap_lines` tells if file and diff views wrap long lines when they open. It is off by default. `host_colors` sets the color of each host by the name of its oracle and the name of the host. See [Host colors](#host-colors). |
| `keymap` | Changes to the default key bindings. |
| `check_for_updates` | Tells if the client looks for a newer release when it starts and one time each day. It is on by default. See [Updates](install.md#updates). |

To change the file in the client, click the gear button at the right of the title bar, press `ctrl-,`, or run **app: settings** in the command palette. The **Client settings** dialog sets the theme, the fonts and their sizes, the fallback fonts, the line wrap, the update check, and the key bindings. Write each key binding on one line as the keys, `=`, and the action, for example `ctrl-shift-k = loom::NewTerminal`. Click **Save** to write `client.yaml`. The theme and the fonts change immediately. Changes to key bindings apply when the client starts again.

The dialog does not show `hosts` and `host_colors`. Pair and remove oracles in the Codespaces panel, and set the color of a host with its palette button there. See [Host colors](#host-colors).

## About

To open the **About Loom** dialog, click the information button at the right of the title bar, or run **app: about** in the command palette. The dialog shows the version, the copyright, and the license of Loom. The list at the left has the license and the notice of Loom, and the Rust crates that the client is built from. Type in the field above the list to find a crate by its name, version, or license. Select an item to show its license texts at the right. **Source code** opens the repository of Loom in the browser.

## Key bindings

| Keys | Action |
| --- | --- |
| `ctrl-shift-p` | Command palette |
| `ctrl-,` | Client settings |
| `ctrl-n` | New session, in a dialog with the working directory |
| `ctrl-alt-n` | New codespace |
| `ctrl-p` | Find a session |
| `ctrl-alt-o` | Find an agent |
| `ctrl-shift-m` | Select the model |
| `` ctrl-` `` | New terminal |
| `ctrl-b` | Show or hide the Codespaces panel |
| `ctrl-shift-b` / `ctrl-shift-n` / `ctrl-shift-t` | Codespaces panel / Notes tab / tasks of the session |
| `enter` / `ctrl-enter` during a turn | Queue the message for the next turn / steer the running turn with it |
| `/` at the start of the message box | Show the [slash commands](sessions.md#slash-commands). `up` / `down` select a command, `enter` runs it, `tab` adds an argument, and `escape` closes the list. |
| `alt-left` / `alt-right` (or `ctrl-left` / `ctrl-right`) in the message box | Move the cursor to the previous / next word. Add `shift` to select. |
| `ctrl-shift-e` / `ctrl-shift-g` | Workspace files / git changes |
| `ctrl-tab` / `ctrl-shift-tab` (or `ctrl-pagedown` / `ctrl-pageup`) | Next / previous tab in the pane |
| `alt-1` … `alt-8` / `alt-9` | Tab 1 to 8 / the last tab in the pane |
| `ctrl-shift-pagedown` / `ctrl-shift-pageup` | Move the tab right / left |
| `ctrl-w` | Close the tab. Closing the tab of a session archives the session. You cannot close the terminal of a different client. |
| `ctrl-k` then an arrow | Split the pane |
| `ctrl-k ctrl-t` | Select a theme |
| `ctrl-s` | Save the file in a file view, or the notes in the Notes tab |
| `alt-z` | Wrap or unwrap long lines in a file or diff view |
| `ctrl-shift-v` | Show a Markdown file rendered, or its source |

The tab and panel keys also work in terminals. Thus, a terminal program does not get them, for example `alt-1` in readline. `ctrl-w`, `ctrl-b`, and `ctrl-p` go to the terminal.

The actions `loom::ToggleSessions`, `loom::ShowSessions`, and `loom::CloseSession` in a keymap still work. They are now `loom::ToggleCodespaces`, `loom::ShowCodespaces`, and `loom::ArchiveSession`.

## Codespaces panel

The Codespaces panel shows one row for each codespace of the paired oracles. A closed codespace does not show. Each row shows:

- The environment and the name of the codespace, for example `server / login`.
- The oracle, the host, the preset, the status, and the number of open sessions.
- An icon for what the sessions do, in this order: **needs approval**, **working**, **completed**. Without one of these, the icon shows the status of the codespace.

Click a codespace to show its tabs. The row of the codespace with the tabs that show is highlighted. See [Tabs of a codespace](#tabs-of-a-codespace).

Under **Oracles**, the panel shows each oracle and its status. Under each oracle, it shows the hosts of the oracle, and if each host is connected. See [Codespaces](#codespaces).

When the oracle or a host has an earlier version than the client, its row has a download button. Click it to update the component to the version of the client. See [Oracle, hosts, and agents](install.md#oracle-hosts-and-agents).

### Host colors

You can give each host a color. The color helps you to identify the codespaces of each host.

1. Under **Oracles**, click the palette button of the host.
2. Select a color.

The panel then shows the name of the host in this color. The name shows in each codespace of the host and under **Oracles**. The client keeps the colors in `appearance.host_colors` of `client.yaml`, by the name of the oracle and then the name of the host.

```yaml
appearance:
  host_colors:
    devbox:
      box-1: '#3b82f6'
      box-2: '#22c55e'
```

Each color must have the format `#rrggbb`. A host without a color has no mark. When you remove an oracle, the client removes the colors of its hosts.

Earlier versions gave the color to the oracle, for example `devbox: '#3b82f6'`. The client ignores a color of an oracle and removes it when it saves `client.yaml`.

### Tabs of a codespace

Each codespace has one group of tabs: a tab for each open session, and the tabs of its terminals, files, diffs, and [notes](sessions.md#notes-and-tasks-tabs). When you open a codespace, each session that is not archived gets a tab. When a session starts on a different client, it gets a tab too, but the focus does not move to it.

The icon of a session tab shows what the session does. The Changes, Tasks, and status bar items follow the session tab that is active, or the session tab that was active last. When a diff tab is active, they follow the session in its name.

The status bar shows the model, the reasoning effort, the policy action, and the comment guard of the session, and **Archived** for an archived session. To change a setting, click it and select a value. To restore an archived session, click **Archived**. You can also use the [slash commands](sessions.md#slash-commands), for example `/model` or `/unarchive`.

After the first response, the status bar also shows the context and the tokens that the session used. The context shows the tokens after the last response and the context window of the model, for example **48K / 1M**. Before the agent tells the context window, it shows only the tokens.

The **+** button of a pane opens a menu with **New session…**, **New terminal**, and **Notes**. The context menu of a session tab has **Rename…**, **System prompt**, and **Archive**.

**New session…** opens a dialog. **Name** is the title of the session. Without a name, the session gets its title from its first message. **Directory** is the [working directory](sessions.md#working-directory) of the session. The default is the root of the codespace. To select a different directory, click a directory in the list to open it, and click the up arrow to go to the parent directory. The list does not show hidden directories. If you type a branch in **Worktree branch**, the session works in a new git worktree of the repository in the directory. See [Worktree sessions](sessions.md#worktree-sessions).

Closing the tab of a session archives the session on the agent, and all clients close its tab. An empty session is deleted instead. To open an archived session again, see [Resume a session](#resume-a-session).

The client keeps the tabs and the panes of each codespace when it restarts. It does not read the layout of an earlier version; then it starts with no open tabs.

When you open a session, the client loads its latest 50 messages and tool calls. When you scroll to the top, it loads earlier items. The **Changes** panel loads the full session, to show all files that the session changed.

Each code block in an answer has a copy button. It copies the code without the fences. Each table has a copy button below it. It copies the table as Markdown. The Android app has the same buttons.

A `mermaid` code block in an answer shows as a diagram when the block is complete. See [Mermaid diagrams](#mermaid-diagrams).

Each of your messages has a copy button beside its rewind button. It copies the text of the message. In the Android app, long-press the message and choose **Copy**.

### Resume a session

1. Click **Resume** below the prompt box, run `/resume`, or run **session: resume** from the command palette.
2. Select a session. You can type to find a session by its title.

The list shows the archived sessions of the codespace, and the sessions of the closed codespaces of the same environment, newest first. Each item shows when the session last changed and where it is. When you select a session of a closed codespace, the agent copies it with its conversation and tasks into the current codespace. The session then leaves the list. See [Session archive](oracle.md#session-archive).

## Codespaces

An oracle keeps environments, presets, and codespaces. A codespace is a launched environment on the host of the environment. Each session runs in a codespace. See [Oracle](oracle.md) and [Hosts and codespaces](host.md).

### Add an oracle

1. Get a pairing link. For the first device, run `loom-oracle pair` on the oracle machine. For other devices, click **Add device…** on the **Devices** page of the oracle settings on a paired device.
2. In the desktop client, click the **Pair with an oracle** button in the header of the Codespaces tab, or run the command `hosts: pair with an oracle` from the command palette.
3. Type a name and paste the link.

The client keeps the oracle in `client.yaml` as a host of the kind `oracle`. It is the only kind of host:

```yaml
hosts:
- kind: oracle
  name: next
  url: wss://oracle.example.com
  host_id: 3b1f…
  host_key: Qm9i…
```

Loom no longer has the hosts of the kinds `local`, `ssh`, and `relay`. The client ignores them in `client.yaml` and writes a warning to its log. It removes them from the file when it saves the file.

The client then shows the oracle under **Oracles**, and its codespaces in the Codespaces panel. The lists come from the oracle. The client connects to the agent of a codespace only when you open the codespace.

### New codespace

1. Click **+** in the header of the Codespaces tab, or press `ctrl-alt-n`. If no agent is connected, `ctrl-n` also opens the dialog. When you paired more than one oracle, select the oracle.
2. Select the environment. The default environment of the oracle is selected at first.
3. Type the name of the codespace, for example `login`. The name has lowercase letters, digits, and dashes. Two open codespaces of an environment cannot have the same name. The codespace shows as `<environment> / <name>`.
4. Select the preset. The dialog starts with the defaults of the environment and shows them. For a value that the environment does not set, it uses the value of the last codespace of the environment. Each codespace needs a preset. The dialog shows the host of the environment and the model accounts of the preset.
5. Set the CPU limit and the memory limit in GiB, for example `4`. Type a value, or click **−** and **+**. When the host reported its size, the values stop at the CPUs and the memory of the host.
6. Optional: type the first message and select its model. The agent starts a session with this message when the codespace is ready.
7. Click **Create**.

A progress view shows the steps of the start. When the codespace is ready, click **Open**. The client shows the tabs of the codespace. If the codespace has no open session, the client starts a new session. The codespace does not clone repositories. The startup script of the environment can clone them. See [Startup script](host.md#startup-script).

### Codespace menu

The **…** button of a codespace opens its menu:

- **New session…** adds a session in the codespace, in the same dialog as above.
- **Show start progress** opens the progress view of a codespace that starts or that failed.
- **Rename codespace…** gives the codespace a new name. The codespace does not restart, and it keeps its sessions, terminals, and files. The rules for the name are the same as for a [new codespace](#new-codespace).
- **Update agent…** updates the agent of a running codespace to the version of the client. It is available when the agent has an earlier version. The agent restarts, its terminals end, and its sessions stay. The oracle refuses the update while a session works on a turn. See [Oracle, hosts, and agents](install.md#oracle-hosts-and-agents).
- **Stop codespace…** stops the codespace. Its sessions and terminals end, and its files stay.
- **Resume codespace…** starts a stopped codespace again and shows the start progress. A click on a stopped codespace also does this.
- **Close codespace…** shows the close guard. For each repository with unsaved work, select **Push** or **Discard**. A push of changed files needs a commit message. The client pushes the selected repositories and then tells the oracle to close the codespace. If a push fails, the codespace stays open.

When `/workspaces` has more than one repository, the **Changes** panel shows the changes of each repository under its directory name.

The model picker shows the account name of each model provider.

The tooltip of a codespace shows when the oracle stops it after a time without activity, and when it deletes a stopped codespace. See [Codespace lifecycle](oracle.md#codespace-lifecycle).

When the host of a codespace has an SSH destination, the client connects to the agent through SSH first. If SSH fails, it uses the relay of the oracle. See [SSH connections](host.md#ssh-connections).

### Oracle settings

You do all configuration of an oracle in the desktop client. Click the gear button next to the oracle under **Oracles**, or run **oracle: settings** in the command palette. The settings open in a dialog. Close it with Escape or the close button. If the dialog has unsaved changes, the client asks you before it discards them. Below the name of the oracle, the settings show its status and its version.

Each page shows its items with icons and short text. Move the pointer over an item to see more. The pencil button edits an item, and the **⋯** button opens a menu with the other actions, such as **Duplicate…** and **Delete…**.

| Page | Contents |
| --- | --- |
| Devices | One row for each paired device. A green dot shows a connected device, and **This device** marks the device that you use. **Add device…** shows a pairing link and a QR code. The **⋯** menu has **Rename…** and **Revoke…**. Below, **Open links** shows the pairing links that are not used yet. The **×** button cancels a link. |
| Hosts | One card for each host. A green dot shows a connected host. The card shows the number of codespaces, the CPUs, the memory, the storage driver, and the version of `loom-host`, with icons. Below, it shows only the problems from `loom-host check` and the Git providers that the host cannot reach. Move the pointer over an item to see more. **Add host…** shows a join link. The shield button runs the check again. **Update…** shows when a host has an earlier version than the client, and updates `loom-host`. The arrow button shows the details: one row for each check with its summary (the **ⓘ** icon shows that the row has notes), the Git providers, the settings, and the volumes. Click a setting, such as **No idle stop** or **No SSH**, to change it. The **+** button adds a volume, the trash button deletes a volume, and the refresh button reads the volume sizes. The **⋯** menu has **Check with Docker**, **Environment…**, **SSH destination…**, **Limits…**, and **Remove host…**. **Limits…** sets the maximum codespaces, the maximum running codespaces, the idle stop, and the retention of a host. See [Codespace limits](oracle.md#codespace-limits). |
| Environments | One card for each environment. The card shows the host, the open codespaces, the image, the features, the startup script, the volumes, the Git credentials, the secrets, and the defaults, with icons. **Default** marks the default environment. A warning shows when the host is offline. **New environment…** and the pencil button open the editor. Select the host. Under **Image**, set the base image, the environment variables, the features, and the setup script. Under **Startup script**, type the script that the agent runs once in each new codespace, for example to clone repositories. See [Startup script](host.md#startup-script). Under **Volumes**, add the volumes of the host with their paths. Under **Access**, select at most one Git credential for each Git provider, and add the secret variables and the secret files with **Add…**. See [Environment access](oracle.md#environment-access). Under **Defaults**, select the default preset and type the default CPUs and memory of new codespaces. When you save an environment, a notification shows the warnings of the oracle. The oracle refuses a change of the host while the environment has open codespaces. The hammer button builds the image on the host before you launch a codespace. The **⋯** menu has **Make default** (or **Clear default**), which makes an environment the first choice of the new codespace dialog; **Rename…**, which gives the environment a new name and keeps its codespaces and notes; **Duplicate…**, which makes a new environment with the settings of this environment, and optionally its notes, and opens it in the editor; and **Delete…**, which deletes the environment, its closed codespaces, and its notes. Below the environments, **Features** shows the features that environments can share, such as the installation of a tool. **New feature…** and the pencil button set the name, the variables, and the setup script of a feature. See [Features](host.md#features). |
| Git providers | One card for each provider, with its site, its route, and its Git name. Move the pointer over them to see the URLs and the email. The **+** button adds a Git credential, and the pencil button edits the provider. Below, one row for each Git credential, with its scope, login, expiry date, and the environments that use it. An icon shows the status of the credential. The expiry date is yellow for a token that expires in 14 days or less, and a red row shows a failed check. The shield button checks the token. The **⋯** menu has **Replace token…**, **Scope…**, and **Delete…**. |
| Models | One row for each model account, with its provider, kind, email or organization, the presets that use it, and when it changed. A red row shows an account that you must sign in to again. **Add account…** signs in with the browser or a device code, or adds an API key. The client catches the redirect of the browser when the provider uses a local URL. Otherwise, paste the code or the URL. The sign-in button signs in again, and the key button replaces an API key. |
| Secrets | One row for each secret, with the environments that use it. Move the pointer over them to see the variables and the files. You can set, replace, and delete a value. You cannot read a value. A value is one line in **Value**, or the content of a file in **File content**. **Add from file…** reads a file on this computer, for example `~/.kube/config`, as the value of a new secret. The pencil button replaces the value. |
| Skills | One row for each skill, with its files, the presets that select it, and its description. **New skill…** makes a skill with a `SKILL.md` template. **Import folder…** reads a skill directory on this computer. The pencil button opens the skill editor. See [Skill editor](#skill-editor). **Duplicate…** in the **⋯** menu copies a skill with a new name. |
| Presets | One row for each preset, with its model accounts and its skills. **New preset…** and the pencil button open `agent.yaml` and `AGENTS.md`, and show the skills of the oracle. `AGENTS.md` opens in a text editor. `agent.yaml` opens in a form. **Form** and **YAML** select the form or the text editor. See [Preset form](#preset-form). Select the skills of the preset below the editor. **Import from this computer…** reads `agent.yaml`, `AGENTS.md`, and the skills in `~/.config/loom`, and removes the sections that a preset cannot set, such as `skills.paths` and `git.credentials`. The preset selects the skills; the oracle gets the skills that it does not have when you save the preset. **Duplicate…** in the **⋯** menu copies a preset with a new name. |
| Audit log | The changes that devices, hosts, and the oracle made, newest first. **Show older entries** loads more. |

- The oracle validates each change when you save it. If it refuses the change, the form or a notification shows the reason.
- The local rules of a host are not in the client. They stay in the file on the host.
- The first device pairs with the link of `loom-oracle pair` on the oracle machine. After that, add the other devices on the **Devices** page.

### Preset form

The form shows the settings of `agent.yaml` in groups, such as **Model**, **Policy**, **Tools**, **Environment**, and **Telemetry**. Select a group on the left side of the form.

- An empty field uses the default value. The field shows the default value or an example in gray.
- When you set a value that is equal to the default, the form removes the setting from the file.
- **Model accounts** shows the model accounts of the oracle. Select them in the list. The form has no Git credentials and secrets. Set them in the access of the environment. See [Environment access](oracle.md#environment-access).
- **Rules** of the policy show each rule. You can add, edit, move, and remove rules.
- Lists have one item on each line. Variables, headers, and attributes have one `name=value` pair on each line.
- The form and the text editor change the same file. When you change a value in the form, the form writes the file again. The file then has no comments.
- `llm.providers` and `relay.cloudflare_access` are not in the form. Use the YAML view for these settings.

The client checks the file while you change it, and shows the first problem below the form. The oracle also checks the names of the accounts when you save the preset.

### Skill editor

The skill editor shows the files of a skill as a tree on the left side, and the selected file on the right side.

- Click a file to edit it. Click a selected directory to open or close it.
- **New file…** adds a file in the selected directory. Write `a/b.txt` to make the file `b.txt` in a new directory `a`.
- **Rename…** changes the path of the selected file or directory. **Delete** removes it. Right-click a file or a directory for the same actions.
- A dot (•) shows a file with changes. **Save** sends all files of the skill to the oracle.
- The editor shows a problem when `SKILL.md` is missing or has no description.

## Terminals

A terminal is open on one client at a time. Each client shows the terminals of the agent.

A terminal that a different client opened, such as the Android app, gets a tab in the active session of the agent. The title of the tab shows where the terminal is open. The tab shows the terminal dimmed.

- To move the terminal to this client, press **Take over**. The client gets the recent output, up to 128 KiB. The other client can take it back the same way.
- You cannot close this tab before you take over the terminal, because a closed tab stops the shell of the terminal.
- When you close the session of the tab, the tab moves to a different open session of the agent.

Terminals draw box drawing characters (U+2500 to U+257F), block elements (U+2580 to U+259F), the scan lines and corners U+23BA to U+23BF, and the powerline separators U+E0B0 to U+E0B8, U+E0BA, U+E0BC, and U+E0BE themselves instead of taking them from a font. Thus they fill the cell and join the characters next to them with any font. The client also comes with two fonts for symbols that the installed fonts often do not have: Symbols Nerd Font Mono for the icons of Nerd Fonts, and Noto Sans Symbols 2 for symbols such as ⏺. The client uses them, in terminals and elsewhere, for characters that the configured fonts and the fallback fonts do not have. A symbol font cannot be a fallback font in `appearance`, because the client uses only fonts with Latin letters there.

## Files

### Files panel

The **Files** tab of the right panel shows the workspace of the agent. The last item is `/tmp`, the temporary directory of the codespace. The functions of the panel also work in `/tmp`.

Click a folder to open it. Click a file to open it in a tab.

To make a folder, do one of these steps:

- Right-click a folder and choose **New folder…**. The new folder goes into this folder.
- Right-click a file and choose **New folder…**. The new folder goes next to the file.
- Click the new folder button above the files. The new folder goes into the selected folder.

To delete a file or a folder, right-click it and choose **Delete…**. The client asks before it deletes. A folder is deleted with everything in it. You cannot undo this. If you delete a symbolic link, the target of the link stays. You cannot delete `/tmp`.

If the deleted file is open in a tab, the tab stays open.

The other buttons above the files upload files, refresh the list, and close all folders.

### File viewer

Images (PNG, JPEG, WebP, GIF, BMP, TIFF, and icons) and PDF files up to 64 MB open in a viewer, not in the text editor. SVG files open as text.

The toolbar of the viewer has these functions:

- Zoom in and zoom out.
- Fit the image to the view, or fit the pages to the width.
- Show the image at its own size.

The viewer draws the pages of a PDF file when they scroll into view.

### Markdown files

Markdown files (`.md`, `.markdown`, `.mdown`, `.mkd`, `.mkdn`, and `.mdwn`) open rendered: with headings, lists, tables, code blocks with a copy button, and images. To edit the source, click the book button in the file view, press `ctrl-shift-v`, or run **view: toggle Markdown preview** in the command palette. Do the same again to show the file rendered with your changes. `ctrl-s` saves the changes in both views.

- A link to a web page or a mail address opens in your browser or mail program.
- A link to a file of the workspace opens the file in a tab. A relative link is relative to the folder of the Markdown file, and a link that starts with `/` is relative to the workspace, as on GitHub. Links outside the workspace and links to other schemes do nothing. In a Markdown file in `/tmp`, only links to files in `/tmp` open, and a link that starts with `/` is a full path.
- Images of the workspace come from the codespace, up to 64 MB each. Images on the web load from the web. The reload button of the file view also reads the images again.

#### Mermaid diagrams

A code block with the language `mermaid` shows as a diagram, in Markdown files and in answers. The client draws it on your machine, in the colors of the theme. The copy button copies the source of the diagram. Scroll sideways to see all of a wide diagram.

If the client cannot draw a diagram, it shows the source and the reason below it. Formulas (`$$…$$`) are not supported, and links in a diagram do nothing. The Android app shows the diagrams in answers in the same way, with the text in the system font.

### Download files

To copy a workspace file to your machine, do one of these steps:

- In the files panel, right-click the file and choose **Download…**.
- Click the download button in the file view.

Downloads work over all connections, also through a relay.

### Upload files

To copy files from your machine to the workspace, do one of these steps:

- Drag the files onto a folder in the files panel. If you drop the files on a file, they go into the folder of this file.
- In the files panel, right-click a folder and choose **Upload files…**.
- Click the upload button above the files. The files go into the selected folder.

If the folder has a file with the same name, the client asks before it replaces the file. A file shows in the workspace only after all of it arrives. A cancelled or failed upload does not leave files.

Uploads work over all connections, also through a relay. The Android app cannot upload files.

## Changes panel

The **Changes** panel shows the uncommitted changes in git of the [working directory](sessions.md#working-directory) of the session that shows. Without a session, it shows the changes of the workspace. It also shows the commits that the base branch does not have, and the files that these commits change. When the working directory is not the root, the top of the panel shows its name next to the branch.

The base is the upstream branch of the current branch, for example `origin/main`. If there is no upstream branch, the panel shows no commits.

Click a file to see its diff. Each working directory, for example each worktree, has one diff tab with the diffs of all files in the list. A click opens the tab and scrolls to the file. The name of the tab shows the directory and the session.

To see the diff of a file from the base to `HEAD`, click the file under **Committed since**. These diffs are in the same tab, below the uncommitted changes.

A robot icon shows the files that the session also changed with its tool calls.

When a session shows, two buttons at the top of the panel select the list. **Git** shows the changes in git, as above. **This session** shows the files that the session changed with its tool calls, in the order that it first changed them, with the lines added and removed. Click a file to see the diffs of all tool calls that changed it. The diff tab of the directory then shows the changes of the session, until you click a file in the **Git** list. Each button shows the number of files, and the **Changes** tab shows the number of the list that you selected. If the workspace is not a git repository, the panel shows only the changes of the session.

The Android app does not show the commits.

## Jobs

The **Jobs** tab of the right panel shows the [background jobs](sessions.md#background-jobs) of the agent. The tab label shows the number of jobs that run. To open it, you can also choose **panel: jobs** in the command palette.

Each job shows its command, its state, how long it ran, and its session. Running jobs come first.

- Click a job to open its output in a new tab. If the job already has a tab, the client shows that tab.
- Click the stop button of a running job to stop it.

The output tab shows the last part of the output, at most 2 MiB. While the job runs, the tab reads the new output every second. When the end of the output is visible, the tab scrolls to show the new lines. You can select and search the text. The tab also has buttons to wrap lines, copy the output, stop the job, and read the output again. The path of the full log file is below the header.

The card of a `shell` call that started a job shows the job number and its state, for example `job 3 · running`. Click it to open the output of the job.

The client asks you before an action stops running jobs:

- Archiving a session, also when you close its tab. Clearing a conversation.
- **Stop codespace…** and **Close codespace…** in the codespace menu.

## Ports

The **Ports** tab of the right panel shows the TCP ports on the agent host where programs of the agent user listen. To open it, you can also choose **panel: ports** in the command palette.

To forward a local port of this machine to a port of the agent host, do one of these steps:

- Click **Forward** on a port.
- Type a port or `host:port` in the field.

The forward uses the same port number if it is free on this machine. If not, it uses a different port. Each forward shows its local address, with buttons to open it in the browser, copy it, and stop it.

Forwards work over all connections, also through a relay. They continue after the client connects to the agent again.

The agent finds listening ports on Linux only. On other systems, type the port.
