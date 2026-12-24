# Sessions

## Session states

| State | Meaning |
| --- | --- |
| Thinking | The model sends its reasoning, or it did not send output yet. |
| Responding | The model sends its answer: text or tool calls. |
| Running a tool | The agent runs tool calls. This includes the time when a call waits for a different session to release a file or the workspace. |
| Waiting for approval | A tool call waits for your approval. When [tool calls run at the same time](#tool-calls), the session shows this state while any of them waits for your approval. |
| Waiting for a job | The model waits for a [background job](#background-jobs) to end. |
| Completed | The turn is complete, but you did not open the session after it. |
| Idle | You opened the completed session. A turn that failed or that you stopped also makes the session idle. |

A completed session becomes idle when you show it in a client and the window of the client is active. The agent tells all clients.

## Slash commands

Type `/` at the start of the prompt box to see the commands of the session. The desktop client and the Android app have the same commands.

| Command | Effect |
| --- | --- |
| `/compact [focus]` | Summarize the earlier turns to free context. The optional focus tells the summary what to keep, for example `/compact the API changes`. |
| `/clear` | Start the conversation again. See [Clear a conversation](#clear-a-conversation). |
| `/continue` | Continue the last turn without a new message. See [Continue a turn](#continue-a-turn). |
| `/model` | Choose the model of the session. |
| `/effort [none\|minimal\|low\|medium\|high\|xhigh]` | Set the reasoning effort of the session. |
| `/policy [ask\|allow\|allow-harmful\|deny]` | Set the action for tool calls that no policy rule matches. See [Policy and harmful tool calls](policy.md). |
| `/comment-guard [on\|off]` | Turn the [comment guard](comment-guard.md) of the session on or off. |
| `/rename [title]` | Rename the session. |
| `/new [directory]` | Start a new session in the codespace. With a directory, the session works in it. See [Working directory](#working-directory). |
| `/cd [directory]` | Change the [working directory](#working-directory) of the session. |
| `/resume` | Open an archived session. |
| `/archive` | Archive the session and close its tab. |
| `/unarchive` | Restore an archived session to the list. Only an archived session has this command. |
| `/system-prompt` | Show the [system prompt](#system-prompt) and the tools. |
| `/help` | Show the commands. |

A command without its optional argument opens a dialog. For example, `/effort` opens the list of efforts, and `/effort high` sets the effort immediately.

The list of commands shows only the command names, not the argument values. On the desktop, use `up` and `down` to select a command, `enter` to run it, `tab` to add an argument, and `escape` to close the list. In the Android app, tap a command to run it, or tap the pencil to add an argument.

A message is a command only when its first word is a known command. For example, `/etc/hosts is wrong` goes to the model as a usual message. A known command with an incorrect argument shows an error and stays in the prompt box.

`/compact`, `/clear`, `/continue`, and `/cd` are not available during a turn. The other commands are available during a turn: the agent uses a new setting at the next model call.

The status bar of the desktop client and the row above the prompt box of the Android app show the settings of the session. To change a setting, use its command. On the desktop, you can also click the setting in the status bar.

## Working directory

Each session has a working directory. The shell commands of the session start in it, and the tools resolve relative paths from it. In a codespace, the default is `/workspaces`, the root of the codespace. The session can still read and change all files under the root.

To choose the directory:

- When you start a session, type the directory in the **New session** dialog. The desktop client and the Android app show this dialog. `/new <directory>` starts a session in the directory immediately.
- To change the directory of a session, run `/cd <directory>`. `/cd` without a directory opens a dialog. You cannot change the directory during a turn.

A directory can be absolute or relative to the root. It must be a directory under the root.

The working directory also selects:

- The [notes](#notes) that the session uses.
- The `AGENTS.md` files in the system prompt: the file of the root, and the file of each directory between the root and the working directory.
- The **Changes** panel of the desktop client and the Android app. It shows the changes of the working directory of the active session.

If the working directory is deleted, the next message fails until you change the directory with `/cd`.

### Worktree sessions

The **New session** dialog of the desktop client and the Android app has a **Worktree branch** field. When you type a branch, the agent makes a new git worktree of the repository in the directory, with a new branch, under `/workspaces/worktrees`. The directory must be the top of a repository. The session works in the worktree and uses the notes of the repository.

When you archive the session, the agent removes the worktree. The branch and its commits stay in the repository. The agent keeps the worktree when it has uncommitted changes or untracked files, or when a session that is not archived works in it.

When you unarchive or resume the session, the agent makes the worktree again in the same directory, on the same branch. If another worktree took that directory, the agent adds a number to the directory name, for example `app-login-2`.

If the branch was deleted while the session was archived, the agent makes a new branch with the same name from the current branch of the repository. The session shows a warning, and the model gets a message, with the commit that the worktree had before.

## Messages during a turn

You can write a message while the agent works. During a turn, the prompt box has two send actions:

- **Queue** (`enter`): The message waits until the turn is complete. Then it starts the next turn. Each queued message starts one turn, in sequence.
- **Steer** (`ctrl-enter`, `cmd-enter` on macOS, or the **Steer** button): The message goes into the running turn at its next step. The next step is after the results of the current tool calls. If the model answered without tool calls, the next step is immediately after the answer. Then the turn continues.

The waiting messages show above the prompt box. To edit a waiting message, click its **×**. The message goes back into the prompt box.

The session keeps the waiting messages, also when the agent restarts. If a turn fails or you stop it, the messages wait until the next turn is complete. Thus, nothing runs automatically after you stop a turn.

The Android app has the same **Queue** and **Steer** buttons.

## Tool calls

The model can make several tool calls in one response. By default, these calls run at the same time. For example, the model reads several files, or runs a build and a search, without waiting for each call. The system prompt tells the model that parallel tool calls are enabled, to make all of its independent calls in one response, and to make a call that needs the result of a different call in a later response.

Each call goes through the [policy](policy.md) by itself, so several calls can wait for your approval at the same time. While a call waits for approval, the other calls run. The model gets the results in the order of its calls, after all of the calls are complete.

If you stop the turn, all of the running calls stop.

To run the calls of one response one after another, in their order, set `tools.parallel_calls` to `false`. See [Agent configuration](configuration.md#tools). Then, if you stop the turn, the calls that did not start do not run.

## Background jobs

The agent can run a command in the background as a job, for example a server, a long build, or a long test run. Then it continues with its work while the job runs.

The model starts a job with `background: true` in a call of the `shell` tool. The policy, the [harmful check](policy.md#harmful-tool-calls), and the environment are the same as for other shell commands. The call returns immediately with the ID of the job and the path of its log file. If the job ends in the first two seconds, the call returns its result as a usual command does.

A command that runs in the foreground longer than `tools.shell.timeout` (by default one minute) moves to the background as a job. The command continues, and its earlier output goes to the start of the log file. The call returns the ID of the job, the path of its log file, and the last lines of the output. A move to the background does not count against `max_jobs`. A `timeout` in the tool call still stops the command at its time, in the foreground or as a job.

While a job runs, the model continues with work that does not need the result of the job. When it has nothing else to do, the system prompt tells it to end its turn instead of waiting: the message about the ended job starts a new turn. For a short job whose result it needs right away, the model can call `job_status` with `wait`, the longest time to wait in seconds, and the session shows **Waiting for a job**. The turn continues while the model waits, so a message that you send with **Queue** waits until the turn is complete. To ask something during the wait, send the message with **Steer**:

- When the job ends, `job_status` returns the exit code and the last lines of the output. The agent does not send a second message about this job.
- When the time runs out, `job_status` returns the state of the job and the last lines of its output.
- When you send a steering message, the wait stops, and the model gets your message. The model answers, and then it can wait again.
- When a different job of the session ends, the wait stops, and the model gets the message about that job.
- When you stop the turn, the wait stops. The job continues.

When the wait stops before the job ends, the result tells the model that the job still runs and that its result is not available yet.

The system prompt tells the model how to use jobs: when to start a command as a job, when to wait for a job, and that it must not wait with `sleep`.

The output of a job goes to its log file. The agent hides secret values in the log, as it does in other output. A log file has the same size limit as other saved output (`tools.shell.max_saved_output`).

When a job ends and the model does not wait for it, the agent tells the session. The message has the exit code and the last lines of the output, and the IDs of the jobs of the session that still run:

- If a turn runs, the message goes into the turn at its next step, as a steering message does.
- If the session is idle, the message starts a new turn. This also occurs after you stopped the last turn.
- If the job ends during a turn that then fails or that you stop, the message waits for the next turn.

The clients show the message as a line in the conversation.

The model can use these tools for the jobs of its session. The agent allows them unless a rule tells otherwise.

| Tool | Effect |
| --- | --- |
| `job_status` | Lists the jobs of the session, or shows one job and the end of its output. With `wait`, it first waits up to that many seconds for the job to end. A steering message or the end of a different job stops the wait early. |
| `job_stop` | Stops a job. Its processes get `SIGTERM`, and `SIGKILL` after three seconds. |

When the agent compacts the context, it keeps the messages that tell which jobs started. A summary also lists the jobs that are running, with their commands and log files.

Jobs continue when you stop a turn. The agent stops the jobs of a session when you:

- Clear the session.
- Archive the session, or close its tab.
- Delete the session.

The agent also stops all jobs when it stops, for example when the codespace stops. If the agent stopped without this, for example after a crash, it stops the jobs that it left running when it starts again. These jobs show as lost.

To turn off background jobs or to change their limits, see [Tools](configuration.md#tools).

## Clear a conversation

To start a conversation again, run `/clear`. The agent deletes the conversation and its history permanently. If [background jobs](#background-jobs) of the session run, the client asks you first, because the agent stops them.

These items stay:

- The name, the model, and the reasoning effort of the session.
- The tasks of the session.
- The tool approvals that you gave to the session.
- The notes.

The agent stops the [background jobs](#background-jobs) of the session.

## Rewind a conversation

To go back to the point before one of your messages:

- On the desktop, click the rewind button on the message.
- In the Android app, long-press the message and choose **Rewind to here**.

The agent deletes the message and all messages after it. The message goes back into the prompt box. You can edit it and send it again. All clients of the agent show the shorter conversation.

A rewind changes only the conversation:

- Files in the workspace do not change. The agent does not undo the changes of the deleted turns.
- The tasks, the notes, the settings of the session, and the waiting messages do not change.
- The [background jobs](#background-jobs) continue.

Limits:

- You cannot rewind during a turn.
- After a compaction, you can rewind only to the last message before the summary, or to a message after the summary.
- You cannot undo a rewind.

## Continue a turn

When a turn failed, when you stopped it, or when the agent restarted during it, run `/continue`. The agent starts a new turn without a new message, and the model continues from the conversation as it is. Background job messages that wait go into the new turn.

When a response hits the output token limit of the model, the turn fails. The agent does not run the tool calls of that response, because their arguments can be incomplete. Run `/continue` to let the model continue the response or send the tool calls again.

You can run `/continue` only when the session is idle and its last turn did not complete.

## System prompt

To see what the model gets in addition to the conversation, do one of these steps:

- Run `/system-prompt`.
- In the desktop client, right-click the tab of a session and choose **System prompt**.
- In the command palette, choose **session: show system prompt**.

A tab shows the system prompt of the next model call of the session. It contains:

- The built-in instructions.
- The `AGENTS.md` files.
- That the tool calls of one response run at the same time, if they do.
- How to use background jobs, if they are on.
- The environment, with the date in KST (UTC+9).

Problems with the instructions show above the prompt. An example is an `AGENTS.md` file that is too large.

**Tools** shows the tools that the model can use. Click a tool to see its description and the JSON schema of its parameters.

The refresh button reads the prompt again. For example, use it after you change an `AGENTS.md` file.

## Notes and tasks

Each directory has notes, and each session has a task list. The agent uses them for its work.

- They stay when a conversation is compacted or cleared.
- They are not files in the workspace.
- The agent does not add them to the instructions of the model. The agent reads them when it needs them. Its instructions tell it to read them again after a compaction.

### Notes

The notes are the knowledge about a directory: how to set up, build, test, and run the project, the conventions, your preferences, the decisions that stay true, and known problems with their causes and workarounds. Each directory has its own notes, and all sessions with that [working directory](#working-directory) share them. A worktree session shares the notes of its repository. In a codespace, the other codespaces of the environment also get the notes of each directory, for example `/workspaces/server`. Thus, the next session can use what a session found. The notes stay when you delete a session.

The agent uses these tools:

- `notes_read` reads the notes. When the notes are more than 8 KiB, it gives only their outline: each heading with the size and the first line of its section. Then the agent reads the sections that it needs with `section`, or all of the notes with `all`.
- `notes_edit` changes a part of the notes with a patch.
- `notes_write` replaces all of the notes.

`notes_write` does not replace notes that are not empty if the session did not read all of them after the last change. The last change can be by you, by a different session, by a cleanup, or by a compaction or clear of the conversation. Thus, no change is lost without notice.

The instructions of the agent tell it to keep the notes short and readable:

- The notes keep only what is hard to find again, such as a trap and its workaround, or your preference.
- Each bullet has one short fact, under a heading for its topic.
- When a fact changes, the agent replaces it. When a fact no longer matters, the agent removes it.
- The notes do not keep the progress of the work, the results of single runs, or what the code, git, or logs already show. The state of the work in a session goes into its task list.

#### Cleanup after an archive

When you archive a session that changed the notes, the model of the session cleans up the notes in the background. It gets the notes, the title, the tasks, and the changes to the notes of the session, and the end of its conversation. In the lines that the session added or changed, it removes the progress and the history of the work, the results of single runs except their lessons, and the facts that are no longer true. It splits lines with several facts into short lines, and moves the lasting facts under the headings of their topics. It also removes repeated lines. It does not change other lines. The agent applies the result as a patch, so a change that you or a session makes at the same time is not lost. The cleanup uses one request to the model. If the request or the patch fails, the notes do not change, and the agent writes a warning to its log.

To turn off the cleanup, set `tools.notes.cleanup: false` in `agent.yaml`.

In a codespace, the agent then sends its notes to the oracle, also when only you changed them. If a different codespace changed the notes of the same directory, the same request to the model also merges their changes. See [Agent configuration in a codespace](oracle.md#agent-configuration-in-a-codespace).

An agent from a version with notes for each session starts with the old notes of all its sessions. Each part has a heading with the title of the session.

An agent from a version with one set of notes for the agent puts them in the notes of its root. In a codespace, they go to the directory that the environment had for its notes.

### Tasks

The task list is the plan and the state of the work in the session. It has numbered tasks. The status of a task is created, in progress, or done. The text of a task can also have what the agent needs to continue it, such as its branch or pull request.

- `tasks_read` reads the task list.
- `tasks_update` adds, changes, and removes tasks. It applies all changes of a batch, or no change.

### Notes and Tasks tabs

The **Notes** tab shows the notes of the working directory of the active session of the codespace. The top of the tab shows the directory. It opens as a tab of the codespace, next to the sessions and the terminals, so long notes have more space. To open it, press `ctrl-shift-n`, choose **Notes** in the **+** menu of a pane, or choose **agent: notes** in the command palette. If the tab is open already, it shows. When you show a session with a different directory, the tab shows the notes of that directory. If the tab has unsaved changes, it waits until you save or revert them. You can edit the notes there:

- **Save** (`ctrl-s`) keeps your text.
- **Revert** deletes your changes.
- **Clear notes** deletes all text of the notes.

If a session changes the notes while you have unsaved changes, your changes stay. The tab lets you load the text of the agent or replace it with your text. If you close the tab while it has unsaved changes, the client asks you to save or discard them.

The **Tasks** tab of the right panel shows the task list. To open it, press `ctrl-shift-t` or choose **panel: tasks**. Each task shows its number, such as `#3`. The agent uses this number to identify the task. When you remove tasks, the other tasks keep their numbers.

- To add a task, type it in the box at the bottom and press `enter`. `shift-enter` starts a new line.
- To change the status, click the circle of the task. The status changes from created to in progress to done.
- To edit a task, click its text. `enter` saves the change and `escape` cancels it.
- To remove a task, click the trash icon.
- To remove all tasks that are done, click **Clear done**.

Your changes apply immediately. If you and the agent change the list at the same time, the later change is kept.
