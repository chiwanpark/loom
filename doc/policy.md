# Policy and harmful tool calls

The `policy` section of `agent.yaml` tells the agent what to do with each tool call.

## Actions

| Action | Effect |
| --- | --- |
| `ask` | The agent asks for your approval of each call. This is the default. For a call that can be harmful, the request shows the reason. |
| `allow` | The agent runs the call without approval. If the call can be harmful, the agent asks for your approval. |
| `allow_harmful` | The agent runs the call without approval and without the harmful check. |
| `deny` | The agent refuses the call. |

## Rules

Rules can match a tool and a command prefix. For example, a rule can allow `git status` and another rule can deny `sudo`.

```yaml
policy:
  default: ask
  rules:
  - tool: read
    action: allow
  - tool: shell
    command_prefix: ["git status", "git diff", "cargo check", "cargo test"]
    action: allow
  - tool: shell
    command_prefix: ["rm -rf /", "sudo"]
    action: deny
```

The agent allows the notes, tasks, `skill`, `job_status`, and `job_stop` tools, unless a rule tells otherwise. A `shell` call that starts a [background job](sessions.md#background-jobs) gets the same rules as other shell calls.

Rules can also use `allow_harmful`, for example to allow `git push --force` in a workspace.

`policy.default` sets the action of new sessions for calls that no rule matches. To select a different action for one session, run `/policy` in the desktop app or in the Android app. This includes `allow-harmful`. See [Slash commands](sessions.md#slash-commands).

**Allow for session** on the approval of a call that can be harmful adds an `allow` rule. Thus, the agent asks again for the next call that can be harmful.

## Harmful tool calls

When the policy allows a `shell`, `read`, `edit`, or `write` call, the agent first examines the call. If the call can be harmful, the agent asks for your approval and shows the reason.

The `read`, `edit`, and `write` tools can read and change files outside the workspace, as shell commands can. The policy decides on these calls: `ask` and `allow` ask for your approval of a call that can be harmful, `allow_harmful` runs it, and `deny` refuses it.

These calls can be harmful:

- `rm`, `rmdir`, `unlink`, `shred`, `mv`, `cp`, `chmod`, `chown`, `chgrp`, `tee`, `touch`, `truncate`, `dd`, and `ln` on a path outside the workspace. In a codespace, the workspace is all of `/workspaces`, also when the working directory of the session is a subdirectory.
- Output redirects (`>` and `>>`) to a path outside the workspace.
- `find -delete`, `find -exec rm`, `xargs rm`, and `rsync --delete` on a path outside the workspace.
- `edit` and `write` calls on a path outside the workspace.
- `read` calls on a path outside the workspace, because the file can have private data. Reads in the directories of the listed [skills](skills.md) are not harmful.
- Changes to the `.env` files and to the `.git` directory at the root of the workspace, and at the root of each git repository in the workspace, for example `/workspaces/app/.git`. Changes to `.env.example` are not harmful.
- Destructive git commands: `git checkout --`, `git restore`, `git reset --hard`, `git reset --merge`, `git push --force`, `git clean -f`, `git branch -D`, `git stash drop`, and `git stash clear`. `git restore --staged` is not harmful.
- `edit` and `write` calls on a protected path or a denied path.

These changes are not harmful:

- Changes and reads in the temporary directories: `/tmp`, `/var/tmp`, and `$TMPDIR`.
- Changes and reads in `policy.harmful.allow_paths`.
- Changes to `/dev/null` and to the standard streams. The deletion of these files is harmful.

A rule has priority over `policy.default`. Thus, the default rule that allows `read` asks for a read outside the workspace, also when the session uses `allow-harmful`. To read these files without approval, add their directory to `policy.harmful.allow_paths`, or change the action of the rule to `allow_harmful`.

### Paths

```yaml
policy:
  default: allow
  harmful:
    deny_paths: [./infra/production]  # paths whose changes are always harmful
    allow_paths: [~/.cargo, ~/scratch] # paths whose changes are not harmful
```

The paths in `allow_paths` must be absolute or start with `~`. In an allowed path, changes to `.env` and `.git` paths and the deletion of `/dev/null` are not harmful.

The paths in `deny_paths` can be absolute, start with `~`, or be relative to the workspace. `deny_paths` has priority over `allow_paths` and over the workspace. Changes to the parent directories of a denied path are also harmful. This also applies to glob patterns that can include a denied path.

### How the check works

- The check examines each command in `&&`, `||`, `;`, `|`, and newline chains.
- It starts in the [working directory](sessions.md#working-directory) of the session. It follows `cd`, the variables that the command set before, and the environment of commands. This includes `for` loops, `if` and `case` branches, and subshells.
- It resolves symbolic links. This also applies to files that do not exist yet.
- It does not examine heredoc bodies, quoted text, and shell comments.
- It examines the commands in `$(...)` and backticks.

### Variables and substitutions in paths

The check finds the value of a substitution when it can, and then examines the path as usual. It knows variables, expansions such as `${OUT:-build}` and `${file%.txt}`, and the output of simple commands such as `$(pwd)`, `$(mktemp -d)`, `$(dirname ...)`, and `$(git rev-parse --show-toplevel)`.

If a part of the path stays unknown, the known part before it decides:

- The change is not harmful when the known part keeps the path in a safe directory, for example `build/$name.txt`, `report-$name.txt`, or `/tmp/$name`. The check assumes that the unknown part does not leave this directory with `..` or a symbolic link.
- The change can be harmful when the path starts with the unknown part, for example `$name/cache`.
- The change can be harmful when the unknown part is a full name directly in the workspace or in a git repository, for example `./$name`. It can be empty, `.git`, or `.env`.
- The change can be harmful when the unknown part can be a denied path.

The check is not a sandbox. It cannot find all harmful commands, for example commands in a script file.
