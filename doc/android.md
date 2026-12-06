# Android app

The Android app connects to the agents of the codespaces through the relay of the oracle. It needs Android 17 (API 37) or newer on arm64.

## Build

Releases do not include the app yet. You must build it from source.

CI builds a debug APK for each change. It is the `loom-android-debug` artifact of a CI run. Each run signs the APK with a new debug key. Thus, you cannot install one of these APKs over a different one.

You need these items:

- JDK 21.
- The Android SDK with platform 37, build tools 37.0.0, and NDK 30.0.16248370.
- The Rust target `aarch64-linux-android`.
- [cargo-ndk](https://github.com/bbqsrc/cargo-ndk).

```sh
rustup target add aarch64-linux-android
cargo install cargo-ndk
export ANDROID_HOME=~/Android/Sdk
cd android && ./gradlew assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Gradle builds the Rust core (`crates/loom-mobile`) with cargo-ndk. It makes the Kotlin bindings with UniFFI. Thus, the app always uses the same protocol as the agents from the same source tree.

### Signing key

Android replaces an installed app only with an APK that has the same signing key. To sign all builds with your own key, also debug builds, put the key details in `~/.config/loom-android/keystore.properties`. To use a different file, set `LOOM_ANDROID_KEYSTORE_PROPERTIES` or `-Ploom.keystoreProperties`.

```properties
storeFile=/home/me/.config/loom-android/release.jks
storePassword=…
keyAlias=loom
keyPassword=…
```

Without this file, debug builds use the debug key of the SDK.

Keep the key and its password safe. An APK with a different key installs only after you uninstall the app. This deletes the pairings of the app.

### Notifications

Notifications need a Firebase project.

1. In the [Firebase console](https://console.firebase.google.com), make a project.
2. Add an Android app with the package name `com.chiwanpark.loom`.
3. Put its `google-services.json` in `~/.config/loom-android/`. To use a different file, set `LOOM_ANDROID_GOOGLE_SERVICES` or `-Ploom.googleServices`.

Builds without this file, such as the CI builds, work without notifications.

The oracle also needs a key of the same Firebase project. See [Notifications for the Android app](oracle.md#notifications-for-the-android-app).

## Pair with an oracle

1. Get a pairing link. Click **Add device…** on the **Devices** page of the oracle settings in the desktop client. For the first device, run `loom-oracle pair` on the oracle machine.
2. In the app, open **Oracles** in the menu of the start screen and press **+**. Before the first pairing, the start screen also has a **Pair with an oracle** button. Scan the QR code or paste the link.

To scan the QR code, the phone needs Google Play services. To paste the link, it does not.

The app removes the hosts that it paired with before Loom-Next, because Loom no longer has them. Pair with the oracle again.

## Codespaces

An oracle keeps workspaces, presets, and codespaces. Each session runs in a codespace. See [Oracle](oracle.md) and [Hosts and codespaces](host.md).

The start screen shows the codespaces of the paired oracles. A closed codespace does not show.

- Sessions that need you come first, under **Needs you**. These are the sessions that wait for approval of a tool call, and then the sessions that completed a turn that you did not see yet, newest first. Each card shows the title of the session, the workspace, and the branch. Tap a card to open the session. A completed session leaves the list when you open it in a client.
- The other codespaces show under the name of their workspace. If you paired with more than one oracle, the name of the oracle follows the name of the workspace.
- For each codespace, the screen shows the branch, the host, the preset, the status, and the number of open sessions. Its icon shows what the sessions do: needs approval, working, or completed.
- If the app cannot connect to an oracle, a line at the top shows the oracle and the error, with **Retry**.
- Pull the list down to refresh it.

The app connects to the agent of a codespace only when you open the codespace.

The menu of the start screen has **Oracles** and **Font**.

### New codespace

1. Press **+** on the start screen and select a workspace.
2. Select the preset. The screen starts with the defaults of the workspace. For a value that the workspace does not set, it uses the value of the last codespace of the workspace. Each codespace needs a preset. The screen shows the host of the workspace and the model accounts of the preset.
3. Set the CPU limit and the memory limit, for example `4 GiB`.
4. Under **Repositories**, select the repositories to clone. Each repository of the workspace has a check box, and all are selected at first. Clear the check box of a repository that the codespace does not need. Select one repository or more. A cleared repository hides its fields.
5. Optional: for each repository, type the **Base branch** and the **Branch**, for example `main` and `feature/login`. The agent makes the branch from the base branch. An empty **Base branch** uses the base branch of the workspace, or the default branch of the repository. An empty **Branch** uses `loom/<codespace>`. A repository of a Git provider that has no branches, such as a new empty repository, uses its base branch instead, and the progress screen shows a warning that the branch changed. See [Empty repositories](oracle.md#empty-repositories). Two open codespaces of a workspace cannot use the same branch in the same repository.
6. Optional: type the first message and select its model.
7. Press **Create**.

A progress screen shows the warnings of the oracle and the steps of the start. When the codespace is ready, press **Open**.

### New workspace

1. Press **+** on the start screen and select **New workspace**. If you paired with more than one oracle, select **New workspace on** the oracle.
2. Add a repository. Type a search, such as `owner/name`, and select a repository in the results. The search uses the Git credentials of the Git provider. If the oracle has more than one Git provider, select the provider first. You can also type the URL of a repository and press **Add**.
3. Optional: add more repositories with **Add repository**. Tap a repository to set its directory in `/workspaces` and its base branch. An empty base branch becomes the default branch of the repository when you create the workspace. See [Git providers](oracle.md#git-providers). Press **×** to remove a repository.
4. Make sure that the name is correct. The app suggests a name from the first repository. A name has lowercase letters, digits, and dashes, and starts with a letter.
5. Select the host. The codespaces of the workspace run on this host.
6. Optional: if the oracle has environments, select one. **Default** uses the default environment of the oracle, or the default image if there is no default environment.
7. Optional: press **Add volume** to mount a volume of the selected host at an absolute path in the codespace.
8. Optional: under **Defaults**, select a preset and type the CPUs and the memory, for example `4 GiB`. A new codespace of the workspace starts with these values.
9. Optional: under **Access (optional)**, select the Git credentials. In **Secret variables**, type one `VARIABLE=secret-name` on each line. In **Secret files**, type one `path=secret-name` on each line. See [Workspace access](oracle.md#workspace-access).
10. Press **Create**. If the oracle shows warnings, for example for a repository that has no Git credential, the app shows them.

The app then opens the **New codespace** screen for the new workspace.

To change or delete a workspace, use the **Workspaces** page of the oracle settings in the desktop client. To make a volume or a Git provider, also use the desktop client.

### Codespace menu

The menu of a codespace row on the start screen has these items:

- **New session** adds a session in the codespace.
- **Start progress** shows the steps of a codespace that starts or that failed.
- **Stop codespace** stops the codespace. Its sessions and terminals end, and its files stay.
- **Resume codespace** starts a stopped codespace again and shows the start progress. A tap on a stopped codespace also does this. A stopped codespace shows when the oracle deletes it.
- **Close codespace** shows the close guard. For each repository with unsaved work, select **Push** or **Discard**. A push of changed files needs a commit message. If a push fails, the codespace stays open.

In an open codespace, the menu of the top bar also has **Stop codespace** and **Close codespace**. After you stop or close the codespace, the app goes back to the start screen.

In a codespace with more than one repository, **Changes** shows the files under the name of their repository.

The model picker shows the account name of each model provider.

The app tells the oracle where to send notifications. The oracle gives this to the agents of the codespaces, so they can send notifications to the app.

## Sessions

Tap a codespace to open it. The top bar shows the title of the session or the terminal that shows, and the workspace and the branch of the codespace below it. A completed session becomes idle when you open it in the app.

Tap the title to open the session list. The list shows the oracle and the host of the codespace, the open sessions, and the terminals. A dot next to the title tells you that a different session of the codespace waits for approval or completed a turn.

- Each session shows an icon for what it does, its status, and its model. Tap a session or a terminal to show it.
- Press the archive button of a session to archive the session. An empty session is deleted instead.
- Under **Agent**, tap **Notes** to show the notes of the agent. See [Notes](#notes).
- Under **New**, start a new session or a new terminal, or resume a session.
- A session that starts on a different client shows in the list too.

If the codespace has no open session, the app starts a new session when you open the codespace.

The menu of the top bar has three groups:

1. The items of the session or the terminal that shows.
   - For a terminal: **Paste**, **Copy the screen**, and **Close the terminal**.
   - For a session, use the [slash commands](sessions.md#slash-commands) instead, for example `/system-prompt`, `/compact`, `/clear`, `/rename`, and `/archive`.
2. **Notes**, which shows the notes of the agent (see [Notes](#notes)), and the panels: **Changes**, **Files**, **Ports**, **Tasks**, and **Jobs**. See [Panels](#panels).
3. The items of the codespace. See [Codespace menu](#codespace-menu).

### Resume a session

1. Tap the title in the top bar and choose **Resume a session**, or run `/resume`.
2. Select a session. You can type to find a session by its title.

The list shows the archived sessions of the codespace, and the sessions of the closed codespaces of the same workspace, newest first. The session opens and shows. See [Session archive](oracle.md#session-archive).

### In a session

In a session, you can do these steps:

- Read the conversation.
- Open tool calls to see their arguments and output. See [Tool calls](#tool-calls).
- Approve or deny tool calls. See [Approvals](#approvals).
- Send messages, and queue or steer a running turn with them. See [Messages during a turn](sessions.md#messages-during-a-turn).
- Attach images to a message. See [The prompt box](#the-prompt-box).
- Stop a turn.
- Run [slash commands](sessions.md#slash-commands). Type `/` in the prompt box to see them. For example, compact, clear, or continue the conversation, or rename the session.
- Rewind the conversation to one of your messages. Long-press the message and choose **Rewind to here**. See [Rewind a conversation](sessions.md#rewind-a-conversation).
- Edit the notes of the agent and the tasks of the session.

When you scroll up, a button at the bottom of the conversation shows the number of new items. Press it to go to the newest item.

#### Tool calls

Each tool call shows its name and a summary, such as the command or the path. An edit also shows the number of added and removed lines. Tap a tool call to see its arguments and output.

Two or more completed tool calls in a row show as one group, for example **4 tool calls** with `edit ×2 · shell ×2`. The group shows the number of failed calls and the lines that its edits changed. Tap the group to see its tool calls.

#### Approvals

When a tool call waits for approval, a card above the prompt box shows it, with the command or the path and the reason. If more tool calls wait, the card shows the first one and the number of calls, for example **1 of 3**. The phone vibrates when a new tool call waits.

- **Allow** runs the tool call.
- **Always** runs the tool call, and the session then runs the calls of this tool without approval. For `shell`, this applies only to commands that start with the same command.
- **Deny** refuses the tool call.

Tap the top of the card to scroll to the tool call in the conversation.

#### The prompt box

The buttons below the text in the prompt box attach images, show and change the session settings, and send the message. See [Session settings](#session-settings).

- Press **+** to attach images from the photo picker. A message can have a maximum of 5 images. Large images become JPEG images of a maximum of 2048 pixels on each side. To remove an image, press **×** on it.
- Press the arrow to send the message.
- Type `/` at the start of the prompt box to see the slash commands. Tap a command to run it. Tap the pencil of a command to add an argument, for example the focus of `/compact`.
- During a turn, the stop button stops the turn. Tap the arrow to queue the message: the agent gets it after the turn. Touch and hold the arrow to steer the turn: the agent gets the message during the turn. Ctrl+Enter on a hardware keyboard also steers.
- The messages that wait for the turn show above the prompt box. Press **×** on a message to edit it again.

#### Session settings

The prompt box shows the settings of the session and the context used. You can change a setting with its button or with a slash command:

- The model and the reasoning effort. The button after **+** shows the model, and below it the reasoning effort, the context used, and the context window of the model, for example **High · 48K / 1M**. The agent compacts the context before it fills the window. The app shows the window after the first response of the model in the session. Tap the button to select the model and the reasoning effort. If the agent has more than 8 models, you can type to find a model. You can also use `/model` and `/effort`, for example `/effort high`.
- The action for tool calls that no policy rule matches: ask, allow, allow harmful, or deny. The shield button shows it: a question mark for ask, a check mark for allow, an exclamation mark for allow harmful, and an × for deny. You can also use `/policy`. See [Policy and harmful tool calls](policy.md).
- The [comment guard](comment-guard.md). The comment button shows it, and the button is crossed out when the comment guard is off. You can also use `/comment-guard`.

A button, or a command without an argument, opens a panel at the bottom of the screen, where you select the value. A new session gets these settings from the configuration of the agent, and the prompt box shows their values. For example, if the agent has `llm.default_reasoning_effort: high`, the prompt box shows **High**.

### Host colors

You can give each host a color. The color helps you to identify the codespaces of each host.

1. In the menu of the start screen, open **Oracles**.
2. Under the oracle, tap the host.
3. Select a color.

Each row of the start screen then shows the name of the host in this color. The app keeps the colors on the phone. Colors that an earlier version gave to an oracle are not used.

The **Oracles** screen also shows if the app is connected to each oracle. To connect again at once, choose **Refresh** in the menu of the oracle. Under each oracle, the screen shows the hosts of the oracle, and if each host is connected.

## Panels

The panels show in a sheet at the bottom of the screen. The sheet covers the lower half of the screen, so you can see the session or the terminal above it.

- To open a panel, choose it in the menu of the top bar of a codespace.
- To change to a different panel, tap its button at the top of the sheet. Swipe the row of buttons to see more.
- Drag the sheet up to make it taller. Drag it down, tap above it, or go back to close it.
- When the keyboard opens, the sheet goes to the full height.

**Changes** and **Tasks** show the session that shows. If a terminal shows, they show the session that you selected last.

### Changes and files

- **Changes** shows the changes in the workspace of the agent, as the Changes panel of the desktop client does.
  - **Uncommitted** shows the uncommitted changes in git. A robot mark shows the files that the session also changed.
  - **This session** shows the files that the session changed with its tool calls.
  - A line below the buttons shows the number of files and the lines added and removed, for example **3 files +120 −34**.
  - Each file shows the lines added and removed.
  - Tap a file to open its diff, with the line numbers of the old file and the new file.
  - In a diff, swipe to the side to go to the previous or the next file of the list. The arrows at the bottom also do this, and show the position of the file, for example **File 3 of 7**.
    If the diff has long lines and does not wrap them, scroll to the end of the lines first.
- **Files** shows the workspace of the agent.
  - Directories come first. Files that git ignores are dimmed.
  - Tap a directory to open it. To go to the parent directory, press the arrow before the path.
  - Tap a file to open it with line numbers. The file viewer is read-only. It shows a maximum of the first 2 MiB of a file.

A diff or a file opens on the full screen. When you go back, the sheet opens again.

Images (PNG, JPEG, WebP, GIF, BMP, HEIF, and AVIF) and PDF files up to 64 MiB open in a viewer. The viewer copies the file to the cache of the app while the file is open.

- Pinch to zoom.
- Move a zoomed image with a finger.
- Double-tap an image to zoom in or out.
- You can also scroll a zoomed PDF file to the side.

Files and diffs have syntax highlights from the grammars of [bat](https://github.com/sharkdp/bat). The wrap button of the file viewer and the diff viewer wraps long lines, or lets you scroll them to the side.

### Tasks

**Tasks** shows the task list of the session. Tap the circle of a task to change its status. Use the menu of a task to edit or remove it, and the field at the bottom to add a task.

## Notes

The notes of the agent show in a tab of the codespace on the full screen, in the place of a session or a terminal. All sessions of the agent share the notes. To show them, tap the title in the top bar and choose **Notes** under **Agent**, or choose **Notes** in the menu of the top bar. To go back to a session, choose it in the session list.

The notes show in an editor with line numbers, in the font of the file viewer. The line above the editor shows the size of the notes and their maximum size, and whether you have unsaved changes.

The top bar has two buttons for the notes:

- The save button keeps your changes.
- The reload button reads the notes from the agent again. If you have unsaved changes, the app asks you before it deletes them.

If you change to a different session or terminal before you save, the app keeps your edit until you leave the codespace. If the agent changes the notes while you have unsaved changes, the line above the editor shows **changed on the agent** and the reload button changes color. Press the reload button to get the version of the agent.

## Terminal

**New terminal** in the session list opens a terminal on the agent host. To open the session list, tap the title in the top bar. The terminal runs your shell in the workspace of the agent.

A row above the keyboard has the keys that a phone keyboard does not have: Esc, Tab, Ctrl, Alt, **^C** (Ctrl+C), arrows, Home, End, Page Up, Page Down, and some symbols. Scroll the row to the side to see all the keys. At the end of the row, the paste button pastes the clipboard and the keyboard button shows the keyboard. A hardware keyboard also works.

- Tap Ctrl or Alt once to apply it to the next key. Tap it again to lock it, then it applies to all keys. Tap it a third time to release it.
- Hold an arrow key, Page Up, or Page Down to repeat it.
- Each key gives a short vibration when you press it.
- Drag to scroll back.
- Pinch to change the text size.
- Use the menu of the top bar to paste, copy the screen, or close the terminal. To copy a part of the text, select it. See [Select and copy text](#select-and-copy-text).
- When the shell stops, a bar above the keys shows why, with **New** and **Close**.

The terminal changes its size when the keyboard opens or closes and when the phone turns.

The terminal continues to run when the connection stops. The app gets it back when it connects again. These conditions are exceptions:

- The agent closed the terminal after `terminal.detached_timeout`.
- A different client took the terminal.

The terminals that are open on other clients, such as the desktop client, also show in the session list. To move a terminal to the phone with its recent output, select it and press **Take over**.

### Select and copy text

1. Touch and hold a word. The app selects the word, and the phone gives a short vibration.
2. Optional: without lifting the finger, drag to make the selection larger.
3. Optional: drag one of the two handles to move that end of the selection. When you drag past the top or the bottom of the screen, the terminal scrolls through its history.
4. In the toolbar above the selection, tap **Copy**. The app puts the text on the clipboard and removes the selection. **Select all** selects all of the text, with the history.

A tap or typing removes the selection. On a hardware keyboard, Ctrl+Shift+C copies the selection.

## Ports

The **Ports** panel shows the TCP ports on the agent host where programs of the agent user listen. An example is a development server.

To forward a port of the phone to a port of the agent host, press **Forward** on a port, or type a port or `host:port`.

- The forward listens on the loopback address of the phone. It uses the same port number if it is free. Thus, the browser and other apps of the phone can open the server at `localhost`.
- Forwards continue when Loom is not on the screen. A notification shows the forwards and lets you stop them.
- When the app connects again, it starts the forwards again on the same ports.

## Jobs

The **Jobs** panel shows the [background jobs](sessions.md#background-jobs) of the agent. Its button shows the number of jobs that run. Running jobs come first. Each job shows its command, its state, how long it ran, and its session.

- Tap a job to see the last part of its output. The app reads the output again every two seconds while the job runs. The copy button copies the output.
- Press the stop button of a running job to stop it.

The card of a `shell` call that started a job shows the job number and its state. Tap it to open the job in the Jobs panel.

The app asks you before an action stops running jobs:

- Archiving a session, also with its archive button in the session list. Clearing a conversation with `/clear`. The dialog shows the number of jobs.
- **Stop codespace** and **Close codespace**.

## Connections

The app keeps its connections to the agents while it runs. If a connection stops, the app connects again automatically. Open conversations then get the messages that they did not get.

When the app comes back on the screen or the phone changes networks, the app examines each connection immediately. It does not wait for the heartbeat timeout.

If the app and an agent use different protocol versions, the app tells you which of the two to update. To update the agent, use **Update agent…** in the menu of the codespace in the desktop client. A new codespace gets a new `loom-agent`. See [Oracle, hosts, and agents](install.md#oracle-hosts-and-agents).

## Notifications

If you build the app with a Firebase project, it shows a notification in these conditions, also when the app is closed:

- A tool call waits for approval.
- A turn is complete or fails.

Tap a notification to open the session. The app does not show notifications for the session on the screen. Each type of notification has its own channel in the notification settings of the system.

A notification also has buttons. Each button asks you to unlock the phone first.

- **Allow** and **Deny** on a tool call that waits for approval. They allow or deny only this call.
- **Reply** on a complete or failed turn. Type a message and send it. If a turn runs, the message waits in the queue.

The app connects to the agent to do the action. If the action is complete, the notification goes away. If the app cannot do it in 20 seconds, the notification tells you why. Tap it to open the session.

A notification of a tool call from an earlier agent has no **Allow** and **Deny** buttons. To get them, update the agent with **Update agent…**.

When the app connects to a paired oracle, it tells the oracle where to send notifications. The agents of the codespaces encrypt each notification with the keys from the pairing. Then they send it to the relay of the oracle, which sends it through Firebase Cloud Messaging. Thus, Google sees only encrypted data.

## Fonts

**Font** in the menu of the start screen opens a font screen with a preview. You can set these items:

- The text size, from 80% to 130% of the system size.
- The size of the text in blocks, from 70% to 130% of the app text. Blocks are the arguments and output of tool calls, and the reasoning of answers.
- The font of the app text.
- The font of code. Code is the arguments and output of tools, code in answers, notes, and keys.

The default code font is JetBrains Mono, which is part of the app.

In addition to the fonts of the system, you can search all Google Fonts by name:

- You can filter by script, such as Korean, Japanese, or Chinese.
- For text, you can also filter by category.
- The code tab shows only monospaced fonts.

Each of the two fonts can also have a fallback font from Google Fonts. The fallback font shows the characters that the font does not have, such as Hangul in JetBrains Mono. The app uses the fallback font before the fonts of the system.

Google Play services downloads a Google font when the app shows it for the first time.

The list of Google Fonts of the app is `android/app/src/main/assets/google-fonts.tsv`. `scripts/fonts/generate.py` writes this list from the directory of the Google Play services font provider and the metadata of fonts.google.com. To add new fonts to the list, run the script again.

## About

**About** in the menu of the start screen shows the version, the copyright, and the license of Loom. Below are the license and the notice of Loom, the fonts, the Android libraries, and the Rust crates that the app is built from. Type in the search field to find a library or a crate by its name, version, or license. Tap an item to show its license texts. **Source code** opens the repository of Loom in the browser.
