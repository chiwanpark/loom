# Changelog

All notable changes to Loom are listed here, newest first. Versions follow [Semantic Versioning](https://semver.org). While Loom is on 0.x, a minor version may include breaking changes.

## Unreleased

### New features

- **Mermaid diagrams.** A `mermaid` code block shows as a diagram: in Markdown files and in answers in the desktop client, and in answers in the Android app. See [Mermaid diagrams](doc/desktop.md#mermaid-diagrams).

## 0.22.1

### Changes

- **Confirmation before a session is archived.** The desktop client and the Android app always ask before they archive a session, also when you close its tab. Before, they asked only when the session had running jobs.
- **Edits of files that changed.** The `edit` tool changes a file that a formatter or a command modified after the model read it, when the lines of the patch match the file. It tells the model about the other changes. The model must still read the file again before it writes, moves, or deletes it.
- **Fewer rejected patches.** The hunks of a patch can come in any order and can share unchanged lines. When a hunk does not match, the `edit` and `notes_edit` tools show the current lines of the closest place.
- **Unmatched patterns in zsh.** If `tools.shell.program` is zsh, the `shell` tool passes a pattern without a match to the command, as bash does. Before, zsh did not run commands such as `grep -r text --include=*.rs` and `echo ====`.
- **Unknown job IDs.** When the model uses the ID of a job that the session does not have, the `job_status` and `job_stop` tools list the jobs of the session.

### Fixes

- **Patches of many files with a wrong line count.** The `edit` tool no longer reads the header of the next file as a part of a hunk when the line count of the hunk is too high.

## 0.22.0

### New features

- **Web page of the oracle.** The oracle has a web page at its address. There you can edit `oracle.yaml` and restart the oracle, delete the stored sessions of closed codespaces, change the notes, and sign in to the model providers. You can also change the presets, skills, environments, hosts, Git providers, secrets, and devices. Run `loom-oracle pair --web` on the oracle machine, and open the link that it shows. A browser stays signed in for 30 days, or for the time in `web.session`. Set `web.enabled` to `false` in `oracle.yaml` to turn the page off.
- **Rename a codespace.** The menu of a codespace in the desktop client and the Android app has **Rename codespace**. The codespace does not restart, and it keeps its sessions, terminals, and files. The oracle must have this version too. See [Codespace menu](doc/desktop.md#codespace-menu).

### Changes

- **Fewer approvals for shell commands with variables in paths.** The harmful check finds the value of more variables and substitutions, such as `$(pwd)`, `$(mktemp -d)`, and `${OUT:-build}`, and follows loops and branches. If a part of a path stays unknown, the command runs without approval when the known part before it is in a safe directory, such as `/tmp/$name`. The check now also examines the commands in `$(...)`, so some commands ask for approval that did not before. See [Variables and substitutions in paths](doc/policy.md#variables-and-substitutions-in-paths).
- **Breaking: stricter durations in the configuration.** Durations no longer accept `M` for months, fractions of days or longer units, such as `1.5d`, and units that are repeated or not written from largest to smallest, such as `10m 1h`. A configuration file with such a duration does not load. Write `1month`, `36h`, and `1h 10m` instead.
- **Long durations are shown in days.** For example, 90 days is `90d` instead of `2months 29days 2h 52m 48s`. Loom still reads the old form.
- **Change the session settings in the desktop status bar.** Click the model, the reasoning effort, the policy action, or the comment guard in the status bar to change it, and click **Archived** to restore the session. The slash commands still work. See [Tabs of a codespace](doc/desktop.md#tabs-of-a-codespace).
- **Telemetry only for Claude models.** The agent exports only the activity of Claude models, of any provider. It exports nothing for other models, such as GPT, also when `telemetry.model_costs` has their prices. A new session counts at its first prompt for a Claude model. See [Claude models only](doc/telemetry.md#claude-models-only).

### Fixes

- **Arrow keys in the model picker of the desktop client.** The up and down arrow keys select a model, and Enter chooses it, as in the other pickers. Before, you could choose a model only with the mouse. The filter now also finds the display name and the account of a model.
- **Cost of new Claude models in the telemetry.** The agent knows the prices of Claude Opus 5.6 and Sonnet 5.6, which had no cost before. An Anthropic model without a price gets the price of the closest model of its family. See [Cost](doc/telemetry.md#cost).
- **Compactions in the telemetry.** Each compaction adds the `compaction` event of Claude Code, with its trigger, its result, and the tokens before and after it. See [Compaction](doc/telemetry.md#compaction).
- **Requests for the notes in the telemetry.** The requests that clean up and merge the notes now add their tokens and cost, with `query_source: notes`.

## 0.21.0

### Changes

- **Worktrees share disk space with their repository.** The agent makes the worktree of a session as a copy-on-write clone of the repository, also with the ignored build folders, such as `target` and `node_modules`. This needs GNU `cp` and a file system that can clone files, such as btrfs, XFS, or ZFS. Without them, and for repositories with submodules, the agent makes a normal worktree as before. See [Worktree sessions](doc/sessions.md#worktree-sessions).

### Fixes

- **Notes of worktree sessions.** A session in a worktree now uses the notes of its repository. Before, it had its own notes, which other sessions did not see. When the agent starts, it adds these separate notes to the notes of the repository. See [Notes](doc/sessions.md#notes).
- **Notes that you edit in a codespace.** When you archive a session, the agent also sends the notes that only you changed to the oracle, so new codespaces get them. Before, it sent them only when the codespace stopped or closed.
- **Notes when a codespace stops or closes.** If the agent cannot send the notes of one directory, it still sends the notes of the others.

## 0.20.0

### New features

- **Make folders and delete files in the Files panel.** The desktop client and the Android app can make a folder, and delete files and folders. They ask before they delete, and you cannot undo it. The agent of the codespace must have this version too. See [Files panel](doc/desktop.md#files-panel) and [Changes and files](doc/android.md#changes-and-files).
- **`/tmp` in the Files panel.** The Files panel of the desktop client and the Android app also shows `/tmp` of the codespace, below the workspace. You can open, download, and delete its files. The agent of the codespace must have this version too.
- **Download files in the Android app.** Each file in the **Files** panel, and the viewers of files, images, and PDF files, have a download button. It asks where to save the file. See [Changes and files](doc/android.md#changes-and-files).

### Changes

- **More tool directives in the comment guard.** The comment guard allows the query annotations of sqlc, such as `-- name: GetUser :one`, and the control comments of ty, Pyrefly, pytype, and Pyre. See [Comment guard](doc/comment-guard.md).

### Fixes

- **The buttons of the right panel in the desktop client.** The buttons of the **Codespaces** and **Files** tabs have their own row below the tabs, and the button that hides the panel always shows. Before, they were cut off when the panel had its default width.
- **Uploaded files in the Files panel of the desktop client.** An uploaded file shows as soon as the upload is complete. Before, it sometimes showed only after the next refresh.
- **Line numbers in selected code in the Android app.** When you select all in the file viewer or in a diff, the app no longer copies the line numbers with the code.

## 0.19.0

### Added

- Give codespaces the sign-in of the Antigravity CLI ([055b41b](https://github.com/chiwanpark/loom/commit/055b41b1a44cbc0327e20ec22091ec1cde00db49))
- **llm:** Set the cc_entrypoint label of the Anthropic billing block ([42810c0](https://github.com/chiwanpark/loom/commit/42810c00ec82a06438b955696f24ca6c9d9d27df))

### Fixed

- **android:** Keep a streamed answer in place while its text parses ([4533968](https://github.com/chiwanpark/loom/commit/453396820e419dee21e3cda8bbbf63f1ab9538e2))
- **telemetry:** Report cost and the request attributes of Claude Code ([0c05802](https://github.com/chiwanpark/loom/commit/0c058020452cab51572f1436e1c749c3e734d1a9))
- **android:** Show the output of a job in its own view ([6b2e84e](https://github.com/chiwanpark/loom/commit/6b2e84e79321fd63f1f0928e4bccb6d440027144))

## 0.18.0

### Upgrade notes

- **`job_wait` is now part of `job_status`.** The `job_wait` tool is removed. To wait for a background job, the model calls `job_status` with `wait`, the longest time to wait in seconds. When the time runs out, the tool shows the state of the job and the end of its output. The system prompt tells the model to end its turn instead of waiting when it has nothing else to do, because the message about the ended job starts a new turn. A policy rule for `job_wait` no longer matches any tool. See [Background jobs](doc/sessions.md#background-jobs).

### New features

- **The system prompt shows the git branch.** When the working directory of a session is in a git repository, the environment section of the system prompt shows its branch, or the commit when no branch is checked out.

### Changes

- **Copy your messages in the desktop client.** Each of your messages in a conversation has a copy button beside its rewind button. It copies the text of the message. See [Tabs of a codespace](doc/desktop.md#tabs-of-a-codespace).
- **Shorter, more readable notes.** The instructions of the agent are shorter. They tell it to write only what is hard to find again, one short fact per bullet, and no results of single runs. The cleanup after an archive also removes the results of single runs and splits lines with several facts. See [Notes](doc/sessions.md#notes).
- **No comments section in the system prompt.** The system prompt no longer tells the model not to add comments when the comment guard is on. The guard still checks each change of the `edit` and `write` tools and tells the model which comments to remove. See [Comment guard](doc/comment-guard.md).
- **Shorter system prompt and tool descriptions.** The system prompt, the descriptions of the tools, and the prompts for summaries, notes cleanup, and web search are shorter and simpler. The system prompt describes Loom as an agent for any work in the workspace, such as software development, data analysis, research, and the operation of systems and services, not only as a coding agent. The system prompt and the tool results put paths, tool names, and the git branch in backticks.

### Fixes

- **The New session sheet of the Android app with the keyboard.** When the keyboard is open, the list of directories gets shorter, so the **Worktree branch** field and the **Create** button stay above the keyboard. Before, the keyboard hid them.

## 0.17.0

### New features

- **Tool calls run at the same time.** When the model makes several tool calls in one response, the agent runs them at the same time instead of one after another, and the system prompt tells the model so. Each call still goes through the policy, and the session shows **Waiting for approval** while any of the calls waits for your approval. The model gets the results in the order of its calls. To run the calls one after another as before, set `tools.parallel_calls` to `false`; the agent settings of the clients have a check box for it. See [Tool calls](doc/sessions.md#tool-calls).

## 0.16.0

### Upgrade notes

- **`tools.allowed_dirs` is removed.** The agent ignores the setting and writes a warning in its log. To read and change files in these directories without approval, add them to `policy.harmful.allow_paths`. Changes by shell commands in these paths are then not harmful either. See [Agent configuration](doc/configuration.md#tools).

### Changes

- **The file tools follow the policy outside the workspace.** The `read`, `edit`, and `write` tools no longer refuse paths outside the workspace. The policy decides on these calls as on shell commands: a call on a path outside the workspace can be harmful, so `allow` asks for your approval and `allow_harmful` runs the call. A read outside the workspace can be harmful too, because the file can have private data. Calls in the temporary directories and in `policy.harmful.allow_paths` are not harmful, and reads in the directories of skills are not harmful either. See [Harmful tool calls](doc/policy.md#harmful-tool-calls).

## 0.15.0

### Changes

- **Controls that fit the values in the desktop client.** CPUs, memory, sizes, counts, and the number settings of presets have number fields with **−** and **+** buttons. Memory and volume sizes are in GiB, and the CPUs and the memory of a codespace stop at the size of the host. The features of an image are a list that you add to and put in sequence with arrow buttons. The fonts in **Client settings** come from a list of the installed fonts, with a search field, and the fallback fonts are a list in sequence. **New session** and **Change the working directory** show the directories of the codespace: click a directory to open it. See [New codespace](doc/desktop.md#new-codespace).
- **The same controls in the Android app.** On the **New codespace** screen, the CPUs and the memory in GiB have **−** and **+** buttons and stop at the size of the host. For a new session and for `/cd` without a path, the app shows the directories of the codespace. See [New codespace](doc/android.md#new-codespace).
- **Box drawing and symbols in the desktop client.** Terminals draw box drawing characters, block elements, and powerline separators themselves, so lines join without gaps between cells with any font. The client comes with Symbols Nerd Font Mono and Noto Sans Symbols 2, so symbols such as ⏺ and the icons of Nerd Fonts no longer show as squares when no installed font has them. The **About** dialog lists the two fonts with their licenses. See [Terminals](doc/desktop.md#terminals).
- **Codespace images name their environment.** The description of an Incus image that a host builds has the name of the environment, for example `Loom image of the environment rust from images:debian/13`. The alias stays `loom-image-<hash>`, so the existing images stay in use. See [The codespace image](doc/host.md#the-codespace-image).
- **Archived worktree sessions give back their worktrees.** When you archive a worktree session, the agent removes its worktree if it has no uncommitted changes. The branch stays. When you unarchive or resume the session, the agent makes the worktree again on the same branch. If the branch was deleted, the agent makes a new branch with the same name from the current branch of the repository, and tells the session and its model. Before, the clients could not delete a session, so worktrees were never removed. See [Worktree sessions](doc/sessions.md#worktree-sessions).

### New features

- **Rendered Markdown files in the desktop client.** A Markdown file opens rendered, with its images, tables, and code blocks. The book button or `ctrl-shift-v` switches to the source to edit it, and back. Links to files of the workspace open them in a tab. See [Markdown files](doc/desktop.md#markdown-files).
- **A name for a new session.** The **New session** dialog of the desktop client and the Android app has a **Name** field. The name is the title of the session; without a name, the session gets its title from its first message, as before. See [Tabs of a codespace](doc/desktop.md#tabs-of-a-codespace).
- **Worktree sessions in the Android app.** The **New session** sheet of the Android app has a **Worktree branch** field, as on the desktop. See [Worktree sessions](doc/sessions.md#worktree-sessions).

## 0.14.0

### Upgrade notes

- **Update the oracle, the hosts, the agents, and the clients together.** The protocol version of the agents is now 27, and the commands and the events of the oracle changed. A component of this version does not work with a component of an earlier version.
- **Workspaces become environments.** When the oracle starts, it changes each workspace to an environment with the same name. The environment gets the host, the volumes, the access, and the defaults of the workspace, and the image of the environment that the workspace used. The codespaces and the notes of the workspace move to the environment. When a workspace had two or more Git credentials for one Git provider, the environment keeps the first. Codespaces no longer clone repositories: to clone them in new codespaces, add `git clone` to the startup script of the environment. See [Upgrade from workspaces](doc/oracle.md#upgrade-from-workspaces).

### Changes

- **Workspaces are removed. A codespace is a launched environment.** Each environment now has a host, an image, a startup script, volumes, environment variables and secret files from secrets, Git credentials, and the default preset, CPUs, and memory. Edit all of them on the **Environments** page of the oracle settings in the desktop client. The **Workspaces** page, the **New workspace** screen of the Android app, and the repository search are removed. The oracle refuses a change of the host of an environment while the environment has open codespaces, or while a volume of the environment is not on the new host. See [Environments](doc/oracle.md#environments).
- **Codespaces have names.** In **New codespace**, select the environment and type a name, for example `login`. The codespace shows as `<environment> / <name>`. Two open codespaces of an environment cannot have the same name. The repository and branch fields are removed. The default environment is the first choice in the dialog. See [New codespace](doc/desktop.md#new-codespace).
- **Startup script.** An environment can have a startup script. The agent runs it with `bash` once, when the codespace is created, as the user `dev` in `/workspaces`, after the secrets, the secret files, and Git are ready. Use it to clone and prepare repositories. When the script fails, the codespace starts with a warning. See [Startup script](doc/host.md#startup-script).
- **One Git credential for each Git provider.** The access of an environment has at most one Git credential for each Git provider. The codespace signs in `gh` and sets the Git identity for each provider.
- **The working directory of a codespace is `/workspaces`.** The agent finds the Git repositories in `/workspaces` and in its subdirectories, two levels deep. The **Changes** panel shows the changes of each repository under its directory.
- **Notes for each directory.** The notes belong to a directory in `/workspaces` of an environment, for example `/workspaces/server`. A session uses the notes of its working directory, and the **Notes** tab shows the notes of the working directory of the active session. An agent puts its earlier notes in the notes of the directory that the environment had for its notes. The control service has the new `list_notes`, `get_notes`, and `set_notes` commands. See [Notes](doc/oracle.md#notes) and [Notes](doc/sessions.md#notes).
- **The harmful check covers all of `/workspaces`.** Changes anywhere in `/workspaces` are inside the workspace, also when the working directory of the session is a subdirectory. The `.env` files and the `.git` directory are protected at the root of each repository in `/workspaces`. See [Harmful tool calls](doc/policy.md#harmful-tool-calls).
- **The Changes panel shows the working directory of the session.** On the desktop and in the Android app, the panel shows the uncommitted changes of the working directory of the session that shows.
- **The session archive belongs to the environment.** **Resume** lists the sessions of the closed codespaces of the same environment.
- **Removed commands.** The control service no longer has the workspace commands, `search_repositories`, and `list_branches`. See [Control service](doc/oracle.md#control-service).
- **Simpler host cards.** On the **Hosts** page of the desktop client, each host card uses icons and short text. A collapsed card shows only the problems. The details show one row for each check, and the notes of a check show when you move the pointer over it. The settings of a host are buttons that open their forms, and the volumes have icon buttons. See [Oracle settings](doc/desktop.md#oracle-settings).
- **Short host checks.** Each result of `loom-host check` has a short summary and notes. The `instances` check is now `codespaces`: it counts only the containers of Loom codespaces of this oracle, and the running ones. Other containers on the host are not counted. See [The codespace image](doc/host.md#the-codespace-image).
- **Simpler settings pages.** The other pages of the oracle settings in the desktop client also use icons and short text. Devices, model accounts, secrets, skills, presets, and features show as rows in one list. Environments and Git providers show one card each. Move the pointer over an item to see more. Edit, check, and prebuild are icon buttons, and the other actions, such as **Duplicate…** and **Delete…**, are in the **⋯** menu. Problems, such as an offline host or a failed check of a token, show as one row with an icon. See [Oracle settings](doc/desktop.md#oracle-settings).

### New features

- **Default environment.** On the **Environments** page of the desktop client, **Make default** makes an environment the first choice of the **New codespace** dialogs, and **Clear default** clears it. The oracle has the new `set_default_environment` command. See [Control service](doc/oracle.md#control-service).
- **A working directory for each session.** **New session** asks for the working directory of the session. The default is `/workspaces`. `/new <directory>` starts a session in a directory, and `/cd <directory>` changes the directory of a session when no turn runs. Shell commands start in the working directory, and the system prompt has the `AGENTS.md` files of the directories between `/workspaces` and the working directory. See [Working directory](doc/sessions.md#working-directory).
- **Worktree sessions.** In the **New session** dialog of the desktop client, type a branch in **Worktree branch**. The agent makes a git worktree of the repository in the directory, with the new branch, in `/workspaces/worktrees`. The session works in the worktree and uses the notes of the repository. When you delete the session, the agent removes a worktree without uncommitted changes. See [Worktree sessions](doc/sessions.md#worktree-sessions).

### Fixes

- **Changes of a SHA-256 repository without commits.** In a Git repository that uses SHA-256 object IDs and has no commits yet, the **Changes** panel showed an error. Now it shows the changes of the repository, as for a SHA-1 repository.

## 0.13.0

### Upgrade notes

- **Update the agents and the clients together.** The protocol version is now 25. A client of this version does not work with an agent of an earlier version, and the opposite.

### New features

- **About dialog with the licenses of dependencies.** The desktop client has an **About Loom** dialog: click the information button in the title bar, or run **app: about** in the command palette. The Android app has an **About** screen in the menu of the start screen. Both show the version, the copyright, and the license of Loom, its notice, and the license texts of each Rust crate, font, and Android library that the client is built from. See [About](doc/desktop.md#about) and [About](doc/android.md#about).
- **The model waits for a background job without blocking you.** When its next step needs the result of a job, the model calls the new `job_wait` tool, and the session shows **Waiting for a job**. A steering message or the end of a different job stops the wait, so you can ask something while a long job runs, for example a data generation or a GPU test. A queued message still waits until the turn is complete. See [Background jobs](doc/sessions.md#background-jobs).

### Changes

- **The notes keep knowledge about the workspace, not a log of the work.** The agent now writes facts that stay true under headings for their topics: how to set up, build, test, and run the project, the conventions, your preferences, and known problems with their workarounds. It does not write statuses, plans, branches, commits, pull requests, or CI results there. The state of the work in a session goes into its task list. The cleanup after an archive removes the progress and the history of the work from the lines that the session added. The notes that you have now do not change: edit them to remove the old status sections. See [Notes](doc/sessions.md#notes).
- **The guidance about background jobs is in the system prompt.** The descriptions of the `shell` and `job_status` tools and the results of a started or moved job are shorter. The system prompt tells the model to wait with `job_wait`, not with `sleep`. A message about an ended job also lists the jobs that still run.
- **The `instructions.system_prompt` setting is removed.** The agent always uses its built-in instructions. To give the model more instructions, use the `AGENTS.md` file of a preset or of the workspace. An agent ignores the setting in an existing configuration file or preset, and logs a warning. The oracle and the desktop client refuse a new or changed preset that has the setting. The **System prompt** field is removed from the agent settings.
- **The date in the system prompt is in KST.** The environment section of the system prompt shows the date in KST (UTC+9), for example `2026-12-05 (KST)`. Before, it showed the date in UTC.

## 0.12.0

### Upgrade notes

- **Update the oracle before the clients.** An earlier oracle ignores the repositories and the branches that you choose in **New codespace**: it clones all of the repositories on one branch. It also ignores the features of an environment.

### New features

- **Environment features.** A feature is a setup script and environment variables that many environments can use, for example the installation of zsh, btop, Rust, Java, or Python. Define the features below the environments on the **Environments** page of the oracle settings, and select the features of an environment in its **Edit…** form. The image build runs the setup scripts of the features in their sequence, and then the setup script of the environment. Update the oracle before you use features: an earlier oracle does not know them, and the desktop client then does not show them. See [Features](doc/host.md#features).
- **Repositories and branches of a new codespace.** In the **New codespace** dialog of the desktop client and the Android app, each repository of the workspace has a check box, a **Base branch** field, and a **Branch** field. Clear the check box to not clone that repository. You must select one repository or more. An empty **Branch** uses `loom/<codespace>`, as before. The one **Branch** field for all repositories is removed. Two open codespaces of a workspace cannot use the same branch in the same repository. See [New codespace](doc/desktop.md#new-codespace).
- **Select and copy text in the Android terminal.** Touch and hold to select a word, and drag without lifting the finger to make the selection larger. Drag a handle to move one end of the selection; the terminal scrolls back when you drag past the top or the bottom. The toolbar above the selection has **Copy** and **Select all**. A tap or typing removes the selection, and Ctrl+Shift+C on a hardware keyboard copies it. Before, you could only copy all of the screen with **Copy the screen**. See [Terminal](doc/android.md#terminal).

### Changes

- **The setup script of an environment is in its Edit… form.** The **Setup script** button of an environment is removed. **New environment…** and **Edit…** show the setup script in a code editor below the other settings.

### Fixes

- **`/continue` after the output token limit.** When a response of the model hits its output token limit, the turn now fails, and `/continue` lets the model go on. Before, the turn completed with only a warning, and `/continue` refused it. The agent does not run the tool calls of such a response, because their arguments can be incomplete. The model gets an error that asks for smaller calls, for example a large file written in parts. See [Continue a turn](doc/sessions.md#continue-a-turn).

## 0.11.0

### Upgrade notes

- **Update the agents and the clients together.** The protocol version is now 24. A client of this version does not work with an agent of an earlier version, and the opposite.

### New features

- **Slash commands.** Type `/` in the prompt box of the desktop client or the Android app to see the commands of the session: `/compact [focus]`, `/clear`, `/continue`, `/model`, `/effort`, `/policy`, `/comment-guard`, `/rename`, `/new`, `/resume`, `/archive`, `/unarchive`, `/system-prompt`, and `/help`. A command without its optional argument opens a dialog. See [Slash commands](doc/sessions.md#slash-commands).
- **Focus of a compaction.** `/compact` can have a focus, for example `/compact the API changes`. The summary keeps more about the focus.
- **Continue a turn.** `/continue` starts a new turn without a new message after a turn that failed, that you stopped, or that an agent restart stopped. See [Continue a turn](doc/sessions.md#continue-a-turn).
- **New session screen in the Android app.** A card above the prompt box shows the tool call that waits for approval, with large **Allow**, **Always**, and **Deny** buttons, and the phone vibrates when a new call waits. Completed tool calls in a row show as one group with their names and changed lines, and each tool call shows its command or path. You can attach images to a message. The buttons in the prompt box show and change the model, the reasoning effort, the action for tool calls, and the comment guard. The model button also shows the context used and the context window of the model, for example **48K / 1M**. `/model`, `/effort`, `/policy`, and `/comment-guard` without an argument open a panel at the bottom of the screen. During a turn, tap the arrow to queue a message, or touch and hold it to steer the turn. See [In a session](doc/android.md#in-a-session).
- **"Needs you" on the Android start screen.** The sessions that wait for approval, and the completed sessions that you did not see yet, show first on the start screen. Tap one to open it. In a codespace, tap the title in the top bar to change to a different session or terminal, or to start one. This list replaces the row of tabs. See [Codespaces](doc/android.md#codespaces) and [Sessions](doc/android.md#sessions).
- **Buttons on Android notifications.** A notification of a tool call has **Allow** and **Deny**, and a notification of a complete or failed turn has **Reply**. Each button asks you to unlock the phone first. See [Notifications](doc/android.md#notifications).
- **Review changes on Android.** The Changes panel shows the number of changed files and lines. In a diff, swipe to the side or use the arrows at the bottom to go to the next file. See [Changes and files](doc/android.md#changes-and-files).
- **Better terminal keys on Android.** The key row has Ctrl+C and Paste. Ctrl and Alt can lock, and the arrow keys repeat while you hold them. See [Terminal](doc/android.md#terminal).
- **Client settings dialog.** The desktop client has a dialog that changes `client.yaml`: the theme, the fonts, the fallback fonts, the line wrap, the update check, and the key bindings. Open it with the gear button in the title bar, `ctrl-,`, or **app: settings**. The theme and the fonts change immediately, also in open terminals. See [Client configuration](doc/desktop.md#client-configuration).
- **Context window in the desktop status bar.** The context in the status bar of the desktop client also shows the context window of the model, for example **48K / 1M**.
- **Session changes in a git workspace on the desktop.** The Changes panel of the desktop client has **Git** and **This session** buttons, as the Android app has. **This session** shows the files that the session changed with its tool calls, also in a git repository. Before, the desktop showed them only when the workspace was not a git repository. See [Changes panel](doc/desktop.md#changes-panel).

### Changes

- **Workspaces keep the default branch of each repository.** When you save a workspace, the oracle sets an empty base branch of a repository to the default branch that the Git provider tells. If it cannot find the default branch, the base branch stays empty and the oracle gives a warning. In the desktop client, a repository that you add from the search shows its default branch as the base branch, and you can change it with **Edit…** before you save. See [Git providers](doc/oracle.md#git-providers).
- **Notes in a tab.** The notes of the agent open in a tab of the codespace, not in a panel, so long notes have more space. In the desktop client, press `ctrl-shift-n`, or choose **Notes** in the **+** menu of a pane. The right panel does not have a **Notes** tab any more, and **panel: notes** in the command palette is now **agent: notes**. In the Android app, choose **Notes** in the session list or in the menu of the top bar; the panel sheet does not have **Notes** any more. The Android app shows the notes in an editor with line numbers, like the file viewer, and the save and reload buttons are icons in the top bar. See [Notes and Tasks tabs](doc/sessions.md#notes-and-tasks-tabs) and [Notes](doc/android.md#notes).
- **Shell commands of different sessions run at the same time.** A `shell` call no longer waits until the `shell` calls of other sessions of the agent end. The `read`, `edit`, and `write` calls of other sessions also no longer wait for a running command. The agent still finds a file that a command changed after a session read it, and refuses an edit of that file until the session reads it again.
- **No "Open pull request" menu item.** The codespace menu of the desktop client and the Android app does not have **Open pull request** any more. See [Codespace menu](doc/desktop.md#codespace-menu).
- **Session controls move to slash commands.** The desktop client does not have the **Compact** and **Clear** buttons below the prompt box any more. The model, the reasoning effort, the policy action, the comment guard, and **Archived** in the status bar only show the values; their tooltips name the command that changes them. The Android app does not have **System prompt**, **Compact the context**, **Clear the conversation**, **Rename the session**, and **Archive the session** in the menu of a session any more. `ctrl-shift-m` and **session: choose model** still select the model on the desktop.
- **Clear asks only when jobs run.** `/clear` clears the conversation immediately. It asks you first only when background jobs of the session run, because the agent stops them.
- **Dialogs ask before they discard changes.** In the desktop client, when you close a dialog with changed values with Escape, the close button, or a click outside it, the client asks you first. Click **Discard** to close the dialog, or **Keep editing**.
- **Oracle settings in a dialog.** The oracle settings of the desktop client open in a dialog, and no longer replace the panes. Unsaved changes do not stay when you close the dialog: the client asks you before it discards them. See [Oracle settings](doc/desktop.md#oracle-settings).

### Fixes

- **Enter in a dialog of the desktop client.** Enter in a text box no longer closes the dialog. Before, Enter closed the dialog of a setting even when the oracle refused the value, and closed the **New codespace**, **Close codespace**, **Add repository**, and **Choose a model** dialogs without a result.

## 0.10.0

### Upgrade notes

- **Update all components together.** The oracle, the hosts, the agents, and the clients of this version do not work with components of an earlier version. Update all of them at the same time.
- **Skills of the oracle.** The oracle now keeps skills apart from presets. When it starts, it moves the skill files of each preset to skills of the oracle, and the presets select them. Update the desktop client with the oracle: a client of an earlier version cannot save a preset with skill files. A preset cannot set `skills.paths` any more, and the preset form has no **Skill directories** field. A saved preset with `skills.paths` keeps working, but remove `skills.paths` before you save it again. See [Skills](doc/oracle.md#skills).
- **No sandbox for shell commands.** The agent does not have the `landlock` and `bubblewrap` sandbox any more. `sandbox.max_output` is now `tools.shell.max_saved_output`, and `sandbox.writable` is now `policy.harmful.allow_paths`. The agent still reads a file with the `sandbox` section: it moves these two settings, ignores `sandbox.backend` and `sandbox.network`, and writes a warning in its log. An import of a preset also moves them. Remove the `sandbox` section from your files. The preset form has no **Sandbox** section. See [Sections](doc/configuration.md#sections) and [Paths](doc/policy.md#paths).
- **Access of a workspace.** Git credentials, secret variables, and secret files are now settings of a workspace, not of a preset. When the oracle starts, it copies them to each workspace from the default preset of the workspace. If the workspace has no default preset, the oracle uses the preset of the newest codespace of the workspace. It does not combine the access of different presets. Then it removes `git.credentials`, `environment.secrets`, and `environment.secret_files` from the presets. The model accounts stay in the presets. After the update, examine the access of each workspace. The oracle refuses a preset with these sections, and **Import from this computer…** removes them. See [Workspace access](doc/oracle.md#workspace-access).
- **Volumes of one host.** Each volume now belongs to one host. When the oracle starts, it gives each volume to the hosts where the volume was made or where workspaces mount it. A volume of more than one host becomes one volume on each host. A volume with no host and no mounts goes to the only host of the oracle. If the oracle has more than one host, the oracle does not start, with the error "cannot assign a host to the unused volume". Delete such volumes before the update. `create_volume` and `delete_volume` now need `host`. See [Workspace volumes](doc/oracle.md#workspace-volumes).
- **Named environments.** The base image, the setup script, and the variables are now in named environments of the oracle, not in a host. When the oracle starts, it makes an environment with the name of each host that has these settings, and selects it in the workspaces of that host. The CA certificates and the Docker registry mirrors stay in the settings of the host. See [The codespace image](doc/host.md#the-codespace-image).
- **Preset of a new codespace.** Each codespace needs a preset. When `create_codespace` has no `preset`, the oracle uses the default preset of the workspace. If the workspace has no default preset, the oracle refuses the request. See [Workspace defaults](doc/oracle.md#workspace-defaults).

### New features

- **Skills page with a file tree.** The oracle settings of the desktop client have a **Skills** page. Add a skill with **New skill…** or **Import folder…**, and edit its files in a tree with **New file…**, **Rename…**, and **Delete**. In the preset editor, select the skills of the preset. Many presets can use the same skill, and a change to a skill goes to the codespaces of all its presets. See [Skills](doc/desktop.md#oracle-settings) and [Skill editor](doc/desktop.md#skill-editor).
- **Environments and prebuilds.** The oracle settings of the desktop client have an **Environments** page. An environment has a base image, a setup script, and environment variables. Select the environment of a workspace in the workspace form of the desktop client or of the Android app. **Prebuild…** builds the image of an environment on a connected host, so the first codespace does not wait for the build. A host keeps the images that its workspaces use. See [Oracle settings](doc/desktop.md#oracle-settings) and [The codespace image](doc/host.md#the-codespace-image).
- **Workspace defaults.** A workspace can have a default preset, a default number of CPUs, and a default memory limit. Set them under **Defaults** in the workspace form of the desktop client or of the Android app. The **New codespace** dialog and screen start with these values. For a value that the workspace does not set, they use the value of the last codespace of the workspace. You cannot delete a preset while a workspace uses it as its default. See [Workspace defaults](doc/oracle.md#workspace-defaults).
- **Output of a job in a tab.** In the desktop client, click a job in the **Jobs** tab, or the job label on the card of a `shell` call, to open the output of the job in a tab. The tab shows the last 2 MiB of the output in a read-only editor. While the job runs, the tab reads the new output every second and scrolls to the end. The **Jobs** tab now comes before the **Ports** tab. See [Jobs](doc/desktop.md#jobs).
- **Model list in the preset form.** In the preset form of the desktop client, the default model and the web search model have a menu with the models of the model accounts of the saved preset. **Other model…** sets a model that is not in the list. See [Preset form](doc/desktop.md#preset-form).

### Changes

- **Access in the workspace form.** The workspace form of the desktop client has an **Access** section with the Git credentials, the secret variables, and the secret files of the workspace. The Android app has **Access (optional)** in the **New workspace** screen. All codespaces of the workspace use this access. When you save a workspace, the oracle shows warnings, for example for a repository that has no Git credential. The **New codespace** dialog does not show these warnings any more, and the oracle does not have `codespace_warnings` any more. When the access of a workspace changes, its running agents get the new access. The **Secrets** page shows the workspaces that use each secret. See [Workspace access](doc/oracle.md#workspace-access).
- **Volumes on the Hosts page.** In the oracle settings of the desktop client, the details of each host show the volumes of the host, with **New volume…** and **Delete…**. The **Workspaces** page does not show volumes any more. A workspace can mount only the volumes of its host. The oracle refuses to move a workspace to a host that does not have all its mounted volumes. The oracle checks the path of a directory volume when you create the volume. See [Workspace volumes](doc/oracle.md#workspace-volumes).
- **Workspace notes go to the oracle less often.** The agent of a codespace does not send each change of its notes to the oracle. It sends them when you archive a session that changed them, and before the codespace stops or closes. If a different codespace changed the notes of the workspace, the oracle refuses the notes. Then the agent merges the latest notes into its notes with one model call and sends them again. See [Agent configuration in a codespace](doc/oracle.md#agent-configuration-in-a-codespace).
- **Section tabs of the preset form.** The section tabs of the preset form now look like the tabs of the oracle settings: they have icons, a small size, and labels aligned on the left.

### Fixes

- **No disconnect error when a codespace closes.** The desktop client does not show "Disconnected from …; reconnecting…" when you close a codespace, and does not try to connect to its agent again.
- **Rejected Anthropic access tokens.** When Anthropic rejected an access token that was not expired, for example a revoked token, the request failed. Now the agent gets a new token and sends the request again one time. An agent with a lent credential gets a new credential from the oracle.
- **Zoomed image after a pinch.** In the Android app, a zoomed image disappeared when you lifted your fingers after a pinch. Now the image stays. The PDF viewer has the same fix.

## 0.9.0

### Upgrade notes

- **New protocol version.** The agent protocol is now version 22. Update the agents, the `loom-host` containers, and the clients together. See [Background jobs](doc/sessions.md#background-jobs).

### New features

- **Background jobs.** The agent can run a long command, such as a server or a long build, in the background with `background: true` in a `shell` call. Then it continues with its work. When a job ends, the agent tells the session with the exit code and the end of the output. If the session is idle, this starts a new turn. After a compaction, the summary tells the model about the jobs that still run. The new `job_status` and `job_stop` tools check and stop the jobs of a session. Clearing, archiving, or deleting a session stops its jobs. `tools.shell.background` turns the jobs off or sets their limits. The desktop client and the Android app have a **Jobs** panel that shows the jobs, the end of their output, and a stop button. The card of a `shell` call shows the state of its job. The clients ask you before archiving a session, clearing a conversation, or stopping or closing a codespace stops running jobs. See [Background jobs](doc/sessions.md#background-jobs), [Jobs](doc/desktop.md#jobs), and [Jobs in the Android app](doc/android.md#jobs).
- **Branch name of a new codespace.** The **New codespace** dialog of the desktop client and the **New codespace** screen of the Android app have a **Branch** field. The agent makes this branch in each repository instead of `loom/<codespace>`. The oracle refuses a branch that an open codespace of the same workspace uses. See [New codespace](doc/desktop.md#new-codespace) and [New codespace in the Android app](doc/android.md#new-codespace).
- **Secret files.** A preset can give files from the secrets of the oracle with `environment.secret_files`, for example `~/.kube/config` for `kubectl` or `~/.lakectl.yaml` for `lakectl`. The agent writes each file with mode 0600, and hides the secret values of the files from the model. A secret can now have more than one line. On the **Secrets** page of the desktop client, **File content** and **Add from file…** set the content of a file as the value. The preset form has **Secret files**. Agents of an earlier version cannot read a preset with `environment.secret_files`, so update the agents before you use it. See [Secret files](doc/environment.md#secret-files).
- **New workspace in the Android app.** Press **+** on the start screen and select **New workspace**. Search the repositories of a Git provider or give the URL of a repository, then set the name, the host, and the volumes. After **Create**, the app opens the **New codespace** screen for the workspace. See [New workspace](doc/android.md#new-workspace).
- **Updates of the oracle, the hosts, and the agents from the desktop client.** When the oracle, a host, or the agent of a codespace has an earlier version than the desktop client, the client offers an update to its own version. Under **Oracles** in the Codespaces panel, the oracle and each host have a download button. The **Hosts** page of the oracle settings has **Update…**, and the menu of a codespace has **Update agent…**. The component downloads the release, checks it, replaces its binary, and restarts. An update of `loom-host` also replaces `loom-agent` next to it. The oracle refuses to update an agent while a session works on a turn. The agents now tell the oracle their version. An oracle or a host of an earlier version must be updated by hand one time. See [Oracle, hosts, and agents](doc/install.md#oracle-hosts-and-agents).
- **Move by word in the message box.** In the message box of a session in the desktop client, `alt-left` and `alt-right` move the cursor to the previous and the next word, as `ctrl-left` and `ctrl-right` do. See [Key bindings](doc/desktop.md#key-bindings).
- **Shorter notes.** When the notes are more than 8 KiB, `notes_read` gives their outline, and the agent reads only the sections that it needs. The instructions of the agent tell it to keep the notes current and to remove finished work. When you archive a session that changed the notes, its model removes the finished work of the session from the notes. To turn off this cleanup, set `tools.notes.cleanup: false`. See [Notes](doc/sessions.md#notes).

### Changes

- **Clone directories of a workspace with more than one repository.** Each clone is now in `/workspaces/<directory>`, not in `/workspaces/<workspace>/<directory>`. The root directory of the agent is `/workspaces`. Codespaces of an earlier version keep their clones where they are. See [Codespace agents](doc/host.md#codespace-agents).
- **Colors by host.** The desktop client and the Android app now give a color to each host, not to each oracle. Each codespace row shows the name of its host, in the color of the host. On the desktop, under **Oracles**, the Codespaces panel shows the hosts of each oracle, each with a palette button. `appearance.host_colors` of `client.yaml` now has the name of the oracle and then the name of the host. In the Android app, the **Oracles** screen shows the hosts under each oracle; tap a host to select its color. The clients ignore the colors of oracles from an earlier version, so pick the colors again. See [Host colors](doc/desktop.md#host-colors) and [Host colors in the Android app](doc/android.md#host-colors).
- **Simpler Hosts page.** In the oracle settings of the desktop client, each host card shows a short summary and only the problems from the checks. The arrow button shows the details. **Check** stays on the card, and the other actions are in the **⋯** menu. The pages in the menu of the settings now have icons, and their names are aligned on the left. See [Oracle settings](doc/desktop.md#oracle-settings).
- **New layout of the Android app.** A codespace has one top bar with the workspace and the branch, and the row of tabs below it. The menu of the top bar has the items of the tab, the panels, and the items of the codespace: **Open pull request**, **Stop codespace**, and **Close codespace**. **Changes**, **Files**, **Ports**, **Notes**, and **Tasks** open in a panel sheet at the bottom of the screen. **Resume a session** is now in the **+** menu of the tabs. On the start screen, codespaces that need approval come first, and the other codespaces show under their workspace. Pull down to refresh. **Pair with an oracle** is now on the **Oracles** screen only, and **Font** is in the menu of the start screen only. See [Codespaces](doc/android.md#codespaces) and [Panels](doc/android.md#panels).

### Fixes

- **Opening a codespace makes no extra session.** The desktop client and the Android app sometimes made a new session when you opened a codespace that had an open session. The desktop client did this when it was not connected to the agent yet. The Android app did this when the session list of the oracle did not show the open session. Now the clients ask the agent, and make a new session only when the codespace has no open session.
- **Forwards start again on the same port.** When the Android app started a forward again on the port of a forward that it had just stopped, the port was sometimes still in use, and the forward failed. Now the app tries again for up to two seconds.
- **Aligned codespace rows.** In the Codespaces panel of the desktop client, the text of a codespace with a spinner or an icon started more to the right than the text of a codespace with a dot. Now the text of all codespace rows starts at the same position.

## 0.8.0

### Upgrade notes

- **New layout file.** The desktop client does not read the tab layout of an earlier version. After the update, it starts with no open tabs one time. Open a codespace in the Codespaces panel to get its tabs again.
- **Archive calls of the oracle.** The oracle no longer accepts `archive_events` and `delete_archive` from devices. Only agents of the same workspace read an archive. Update the oracle, the agents, and the clients together.

### New features

- **Preset form.** The desktop app shows the `agent.yaml` of a preset in a form. You can set the model, the policy rules, the tools, the environment, the Git credentials, the secrets, and the other settings without YAML. **YAML** opens the text editor. See [Preset form](doc/desktop.md#preset-form).
- **Codespaces panel and session tabs.** The **Sessions** panel of the desktop client is now the **Codespaces** panel. It shows one row for each codespace, with what its sessions do. Each codespace has one group of tabs: its sessions, terminals, files, and diffs. A new session, also from a different client, gets a tab. See [Tabs of a codespace](doc/desktop.md#tabs-of-a-codespace).
- **Resume a session.** **Resume** below the prompt box lists the archived sessions of the codespace and the sessions of the closed codespaces of the same workspace. The agent copies a session from a closed codespace with its conversation and tasks. See [Resume a session](doc/desktop.md#resume-a-session).
- **Codespaces and tabs in the Android app.** The start screen of the Android app shows the codespaces. A codespace shows its sessions and terminals as tabs. The **Oracles** screen shows the status of each oracle. See [Sessions](doc/android.md#sessions).

### Changes

- **Closing a session tab archives the session.** An empty session is deleted instead. The clients no longer delete sessions, and the desktop client no longer shows the archive of a closed codespace. The command `session: close` is now `session: archive`.

## 0.7.1

### Fixes

- **Incus images on `dir` pools.** The images of `loom-host` and `loom-oracle` did not find a volume from a `dir` storage pool, and waited forever. The images now look for the mount in `/proc/self/mountinfo`.
- **Volume commands in the Incus guide.** The `incus storage volume attach` commands in [Incus deployment](doc/incus.md) did not give a device name, so Incus did not accept the path. The commands now give the device name.

## 0.7.0

### Upgrade notes

- **Incus images in the release.** The Incus images of `loom-host` and `loom-oracle` are now release assets. The CI artifact `incus-loom-host` is now `dist-incus`, and it has versioned file names.
- **Logs of the `loom-host` image.** The image now writes the log of `loom-host` to `log/loom-host.log` on its volume, not to the console. The container waits until a volume is attached at `/var/lib/loom-host`.

### New features

- **Incus image of the oracle.** The release has an Incus image of `loom-oracle` for amd64 and arm64. Run the oracle as a container, and keep its data on custom volumes. See [Incus deployment](doc/incus.md).
- **SSH to a `loom-host` container.** The Incus image of `loom-host` has an SSH server. Desktop clients can connect to codespaces over SSH also when `loom-host` runs in a container. The SSH keys can only run `loom-host stdio`. See [Incus deployment](doc/incus.md#ssh-connections).
- **Host links from the oracle machine.** `loom-oracle pair --host` makes a one-time link for a host. You do not need the desktop app for it.
- **`loom-oracle serve --wait`.** The oracle waits until `oracle.yaml` is ready and the master key can be used. Until then, it logs what is missing. See [Oracle](doc/oracle.md#set-up-an-oracle).
- **Host directories over HTTPS.** `loom-host` can now mount host directories, such as an NFS mount, also when it uses the HTTPS API of Incus. Incus enforces the paths and the ID mapping of the project. See [Host directories](doc/host.md#host-directories).

### Changes

- **`loom-host setup` with a certificate.** With `incus.url`, `loom-host setup` no longer fails. It shows the `incus` commands for the administrator: the project, the ID ranges, and the trust token.

## 0.6.0

### Upgrade notes

- **Loom-Next.** Loom now needs an oracle and an Incus host. Each session runs in a codespace. See [Oracle](doc/oracle.md) and [Hosts and codespaces](doc/host.md).
- **The classic modes are gone.** Loom no longer has local agents, agents over SSH, `loom-relay`, pairing with agents, or sessions in a git worktree. `loom-agent` has only `serve --managed`, `stdio --managed`, and `config`. The commands `ps`, `stop`, `reload`, `host`, `pair`, `clients`, and `update` are gone. An agent cannot update itself.
- `client.yaml` can have only hosts of the kind `oracle`. The desktop client ignores the hosts of the kinds `local`, `ssh`, and `relay`, and removes them from the file when it saves the file. The Android app removes these hosts. Pair the apps with the oracle again.
- `agent.yaml` has no `worktrees` section. Remove it from your presets.
- The oracle has no relay hosts.
- `scripts/install.sh` installs only `agent` and `desktop`, and has no `--systemd` option. The release has no `loom-relay` archives and no systemd unit for `loom-agent`.
- The protocol version is now 21. Clients and agents of 0.5.0 (protocol 19) cannot connect to this version. Upgrade the agents, the desktop app, and the Android app together.
- The agent does not load the sessions of earlier versions. It skips them and logs a warning. To remove them, delete the session stores in `~/.local/share/loom/sessions/`.
- `llm.default_reasoning_effort` is now `medium` if you do not set it. Before, the agent sent no effort, and the model used its own default. For Claude models, this turns on thinking. To turn off reasoning, set `llm.default_reasoning_effort: none`.

### New features

- **OpenCode Go.** Loom gets the current model list from OpenCode Go. Add an API key account for `opencode-go` on the **Models** page of the oracle settings.
- **GitHub Copilot.** Sign in with a GitHub device code and select a Copilot model that your account can use. See [Model providers](doc/configuration.md#model-providers).
- **Anthropic message threads.** Loom sends only new messages and the billing block when it can continue a thread. If the thread expires, Loom sends the full history again. See [Model providers](doc/configuration.md#model-providers).

### Changes

- **Session settings show their values.** The desktop app and the Android app showed **Default** for the reasoning effort, the tool call action, and the comment guard of a new session. Now they show the values that the session uses. For example, if `llm.default_reasoning_effort` is `high`, the apps show **High**.
- **No Default items.** The menus of the session settings no longer have a **Default** item. The model picker of the Android app no longer has the **Agent's default** item.
- **Settings of new sessions.** A new session gets its model, reasoning effort, policy action, and comment guard from the configuration of the agent. Changes to the configuration apply to new sessions. Sessions that exist keep their settings. See [Reload the configuration](doc/configuration.md#reload-the-configuration).

### Fixes

- **Anthropic billing version.** Loom reports Claude Code 2.1.323 by default. If Anthropic requires a higher billing version, Loom retries once with the version Anthropic names.
## 0.5.0

### Upgrade notes

- The protocol version is now 19. Clients and agents of 0.4.1 (protocol 18) cannot connect to this version. Upgrade the agents, the desktop app, and the Android app together.
- The comment guard is on by default. To turn it off, set `tools.comment_guard.mode: off` in `agent.yaml`.
- The `allow` policy action now asks for tool calls that may be harmful. To keep the old behavior, use the new `allow_harmful` action.

### New features

- **Allowed directories.** The new `tools.allowed_dirs` setting lists directories outside the workspace. The `read`, `edit`, and `write` tools can read and change the files in these directories. The system prompt tells the model about them. See [Agent configuration](doc/configuration.md#tools).
- **Comment guard.** The `edit` and `write` tools now reject changes that add comments to code. The guard allows changes to existing comments and new lines next to an existing comment. It also allows moved comments and tool directives, such as `eslint-disable`. The new `tools.comment_guard` section of `agent.yaml` sets the mode (`block`, `warn`, or `off`), comments to allow, and paths not to check. You can turn the guard on or off for one session in the status bar of the desktop app and in the Android app. See [Comment guard](doc/comment-guard.md).
- **Harmful tool calls.** The agent now checks `shell`, `edit`, and `write` calls that the policy allows. If a call may be harmful, the agent asks for your approval. Harmful calls change paths outside the workspace, the `.env` files, or the `.git` directory. Destructive git commands, such as `git reset --hard`, are harmful too. The new policy action `allow_harmful` allows these calls without approval. Changes in `sandbox.writable` are not harmful, also when the sandbox is off. Changes by the `edit` and `write` tools in `tools.allowed_dirs` are not harmful. The new `policy.harmful.deny_paths` setting adds paths whose changes are always harmful. See [Harmful tool calls](doc/policy.md#harmful-tool-calls).
- **Default reasoning effort.** The new `llm.default_reasoning_effort` setting sets the reasoning effort of new sessions. It also applies to sessions that use the **Default** effort. An effort that you pick for a session replaces it. See [Model providers](doc/configuration.md#model-providers).
- **Host colors.** You can give each host a color in the desktop app and the Android app. The session lists then show the name of each host in its color. On the desktop, click the palette button of the host under **Remotes**. In the Android app, choose **Color…** in the menu of the host on the **Hosts** screen. See [Host colors](doc/desktop.md#host-colors).

### Changes

- **Tools in the system prompt.** The system prompt no longer lists the names of the tools. The model gets the tools from the `tools` field of the API request.
- **Branch names in the Android app.** The start screen of the Android app shows the branch of a worktree session after the session's title, as the desktop app does. Before, it showed the branch after the workspace.
- **Documentation.** The README now has only the core guide. The detailed documentation is in the `doc` directory. The release archives include this directory.

### Fixes

- **Table cells in the Android app.** The Android app showed only one line of text in each table cell and cut the rest. Now long text wraps to more lines, and the app shows all of the text.

## 0.4.1

### Fixes

- **User attributes in telemetry.** Claude Code adds `user.email`, `user.account_uuid`, `user.account_id`, and `organization.id` to each metric and event. Loom did not add them, so dashboards that group by these attributes did not show Loom's data. Now Loom adds them too. The agent gets the values from the Anthropic sign-in. If the sign-in has no email, the agent uses `git config --global user.email`. To set the values yourself, use the new `telemetry` settings `user_email`, `account_uuid`, and `organization_id`. Set `include_account_uuid: false` to leave out the account. See [Telemetry](doc/telemetry.md).
- **Skill files.** The `skill` tool listed files that tools make, such as `__pycache__` directories and `*.pyc` files, among the files of a skill. Now the list does not include them. It also does not include `node_modules` and Python virtual environments.

## 0.4.0

### Upgrade notes

- The protocol version is now 18. Clients and agents of 0.3.0 (protocol 14) cannot connect to this version. Upgrade the agents, the desktop app, and the Android app together.
- Shell commands and terminals no longer get the variables of the agent's environment whose names contain `KEY`, `SECRET`, `TOKEN`, or `PASSWORD`, such as `GITHUB_TOKEN`. To give a command such a variable, put it in the `.env` file of the workspace, or set `environment.ignore_default_excludes: true` in `agent.yaml`.
- If the workspace has a `.env` file, shell commands and terminals now get its variables. Set `environment.env_file: null` to stop this.

### New features

- **Rewind.** You can take a conversation back to before one of your messages. On the desktop, click the rewind button on the message. In the Android app, long-press the message and choose **Rewind to here**. The agent forgets the message and everything after it. The message goes back into the prompt box, so you can edit it and send it again. Files in the workspace do not change. You cannot rewind to a message that a compaction summarized. See [Rewind a conversation](doc/sessions.md#rewind-a-conversation).
- **Environment variables and secrets.** The new `environment` section of `agent.yaml` sets the environment variables of shell commands and terminals. Shell commands and terminals also get the variables of the `.env` file in the workspace, for example the credentials of CLIs. The model does not see the values: they show as `[REDACTED:<NAME>]` in tool output, and the system prompt lists only the names. The agent cannot change the env file. See [Environment variables and secrets](doc/environment.md).
- **Sessions in a worktree.** A session can work in a git worktree of its own, on a new branch. When it is done, merge the branch into its base, squash it into one commit, or open a pull request with the GitHub CLI (`gh`) on the agent's host. The new `worktrees.dir` setting sets where the worktrees go (`~/.config/loom/worktrees` by default). The Files and Changes panels and new terminals follow the active session's worktree. See [Sessions in a worktree](doc/sessions.md#sessions-in-a-worktree).
- **Committed changes.** The Changes panel of the desktop app now also shows the commits that the base branch does not have yet, with the files that they change. The base is the base branch of a worktree, or else the upstream branch. Click a file to see its diff in the commits.
- **Completed sessions.** A session has the new state **Completed** after a turn completes. The Sessions panel and the Android app show these sessions in their own group. When you open the session in a client, it becomes idle again.
- **Responding state.** A session has the new state **Responding** while the model streams text or tool calls. **Thinking** now means that the model streams its reasoning or has not sent output yet. Clients show "Responding…" while the model writes tool calls.
- **File upload.** The desktop app uploads files from your computer to the workspace. Drag files onto a folder in the files panel, or use **Upload files…**. Uploads also work through a relay. See [Upload files](doc/desktop.md#upload-files).
- **System prompt viewer.** The desktop app and the Android app show the system prompt and the tools that a session sends to the model. In the desktop app, use **session: show system prompt** or the session's menu. In the Android app, use the menu of a session.
- **Self-update.** `loom-agent update` and `loom update` install the latest release in place of the running binaries. The desktop app also looks for a new release when it starts and once a day, and offers to install it and restart. Set `check_for_updates: false` in `client.yaml` to stop these checks. See [Updates](doc/install.md#updates).
- **Agent update from the clients.** The desktop app and the Android app can update the agents of a host. A connected agent installs a release, by default the client's version. Then all agents of the host that run the same binary restart at once. Their running turns stop. A restarted agent keeps its PID, so systemd continues to track it. An agent also restarts this way when it receives `SIGUSR1`. See [Agents of a host](doc/install.md#agents-of-a-host).
- **Copy buttons for code and tables.** In the desktop app and the Android app, each code block in an answer has a copy button. Each table has a copy button that copies the table as Markdown.
- **Skills.** The agent supports skills in the [Agent Skills](https://agentskills.io) format. It finds them in `.loom/skills/` and `.agents/skills/` of the workspace, in `~/.config/loom/skills/` and `~/.agents/skills/`, and in `skills.paths`. The system prompt lists the skills. The model loads a skill with the new `skill` tool, which needs no approval. The `read` tool can read the files of the skills, also outside the workspace. Compaction keeps the instructions of the loaded skills. See [Skills](doc/skills.md).
- **Desktop client installer.** `scripts/install.sh desktop` installs the desktop app `loom` and `loom-agent`. It also installs a desktop entry and icons, so that the application menu shows Loom. The release archive of the desktop app contains these files in its `share` directory.

### Changes

- **No lock waiting state.** A session that waits for another session to release a file or the workspace now shows **Running a tool**. Clients no longer show a separate message for this wait.
- The menu of a session in the Sessions panel no longer has **Close session**. To close a session's tabs, use **session: close** in the command palette.
- **Sessions panel.** The Agents panel of the desktop app is now the Sessions panel. It lists only sessions in its groups. An agent without sessions no longer shows as a "No sessions" row, and the **Offline** group is gone. The panel now shows the agents of each host under **Remotes**, with their state and menu. The commands are now **workspace: toggle sessions** and **panel: sessions**. Key bindings in `client.yaml` that use `loom::ToggleAgents` or `loom::ShowAgents` continue to work.
- **New session dialog.** The **+** button of a host now starts a session. The dialog lists the workspaces of the agents on the host. Click a workspace to start a session there, or **In a worktree…** to start one in a new worktree. If you type a new directory, the host starts an agent for it, and then the session starts.

### Fixes

- A terminal sometimes stayed open in a client after another client took the terminal and closed it at once. This occurred in the desktop app and in the Android app. Now the desktop app closes the terminal's tab, and the Android app shows that the terminal was closed on another client.

## 0.3.0

### Upgrade notes

- The protocol version is now 14. Clients and agents of 0.2.0 (protocol 9) cannot connect to this version. Upgrade the agents, the desktop app, and the Android app together. A running agent keeps its old version until you restart it.
- Upgrade the relay to get notifications on the Android app. An older relay continues to work, but without notifications.
- Notes are now for each agent, not for each session. When an upgraded agent starts for the first time, it merges the notes of all its sessions into one set of notes. Each session's notes go under a heading with the session's title.

### New features

- **Android app.** The new app in `android/` connects to agents through a relay. To pair it with a host, scan the QR code from `loom-agent pair`. With the app, you can:
  - start, rename, archive, and delete sessions, also in a different directory of the host
  - follow a conversation, send messages, approve or deny tool calls, and stop a turn
  - change the model, the reasoning effort, and the default action for tool calls without a policy rule
  - compact or clear a conversation, and edit the notes and tasks
  - see the changes and their diffs, read the files of the workspace, and open terminals
  - set the text size, the fonts, and a fallback font for characters that a font does not have, for example Hangul

  The app connects again automatically after the network changes or an agent restarts. It needs Android 17 (API 37) or newer on arm64. For now, you must build the app yourself. CI builds a debug APK for each change. See [Android app](doc/android.md).
- **Notifications on Android.** The app shows a notification when a tool call needs approval, and when a turn finishes or fails. Tap the notification to open the session. The relay sends the notifications through Firebase Cloud Messaging. The agent encrypts each notification, so Google cannot read it. To turn on notifications, set `push.fcm.service_account` in `relay.yaml`. The relay metrics count the sent, failed, and dropped notifications.
- **Port forwarding.** The desktop app has a new **Ports** tab, and the Android app has a new **Ports** screen. They show the TCP ports that are open on the agent's host. You can forward a local port to one of these ports, also through a relay. On Android, the forwards continue when the app is in the background.
- **Image and PDF viewer.** The desktop app and the Android app show images and PDF files of up to 64 MB. In the desktop app, use the toolbar to zoom. In the Android app, pinch to zoom.
- **Shared terminals.** All clients of an agent show the terminals of that agent. A terminal is open on one client at a time. On other clients, the terminal is dimmed and has a **Take over** button. When you take over a terminal, you see its recent output (up to 128 KiB).
- **Messages during a turn.** Press `enter` to queue a message for the next turn. Press `ctrl-enter` or click **Steer** to add a message to the current turn. See [Messages during a turn](doc/sessions.md#messages-during-a-turn).
- **96 new themes** from [TerminalColors](https://terminalcolors.com/), for example Dracula, Gruvbox, Nord, Rosé Pine, and Tokyo Night Day. Press `ctrl-k ctrl-t` to select a theme. Terminals use the colors of the theme.

### Changes

- All sessions of an agent use the same notes. When you delete a session, the notes stay. `notes_write` does not replace notes that a different session changed after this session read them. See [Notes and tasks](doc/sessions.md#notes-and-tasks).
- The `edit` tool now takes a patch in unified diff format. One patch can change, create, delete, and move many files. If a part of the patch does not apply, the tool changes no files. `notes_edit` also takes a patch.
- Long sessions open faster. A client loads only the last 50 messages and tool calls. It loads older items when you scroll up.
- The desktop app does not close the conversation tab of a session. To close a session, use **Close session** in the agents panel or **session: close** in the command palette.
- Downloads from the desktop app now also work through a relay.
- A relay now slows down a connection that sends too many messages. Before, it closed the connection. This disconnected all connections from the same IP address, for example all connections behind a Cloudflare Tunnel. `loom_relay_rate_limited_total` counts the slowed messages.

### Fixes

- `loom-agent config check` now fails when the configuration file does not exist. Before, it showed `ok`.
- Opening a long session through a relay no longer goes above the message limit of the relay. Before, this disconnected the agent from the relay.

## 0.2.0

- Each session has notes and a task list, which stay when the conversation is compacted or cleared. The notes are a text scratchpad for the agent's findings and decisions; the agent uses them through the new `notes_read`, `notes_edit`, and `notes_write` tools, and you can read and edit them in the client's new **Notes** tab. The task list is the plan of the work, as tasks that are created, in progress, or done; the agent uses it through the new `tasks_read` and `tasks_update` tools, and you can add, edit, check off, and remove tasks in the new **Tasks** tab, which shows each task's number (`#3`) as the agent refers to it. `tools.notes.max_bytes` and `tools.tasks.max_items` in `agent.yaml` limit their size (64 KiB and 100 tasks by default). See [Notes and tasks](doc/sessions.md#notes-and-tasks).
- The protocol version is now 9. Agents and clients of 0.1.0 (protocol 6) cannot connect to these, so upgrade both. Running agents keep their old version until you restart them.
- `loom-agent reload --workspace <dir> | --instance <id> | --all`, and **Reload configuration** in an agent's menu in the Agents panel, make running agents read `agent.yaml` again and say whether they reloaded it, found it unchanged, or rejected it. The client now shows configuration notices as sentences, such as which sections need a restart or why a file was rejected, instead of their raw form. See [Reload the configuration](doc/configuration.md#reload-the-configuration).
- `limits.max_rounds_per_turn` in `agent.yaml` sets the most model calls the agent makes for one message (200 by default, as before; `0` for no limit). It was fixed at 200 before. A config reload applies it at once, also to a turn that is running.
- New keys for tabs, which also work in terminals: `ctrl-tab` / `ctrl-shift-tab` for the next / previous tab, `alt-1` to `alt-8` for that tab and `alt-9` for the last one, and `ctrl-shift-pagedown` / `ctrl-shift-pageup` to move a tab right / left. `ctrl-shift-b` shows the Agents panel, `ctrl-shift-n` the Notes panel, and `ctrl-shift-t` the Tasks panel.
- Releases include `loom-agent` and `loom-relay` for arm64 Linux (`aarch64-unknown-linux-musl`), statically linked like the x86-64 ones, and `scripts/install.sh` picks the archive for the host's architecture. The GUI is still x86-64 only.

## 0.1.0

The first release.
