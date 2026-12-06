# Oracle

The oracle is the central service of Loom.

The oracle does these things:

- It is the relay between the clients and the agents of the codespaces.
- It has a control service. Paired devices manage hosts, Git providers and credentials, model accounts, secrets, presets, workspaces, notes, and volumes through this service.
- It starts codespaces on hosts. See [Hosts and codespaces](host.md).
- It keeps its data in a SQLite store. It encrypts the secrets in the store with a master key.

Prebuilt binaries of `loom-oracle` are on the [releases page](https://github.com/chiwanpark/loom/releases). Or build it from source:

```sh
cargo build --release --bin loom-oracle
```

`loom-oracle` has three commands: `serve`, `config`, and `pair`.

## Set up an oracle

1. Run `loom-oracle config init`. It writes `~/.config/loom/oracle.yaml`.
2. In `oracle.yaml`, set `url` to the URL that clients and agents use, for example `wss://oracle.example.com`.
3. Run `loom-oracle serve`. At the first start, the oracle makes its master key, its host keys, and its store.
4. Run `loom-oracle pair` on the same machine. It shows a one-time `loom://` link and a QR code for the first device.
5. In the desktop client, use **Pair with an oracle** and paste the link (or scan the QR code in the Android app). `loom-oracle pair` stops when the device is paired.

After this, the first device makes the links for the other devices on the **Devices** page of the oracle settings in the desktop client. You do all other configuration in the desktop client too. See [Oracle settings](desktop.md#oracle-settings).

`loom-oracle pair --host` makes a one-time link for a host, as **Add host…** on the **Hosts** page does. Give it to `loom-host join`.

`loom-oracle serve --wait` waits until `oracle.yaml` exists, is valid, and sets `url`. If `master_key` is set, it also waits until the directory of the key exists. If the store exists, it waits until the key exists. Until then, it writes what is missing to its log and checks again every 5 seconds. The [Incus image](incus.md) uses this mode.

`loom-oracle config check` validates `oracle.yaml`. `loom-oracle config schema` shows its JSON Schema. `--config` or `LOOM_ORACLE_CONFIG` selects a different file.

## `oracle.yaml`

| Key | Meaning |
| --- | --- |
| `url` | The public URL of the oracle. Pairing links contain it. If it is not set, the oracle uses `ws://` or `wss://` with `listen`. |
| `listen` | The address of the relay and the control service, for example `127.0.0.1:8080`. |
| `metrics_listen` | The address of `/metrics`. See [Metrics](#metrics). |
| `tls` | The `cert` and the `key` files, for `wss://` without a proxy. |
| `cloudflare_access` | The `team_domain` and the `audience` of Cloudflare Access. The oracle then accepts only connections with a valid token. |
| `push` | The notifications for the Android app. See [Notifications for the Android app](#notifications-for-the-android-app). |
| `limits` | The limits of the relay, for example `max_frame` and `idle_timeout`. |
| `logging` | The log level. |
| `data_dir` | The directory of the store and the host keys. The default is `~/.local/share/loom/oracle`. |
| `master_key` | The file of the master key. The default is `master.key` in `data_dir`. |
| `codespaces` | The lifecycle of codespaces. See [Codespace lifecycle](#codespace-lifecycle). |

The relay of the oracle lets in only the agents of the codespaces. `oracle.yaml` has no `allowed_hosts`.

### Notifications for the Android app

The Android app gets notifications through Firebase Cloud Messaging. For this, the oracle needs the private key of a service account of the Firebase project of the app.

1. In the Firebase console, open **Project settings** and then **Service accounts**.
2. Click **Generate new private key**. The language of the code sample is not important.
3. Put the JSON file on the oracle machine. Only the oracle must be able to read it.
4. Add the file to `oracle.yaml`:

```yaml
push:
  fcm:
    service_account: /etc/loom/firebase-service-account.json
```

The Android app gives its push token to the oracle. The oracle gives the tokens to the agents of the codespaces. The agents send the notifications through the relay of the oracle.

The oracle has these metrics for notifications:

| Metric | Meaning |
| --- | --- |
| `loom_relay_pushes_sent_total` | Notifications that the oracle sent. |
| `loom_relay_pushes_rejected_total` | Notifications to tokens that Firebase does not know. The agents then forget these tokens. |

### Codespace lifecycle

| Key | Default | Meaning |
| --- | --- | --- |
| `codespaces.idle_stop` | `30m` | The oracle stops a ready codespace after this time without activity. `0s` turns it off. |
| `codespaces.retention` | `30days` | The oracle deletes a codespace after it is stopped for this time. `0s` turns it off. |
| `codespaces.closed_retention` | `7days` | The oracle removes closed codespaces from its list after this time. `0s` keeps them. |
| `codespaces.check_interval` | `1m` | The time between two checks of the idle stop and the retention. |
| `codespaces.archive` | `true` | The oracle keeps the sessions of a codespace when the codespace closes. See [Session archive](#session-archive). |
| `codespaces.archive_retention` | `90days` | The oracle deletes an archive and its closed codespace after this time. `0s` keeps them. |
| `codespaces.archive_max_size` | `1GiB` | The maximum size of the session files of one codespace. The oracle does not keep larger sessions. |

A codespace is active when a client is connected to its agent, a turn runs, or a terminal is open. The agent tells the oracle when this changes. A codespace that waits to start its first message is not idle.

Each host can set its own limits and timeouts. They replace the defaults. See [Codespace limits](#codespace-limits).

## Master key

The master key encrypts the pairing secrets and Git tokens in the store.

- At the first start, the oracle makes the key file with mode `0600`.
- Keep a copy of the key in a safe place, apart from the store.
- The oracle does not start if the key is missing or if the key does not match the store.

The key can also be a systemd credential. If `master_key` is not set and `$CREDENTIALS_DIRECTORY/master.key` exists, the oracle uses this file. For example, add this line to the service with `sudo systemctl edit loom-oracle.service`:

```ini
[Service]
LoadCredential=master.key:/etc/loom/oracle-master.key
```

`loom-oracle pair` also needs the key. If the key is a credential, give the same credential to the `pair` command.

## Run the oracle as a system service

`contrib/systemd/loom-oracle.service` runs the oracle as the system user `loom-oracle`. The data directory is `/var/lib/loom-oracle`.

```sh
sudo useradd --system --home-dir /var/lib/loom-oracle --shell /usr/sbin/nologin loom-oracle
sudo install -m755 loom-oracle /usr/local/bin/
sudo loom-oracle --config /etc/loom/oracle.yaml config init
```

In `/etc/loom/oracle.yaml`, set `url` and add `data_dir: /var/lib/loom-oracle`. Then start the service and pair the first device:

```sh
sudo install -m644 contrib/systemd/loom-oracle.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now loom-oracle.service
sudo -u loom-oracle loom-oracle --config /etc/loom/oracle.yaml pair
```

## Limits

The oracle uses the limits from `limits` in `oracle.yaml`. A connection uses the limits of its IP address until it proves its identity:

- An agent uses its own limits after it registers.
- A device uses its own limits after it opens a channel to the control service.

Thus, many agents and devices behind one public IP address do not share one limit. Before this change, all limits applied to each IP address.

## Codespace limits

Each host has these limits. Set them with **Limits…** in the **⋯** menu of the host on the **Hosts** page of the desktop app settings.

| Limit | Meaning |
| --- | --- |
| Maximum codespaces | The maximum number of open codespaces, running or stopped. `max_codespaces` in `host.yaml` also applies. The smaller value applies. |
| Maximum running codespaces | The maximum number of running codespaces. To create or resume a codespace, stop or close a different one first. |
| Idle stop | Replaces `codespaces.idle_stop` for the codespaces of the host. `never` turns it off. |
| Retention | Replaces `codespaces.retention` for the codespaces of the host. `never` keeps stopped codespaces. |

A list of codespaces shows when the oracle stops each idle codespace and when it deletes each stopped codespace.

## Metrics

When `metrics_listen` is set, `/metrics` gives the metrics of the relay and these gauges:

| Metric | Meaning |
| --- | --- |
| `loom_oracle_codespaces{state}` | The codespaces in each state. |
| `loom_oracle_codespaces_active` | The ready codespaces with a client, a running turn, or a terminal. |
| `loom_oracle_codespace_sessions` | The sessions in running codespaces. |
| `loom_oracle_codespace_busy_sessions` | The sessions with a running turn. |
| `loom_oracle_codespace_connections` | The client connections to running codespaces. |
| `loom_oracle_hosts_connected` | The connected hosts. |
| `loom_oracle_devices_connected` | The connected devices. |
| `loom_oracle_host_codespaces_running{host}` | The running codespaces of each host. |
| `loom_oracle_host_cpus_limit{host}` | The sum of the CPU limits of the running codespaces of each host. |
| `loom_oracle_host_memory_limit_bytes{host}` | The sum of the memory limits of the running codespaces of each host. |

The agents send their session metrics every 5 minutes and when their activity changes.

## Audit log

The oracle records each change: pairings, devices, hosts, workspaces, presets, credentials, and codespaces. The entries show the device that made the change. Entries without a device are changes of the oracle itself, such as an idle stop (`codespace_idle_stopped`) or a deletion after the retention (`codespace_expired`). Read the log in **Settings > Audit log** of the desktop app.

## Session archive

When a codespace closes, the oracle keeps a read-only copy of its sessions. This occurs when you close a codespace and when the oracle deletes a codespace after `codespaces.retention`.

1. The oracle stops the instance, so that the session files of the agent are complete.
2. The host copies the session files from `~/.local/share/loom/sessions` in the instance to `archive/` in its data directory.
3. The oracle reads the copies in parts of 1 MiB and checks their size and SHA-256 checksum. It keeps them in `archive/<codespace>` in its data directory.
4. The host deletes the instance and the copies.

If the host is not connected, the archive and the delete wait for the host. If the archive fails for a different cause, for example because the sessions are larger than `codespaces.archive_max_size`, the host deletes the instance and the codespace shows the error.

A lost codespace has no archive, because its instance is not there.

Only the agents of the same workspace read an archive. Clients do not read it. To continue a session of a closed codespace, resume it in an open codespace of the same workspace:

- In the desktop client, click **Resume** below the prompt box. See [Resume a session](desktop.md#resume-a-session).
- In the Android app, choose **Resume a session** in the menu of a session.

The list shows the sessions of the archives that have a conversation. The agent copies the session with its conversation, events, and tasks. The oracle then marks the session as resumed, and the list does not show it again. The archive does not change, and the oracle deletes it after `codespaces.archive_retention`.

## Git providers

A Git provider is github.com or a GitHub Enterprise Server. It has a name, a web URL, an API URL, an optional Git identity, and a route.

- With the route `direct`, the oracle sends API calls to the provider.
- With the route `hosts`, the oracle sends each API call through a connected host that reaches the provider. Use this route when the oracle cannot reach the provider.

Each host tests which providers it reaches when it connects and when a provider changes. The oracle keeps a result for 10 minutes.

A workspace can have up to 20 repositories. The oracle finds the provider of a repository from the start of its URL. A repository whose URL matches no provider is public: the codespace clones it without a credential.

When you save a workspace, the oracle sets the base branch of each repository that has no base branch. It uses the default branch that the provider tells for the repository at that time. If the oracle cannot find the default branch, for example because the repository has no provider, the base branch stays empty and the oracle gives a warning. Then a codespace uses the default branch of the repository when it clones it. A later change of the default branch on the provider does not change the workspace. To use the new default branch, clear the base branch and save the workspace again.

The host of a workspace must reach the providers of all its repositories:

- When you save a workspace, the oracle refuses it if the host is connected and cannot reach a provider.
- When you make a codespace, the oracle refuses it if the host is not connected or cannot reach a provider.

### Empty repositories

A repository with no branches, such as a new empty repository on GitHub, has no base branch to start from. On GitHub, the first branch that you push to an empty repository becomes its default branch. Thus, when you create a codespace, the oracle asks the provider if each repository has branches. For an empty repository, the codespace uses the base branch of the repository instead of the branch that you gave or `loom/<codespace>`. If the repository has no base branch, the codespace uses the default branch that the provider tells. The oracle gives a warning for each repository whose branch changed. Then your first push makes the base branch.

The oracle cannot do this check for a repository that has no provider. Then the codespace clones the empty repository and makes its usual branch.

### Git credentials

A Git credential is a token of a provider, for example a fine-grained personal access token. The oracle keeps the token encrypted with the master key. A client cannot read a token back.

A credential has a scope:

- all repositories of the provider;
- the repositories of one owner;
- one repository (owner and repository).

When the oracle saves a credential, it reads the user and the expiry date of the token from the provider.

### Presets

A preset is an agent configuration with a name. It has an `agent.yaml` file, an optional `AGENTS.md`, and a selection of the skills of the oracle. The oracle validates the preset when you save it.

The YAML file can name model accounts of the oracle:

```yaml
llm:
  default_model: anthropic/claude-sonnet-4-5
  accounts:
    anthropic: work
```

- `llm.accounts` gives the model account of each provider. A codespace can use only the providers that have an account. The account must be of the same provider.

All names must exist when you save the preset. The oracle refuses to delete a model account while a preset uses it.

A preset cannot set `git.credentials`, `environment.secrets`, or `environment.secret_files`. Set the Git credentials and the secrets in the access of the workspace. See [Workspace access](#workspace-access).

The agent sets some sections itself: `allowed_roots`, `socket`, `storage`, `lifecycle`, `relay.enabled`, `relay.url`, and `environment.env_file`. A preset with one of these sections is not valid. In a preset, the default of `policy.default` is `allow`, because the codespace is the sandbox. The file can set `policy.default: ask`.

A preset selects skills by their names. The skills must exist on the oracle when you save the preset. See [Skills](#skills). A preset cannot set `skills.paths`. A preset that an earlier version saved with `skills.paths` keeps working, but the oracle refuses to save it again until you remove `skills.paths`.

When a preset, a model account, or a skill of a preset changes, the oracle sends `config_changed` with the names of the presets. When the secrets of a workspace change, or the value of a secret that a workspace uses changes, the oracle sends `config_changed` with the names of the workspaces. The codespaces of these presets and workspaces read the new configuration. New sessions use it at once.

### Skills

The oracle keeps skills in the [Agent Skills](skills.md) format. Many presets can select the same skill. Add and edit skills on the **Skills** page of the oracle settings in the desktop client.

- The name of a skill has up to 64 lowercase letters, digits, and single dashes between them, for example `code-review`.
- A skill has files with paths relative to its directory, for example `SKILL.md` and `scripts/run.sh`. It must have `SKILL.md`. The files are text.
- A skill has up to 200 files with up to 512 KiB together. The skills of a preset have the same limits together.
- The oracle refuses to delete a skill while a preset selects it.

An oracle of an earlier version kept the skill files in each preset. When the oracle starts with this version, it moves these files to skills. The name of each skill comes from its directory, in lowercase letters, digits, and dashes. Copies of a skill with the same files become one skill. When two presets have different skills with the same name, the second skill gets the name of its preset after its own name, for example `review-work`. A client of an earlier version cannot save a preset with skill files.

### Model accounts

A model account is a sign-in or an API key for one model provider. It has a name and a provider. The oracle keeps the credentials sealed with the master key and refreshes the tokens. Add and manage accounts on the **Models** page of the oracle settings in the desktop client.

A provider with a sign-in, such as `anthropic`, `github-copilot`, or `openai-codex`, can have a sign-in account. A provider such as `opencode-go` or a custom `openai-compatible` provider uses an API key account.

A codespace never gets a refresh token. The agent asks the oracle for an access token that is valid for 30 minutes or more. It asks again before the token expires. The oracle refreshes the token of an account only once at a time, so many codespaces can use one account. In a codespace, the agent cannot sign in or sign out. Its status shows the name of the account.

### Git in a codespace

For each repository, the codespace uses the Git credential of the workspace with the smallest scope that matches. If two credentials have the same scope, the first in the list wins. See [Workspace access](#workspace-access).

The codespace configures Git for each provider:

- The Git credential helper asks the oracle for the token of each repository when Git needs it. Git does not keep the token.
- `gh` uses the credential of the first repository of the provider. The codespace writes this token to the configuration file of `gh`.
- The Git name and email come from the provider. If the provider has no name, the codespace uses the login of the credential. If the provider is github.com and has no email, the codespace uses the noreply address of the login. For other providers, set the email on the provider. When the codespace has no email for a provider, the oracle shows a warning when you save the workspace.

When a provider, a credential, or the Git credentials of a workspace change, the oracle sends `git_changed` to the codespaces. They read the new setup.

### Agent configuration in a codespace

The agent of a codespace writes its preset and the secrets of its workspace to these files:

- `agent.yaml` goes to `~/.config/loom/agent.yaml`, and `AGENTS.md` goes to `~/.config/loom/AGENTS.md`.
- The skills go to `~/.config/loom/skills/`.
- The secrets go to `~/.local/share/loom/secrets.env`, with mode 0600. The agent reads this file as its environment file. The model sees only the variable names.
- The secret files go to their paths, with mode 0600. The agent hides their secret values from the model. See [Secret files](environment.md#secret-files).

The agent also reads `AGENTS.md`, `.loom/skills/`, and `.agents/skills/` of each repository of the workspace.

The oracle keeps the notes of each workspace, with a revision number. A new codespace gets the notes of its workspace. While the codespace runs, the agent does not send each change of its notes to the oracle. The agent sends its notes at these times:

- When you archive a session that changed the notes. One model call with the model of the session cleans up the notes for the archived session.
- Before the codespace stops or closes. The oracle waits up to 3 minutes for the agent before it stops the instance.

The agent sends its notes with the revision that its notes started from. If a different codespace or a device changed the notes of the workspace after that revision, the oracle refuses the notes. Then the agent gets the latest notes, merges them into its notes with one model call, and sends them again. After 3 refusals, the oracle keeps its notes. When a codespace resumes, the agent gets the latest notes of the workspace if its own notes did not change. The agent also sends a summary of each session: the title, the state, and the model.

## Workspace defaults

A workspace can have a default preset, a default number of CPUs, and a default memory limit. Set them in the workspace form of the desktop client or of the Android app.

- When a `create_codespace` request has no `preset`, the codespace gets the default preset of the workspace. If the workspace has no default preset, `create_codespace` refuses the request.
- When a request has no `cpus` or `memory_mib`, the codespace gets the default of the workspace. If the workspace has no default, the oracle uses 2 CPUs and 4096 MiB.
- The new codespace dialogs start with the defaults of the workspace. For a value that the workspace does not set, they use the value of the last codespace of the workspace. Each new codespace must select a preset.

When you save a workspace, the oracle checks that the preset exists and that the limits fit the host. The oracle does this check again when the host of the workspace changes. You cannot delete a preset while a workspace uses it as its default.

## Workspace access

The access of a workspace gives its codespaces Git credentials and secrets of the oracle. All codespaces of the workspace use the same access, with each preset. Set the access in the **Access** section of the workspace form of the desktop client, or under **Access (optional)** in the **New workspace** screen of the Android app.

- **Git credentials** is a list of Git credential names. See [Git in a codespace](#git-in-a-codespace).
- **Secret variables** gives the secret of each environment variable. Two variables can use the same secret.
- **Secret files** gives the secret of each file, for example the configuration file of a CLI. See [Secret files](environment.md#secret-files).

All names must exist when you save the workspace. When you save a workspace, the oracle shows warnings, for example for a repository that has no Git credential, or for a Git provider that has no email. The oracle refuses to delete a Git credential or a secret while a workspace uses it.

When the access of a workspace changes, the running codespaces of the workspace read the new access.

An oracle of an earlier version kept the access in the presets. When the oracle starts with this version, it copies the access to each workspace from the default preset of the workspace. If the workspace has no default preset, the oracle uses the preset of the newest codespace of the workspace. It does not combine the access of different presets. Then it removes the access from the presets.

## Workspace volumes

A volume keeps data after a codespace closes. Each volume belongs to one host, and its name is unique on that host. Define volumes in the details of each host on the **Hosts** page of the oracle settings in the desktop client, and mount them in workspaces on the **Workspaces** page.

Each mount specifies a volume, an absolute mount path, and whether the mount is read-only.
A workspace can mount only volumes of its host. If a workspace moves to a different host, the oracle refuses the change when the new host does not have all mounted volumes.
Mount paths cannot overlap each other, the repository clones, the agent data directories, or system directories.
Host directory volumes must use paths permitted by their host. The oracle checks the path against the rules of the host when you create the volume. See [host setup](host.md#host-directories).
The oracle checks volume support and directory paths when it saves a workspace with a connected host. It checks again before it starts each codespace.

Updating a workspace replaces its mount list for new codespaces only.
Before you delete a volume, remove its mounts from all workspaces and close the codespaces that still use it.
If a custom volume has already been created on the host, the oracle must reach that host to delete it.

## Control service

The control service is an agent with the instance name `oracle` on the relay of the oracle. Clients connect to it as they connect to an agent: through the relay, with the Noise handshake, and with Cloudflare Access if it is set. A pairing link to the oracle has the instance name `oracle`.

Each paired peer has a role: `device`, `host`, or `codespace`. Each role has its own commands. All roles can call `oracle_info`.

- A device pairs with a link from `loom-oracle pair` or `create_device_pairing`.
- A host pairs with a link from `loom-oracle pair --host` or `create_host_pairing`. If a host with the same label pairs again, it gets the new key and keeps its workspaces.
- A codespace agent pairs with the link in its bootstrap file. The link works only for its codespace, and the label of the peer is the ID of the codespace.

The messages are JSON. Receivers ignore fields and events that they do not know. The client and the oracle do not need the same version.

1. The client sends `{"type":"hello","version":1,"client":"<name>"}`.
2. The oracle replies with `hello`. The reply contains the oracle, the protocol version, and the peer: its ID, role, and label.
3. The client sends requests: `{"type":"request","id":<n>,"command":{"type":"<command>", …}}`.
4. The oracle replies with `{"type":"response","id":<n>,"result":{…}}` or with `"error":{"code":"…","message":"…"}`.
5. After `subscribe`, the oracle also sends `{"type":"event","event":{…}}`.
6. The oracle sends calls to a host: `{"type":"call","id":<n>,"call":{"type":"<call>", …}}`. The host replies with `{"type":"reply","id":<n>,"result":{…}}` or with `"error"`.

Commands of devices:

| Command | Fields | Result |
| --- | --- | --- |
| `oracle_info` | | `version`, `protocol`, `url`, `host_id` |
| `subscribe`, `unsubscribe` | | |
| `list_devices` | | `devices` |
| `rename_device` | `id`, `label` | `device` |
| `revoke_device` | `id` | |
| `set_push_token` | `token`, or no token to remove it | |
| `create_device_pairing` | `ttl_secs` (optional, 1 to 604800) | `pairing`, `link` |
| `list_pairings` | | `pairings` |
| `cancel_pairing` | `id` | |
| `create_host_pairing` | `ttl_secs` (optional) | `pairing`, `link` |
| `list_hosts` | | `hosts` |
| `remove_host` | `name` | |
| `set_host_environment` | `name`, `environment` | `host` |
| `list_environments` | | `environments` |
| `set_environment` | `name`, `environment` | `environment` |
| `delete_environment` | `name` | |
| `set_default_environment` | optional `name` | `environments` |
| `prebuild_environment` | `host`, optional `environment` | `hash`, `built` |
| `list_features` | | `features` |
| `set_feature` | `name`, `feature` | `feature` |
| `delete_feature` | `name` | |
| `set_host_ssh` | `name`, optional `destination` | `host` |
| `check_host` | `name`, optional `docker` | `host` with `checks` and `checked_at` |
| `update_oracle` | `version` | `version`. The oracle installs the release of `version` and restarts. See [Oracle, hosts, and agents](install.md#oracle-hosts-and-agents). |
| `update_host` | `name`, `version` | `version`. The host installs the release of `version` and restarts. |
| `update_codespace_agent` | `id`, `version` | `version`. The host restarts the agent of the codespace with the release of `version`. |
| `host_volumes` | `name` | `volumes`, each with `name`, `used_bytes`, `total_bytes`, or `error` |
| `list_git_providers` | | `providers` |
| `set_git_provider` | `name`, `web_url`, optional `api_url`, `git_name`, `git_email`, `route` | `provider` |
| `delete_git_provider` | `name` | |
| `list_git_credentials` | | `credentials` |
| `set_git_credential` | `name`, `provider`, optional `owner`, `repository`, `token` | `credential` |
| `check_git_credential` | `name` | `credential` |
| `delete_git_credential` | `name` | |
| `list_presets` | | `presets` |
| `set_preset` | `name`, `yaml`, optional `agents_md` and `files` (each with `path` and `content`) | `preset` |
| `get_preset` | `name` | `preset`, `files` |
| `delete_preset` | `name` | |
| `list_model_accounts` | | `accounts` |
| `start_model_login` | `account`, `provider`, `method` (`browser` with optional `redirect_uri`, or `device_code`) | `login`, `account`, `provider`, `prompt` |
| `complete_model_login` | `login`, `input` (`redirect` with `url`, or `code` with `code`) | `account` |
| `cancel_model_login` | `login` | |
| `set_model_api_key` | `account`, `provider`, `api_key` | `account` |
| `delete_model_account` | `name` | |
| `list_models` | `preset` | `models`, `default_model`, `errors` |
| `list_secrets` | | `secrets` |
| `set_secret` | `name`, `value` | `secret` |
| `delete_secret` | `name` | |
| `get_workspace_notes`, `set_workspace_notes` | `workspace`, and `text` to set | `workspace`, `text`, `updated_at` |
| `list_sessions` | optional `codespace` | `sessions` |
| `search_repositories` | `provider`, `query` | `repositories`, `more`, `errors` |
| `list_branches` | `provider`, `owner`, `repository` | `branches`, `default_branch`, `more` |
| `list_workspaces` | | `workspaces` |
| `create_workspace` | `name`, `host`, optional `environment`, `repositories` (each with `url`, optional `provider`, `directory`, and `base_branch`), optional `volumes`, `defaults`, and `access` | `workspace`, `warnings` |
| `update_workspace` | `name`, optional `host`, `environment`, `repositories`, `volumes`, `defaults`, and `access` | `workspace`, `warnings` |
| `delete_workspace` | `name` | |
| `list_volumes` | | `volumes` |
| `create_volume` | `host`, `name`, `kind` (`incus` or `directory`), optional `size_mib` or `path` | `volume` |
| `delete_volume` | `host`, `name` | |
| `list_codespaces` | | `codespaces` |
| `create_codespace` | `workspace`, optional `preset`, `cpus`, `memory_mib`, `base_branch`, `base_branches` (directory to branch), `branch` (the branch of the repositories without their own branch; default `loom/<codespace>`), `branches` (directory to branch), `skip_repositories` (directories not to clone), `client_version`, `first_message` (`text` and optional `model`) | `codespace`, `warnings` |
| `close_codespace` | `id` | `codespace` |

In `create_codespace`, the branch of each repository is its entry in `branches`, else `branch`, else `loom/<codespace>`. The branch of the codespace, which the clients show, is `branch`, else the branch that all of the repositories share, else `loom/<codespace>`. A repository of a provider that has no branches uses its base branch instead, and `warnings` tells about each change (see [Empty repositories](#empty-repositories)). Then the branch of the codespace is the branch that all of the repositories share, if they share one. The oracle refuses a directory that is not in the workspace, a name that is not a branch name, and a request that skips all of the repositories. It also refuses a branch that an open codespace of the workspace uses in the same repository.

A named environment has `base_image`, `setup_script`, `variables`, and `features`. The environment of a host has `ca_certificates` and `docker.registry_mirrors`. All are optional.

One named environment can be the default environment. Its `default` is `true` in `list_environments`. A workspace without an environment uses the default environment. If there is no default environment, the workspace uses the default image. `set_default_environment` with a `name` makes that environment the default environment. Without a `name`, it clears the default environment. The oracle refuses to delete the default environment while a workspace without an environment uses it. `prebuild_environment` without an `environment` builds the image of the default environment.

A named feature has `setup_script` and `variables`, both optional. `features` of an environment is a list of feature names, in the sequence of installation. Each feature must exist, and an environment can have each feature one time and up to 32 features. The oracle refuses to delete a feature while an environment uses it. Before the oracle sends an environment to a host, it puts the setup scripts of the features and of the environment into one setup script, and merges the variables. See [Features](host.md#features).

The `defaults` of a workspace have optional `preset`, `cpus`, and `memory_mib`. In `update_workspace`, `defaults` replaces all three values. Without `defaults`, the workspace keeps its defaults.

The `access` of a workspace has optional `git_credentials` (a list of credential names), `secrets` (variable to secret name), and `secret_files` (path to secret name). In `update_workspace`, `access` replaces all three values. Without `access`, the workspace keeps its access.

Each workspace mount has `volume`, `path`, and optional `read_only`. Each volume has `host`, `name`, `kind`, `created_on_host`, and optional `size_mib` or `path`.

Commands of hosts:

| Command | Fields | Use |
| --- | --- | --- |
| `host_report` | `report`: version, driver, CPUs, memory, and optional storage driver, Incus version, architecture, maximum number of codespaces, and `checks` | The host sends it after each connection. The checks are the results of `loom-host check` without the Docker test. |
| `host_instances` | `instances`: codespace, instance, oracle, running | The oracle deletes the instances that have no open codespace. It marks a codespace `lost` when its instance is missing. |
| `instance_progress` | `codespace`, `step` | A step of `create_instance`, for example the image build. |

Calls to hosts:

- `create_instance` sends the codespace, instance name, limits, environment, bootstrap file, agent version, and optional `volumes`. Each mount has `name`, `kind`, `path`, `read_only`, and optional `size_mib` or `source`.
- `delete_instance` and `list_instances` operate on instances.
- `check_workspace` sends `providers` and `directories`. The reply has a result for each item and `volumes: true` if the host supports volume calls.
- `provider_request` sends one API call to a provider.
- `delete_volume` sends `volume`, the name of the custom volume to remove.
- `prebuild_image` sends `environment` and `keep_environments`. The host builds the image if missing and replies with `hash` and `built`.
- `check` sends `docker`. The reply has `checks`, each with `name`, `status` (`ok`, `warning`, or `failed`), and `detail`.
- `volume_usage` sends `volumes`, the names of custom volumes. The reply has the used space of each volume.
- `update` sends `version`. The host installs `loom-host` of this release, and also `loom-agent` if `agent.path` is in the directory of `loom-host`. It replies with `version` and then restarts.
- `update_agent` sends `codespace`, `instance`, and `version`. The host puts the agent of this release in the instance and restarts the agent. The reply has `version`.

Commands of codespace agents:

| Command | Fields | Result |
| --- | --- | --- |
| `subscribe` | | The agent gets `device_keys_changed`, `git_changed`, `config_changed`, and `codespace_notes_wanted` for its codespace. |
| `codespace_bundle` | | The repositories, the branch, the keys and the push tokens of the devices, the relay URL, the preset, the Git setup of each provider, the agent configuration with the secret values, the notes, and `notes_revision`. |
| `codespace_agent` | `address`: `host_id`, `host_key`, `instance`, `version`, `notes_sync` | The relay of the oracle accepts this agent. The `agent` of the codespace shows the `version` of the agent. With `notes_sync`, the oracle sends `codespace_notes_wanted` before the codespace stops or closes. |
| `codespace_progress` | `step` | |
| `codespace_ready` | | |
| `codespace_failed` | `error` | |
| `git_credential` | `url` | `token` with `username`, `password`, and `expires_at`, or no token |
| `model_credentials` | | `sections` (the credential of each provider, without refresh tokens), `accounts`, `valid_secs`, `errors` |
| `codespace_notes` | `text`, optional `base` | `saved` and `revision`. With `base`, the oracle refuses the notes if their revision is not `base`. |
| `codespace_latest_notes` | | `text` and `revision` of the notes of the workspace |
| `codespace_notes_done` | | The oracle stops waiting for the notes of the codespace. |
| `session_summaries` | `sessions`, `removed`, `full` | With `full`, the oracle removes the sessions that are not in the list. |
| `take_first_message` | | `message`, or no message. The oracle gives the first message only once. |
| `list_archived_sessions` | | `sessions`: the sessions of the archives of the closed codespaces of the same workspace that have a conversation and were not resumed, newest first. Each has `codespace`, `branch`, `id`, `title`, `model`, `created_at`, and `updated_at`. |
| `get_archived_session` | `codespace`, `session`, optional `offset` | `session`, `state` (a part of at most 1 MiB of the session state from `offset`, in base64), `size` (the size of the whole state), and `tasks` |
| `archive_events` | `codespace`, `session`, optional `after` | `events` (in base64), `last`, `more` |
| `mark_session_resumed` | `codespace`, `session` | |

A codespace has one of these states: `provisioning`, `starting`, `ready`, `closing`, `closed`, `failed`, and `lost`.

The events are `device_changed`, `device_removed`, `pairing_changed`, `pairing_removed`, `host_changed`, `host_removed`, `workspace_changed`, `workspace_removed`, `codespace_changed`, `codespace_progress`, `codespace_removed`, `git_provider_changed`, `git_provider_removed`, `git_credential_changed`, `git_credential_removed`, `preset_changed`, and `preset_removed`. A closed codespace is removed with its workspace or its host. If a client reads the events too slowly, the oracle sends `events_lost`. Then the client reads the lists again.

Volume changes send `volume_changed` and `volume_removed` (with `host` and `name`) to devices.

Other events for devices are: `model_account_changed`, `model_account_removed`, `model_login_finished`, `secret_changed`, `secret_removed`, `workspace_notes_changed`, `session_changed`, `session_removed`, and `config_changed`. A device sign-in with a device code ends with `model_login_finished`.

The error codes are `bad_request`, `unknown_command`, `not_found`, `forbidden`, `conflict`, `unavailable`, and `internal`.

The oracle writes each change to the `audit` table of the store, with the peer that made it.
