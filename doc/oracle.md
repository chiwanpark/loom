# Oracle

The oracle is the central service of Loom.

The oracle does these things:

- It is the relay between the clients and the agents of the codespaces.
- It has a control service. Paired devices manage hosts, environments, Git providers and credentials, model accounts, secrets, presets, notes, and volumes through this service.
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

## Usage

The oracle keeps the usage of each model provider: the requests of the codespaces, their tokens, their estimated cost, and their times. Read it on the **Usage** page of the web page of the oracle. To sign a browser in to the web page, run `loom-oracle pair --web` on the oracle machine and open the link.

The page shows a chart per day and a table of the providers and their models for the selected period. The days start at midnight in the time zone of the browser. The table has these columns:

| Column | Meaning |
| --- | --- |
| Requests | All requests, with the failed and the interrupted requests. |
| Failed | The requests that ended with an error. |
| Input | The input tokens that are not read from or written to the prompt cache. |
| Cache write, Cache read | The input tokens that are written to and read from the prompt cache. |
| Output | The output tokens. |
| Cost | The estimated cost in USD. `No price` shows that no model has a known price. A `+` after the cost shows that some requests are to models without a known price. |
| First output, Duration | The average time of a completed request until its first output, and until its end. |

The usage has the requests of the conversations, the summaries of compaction, and the cleanups and merges of the notes. It does not have the web searches.

The cost is an estimate from the prices per token, not billing data. The agent knows the prices of the Anthropic models of the `anthropic` provider. For the models of other providers, also models other than Claude, set the prices in `telemetry.model_costs` of the preset. See [Cost](telemetry.md#cost). A new price applies to the requests after the next start of the agent, also when `telemetry.enabled` is `false`.

The agents send new usage every 10 seconds, and before their codespace stops or closes. When the oracle is not reachable, the agent keeps the usage in its data directory and sends it later. The oracle keeps the usage of deleted codespaces, and does not delete old usage.

The usage has the models of all providers. It is apart from the [OpenTelemetry export](telemetry.md) of the agents, which has only Claude models. Each of them works without the other.

## Audit log

The oracle records each change: pairings, devices, hosts, environments, presets, credentials, and codespaces. The entries show the device that made the change. Entries without a device are changes of the oracle itself, such as an idle stop (`codespace_idle_stopped`) or a deletion after the retention (`codespace_expired`). Read the log in **Settings > Audit log** of the desktop app.

## Session archive

When a codespace closes, the oracle keeps a read-only copy of its sessions. This occurs when you close a codespace and when the oracle deletes a codespace after `codespaces.retention`.

1. The oracle stops the instance, so that the session files of the agent are complete.
2. The host copies the session files from `~/.local/share/loom/sessions` in the instance to `archive/` in its data directory.
3. The oracle reads the copies in parts of 1 MiB and checks their size and SHA-256 checksum. It keeps them in `archive/<codespace>` in its data directory.
4. The host deletes the instance and the copies.

If the host is not connected, the archive and the delete wait for the host. If the archive fails for a different cause, for example because the sessions are larger than `codespaces.archive_max_size`, the host deletes the instance and the codespace shows the error.

A lost codespace has no archive, because its instance is not there.

Only the agents of the same environment read an archive. Clients do not read it. To continue a session of a closed codespace, resume it in an open codespace of the same environment:

- In the desktop client, click **Resume** below the prompt box. See [Resume a session](desktop.md#resume-a-session).
- In the Android app, choose **Resume a session** in the menu of a session.

The list shows the sessions of the archives that have a conversation. The agent copies the session with its conversation, events, and tasks. The oracle then marks the session as resumed, and the list does not show it again. The archive does not change, and the oracle deletes it after `codespaces.archive_retention`.

## Git providers

A Git provider is github.com or a GitHub Enterprise Server. It has a name, a web URL, an API URL, an optional Git identity, and a route.

- With the route `direct`, the oracle sends API calls to the provider.
- With the route `hosts`, the oracle sends each API call through a connected host that reaches the provider. Use this route when the oracle cannot reach the provider.

Each host tests which providers it reaches when it connects and when a provider changes. The oracle keeps a result for 10 minutes.

The host of an environment must reach the Git providers of the Git credentials of the environment:

- When you save an environment, the oracle refuses it if the host is connected and cannot reach a provider.
- When you make a codespace, the oracle refuses it if the host is not connected or cannot reach a provider.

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
- `llm.accounts.antigravity` gives the sign-in of the Antigravity CLI (`agy`) in the codespaces. The agent does not use this account itself. See [Antigravity CLI](#antigravity-cli).

All names must exist when you save the preset. The oracle refuses to delete a model account while a preset uses it.

A preset cannot set `git.credentials`, `environment.secrets`, or `environment.secret_files`. Set the Git credentials and the secrets in the access of the environment. See [Environment access](#environment-access).

The agent sets some sections itself: `allowed_roots`, `socket`, `storage`, `lifecycle`, `relay.enabled`, `relay.url`, and `environment.env_file`. A preset with one of these sections is not valid. In a preset, the default of `policy.default` is `allow`, because the codespace is the sandbox. The file can set `policy.default: ask`.

A preset selects skills by their names. The skills must exist on the oracle when you save the preset. See [Skills](#skills). A preset cannot set `skills.paths`. A preset that an earlier version saved with `skills.paths` keeps working, but the oracle refuses to save it again until you remove `skills.paths`.

When a preset, a model account, or a skill of a preset changes, the oracle sends `config_changed` with the names of the presets. When the secrets of an environment change, or the value of a secret that an environment uses changes, the oracle sends `config_changed` with the names of the environments. The codespaces of these presets and environments read the new configuration. New sessions use it at once.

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

The `antigravity` provider is the exception. See [Antigravity CLI](#antigravity-cli).

### Antigravity CLI

Loom does not call the models of Google itself. A codespace can call them with the [Antigravity CLI](https://antigravity.google/docs/cli) (`agy`), for example with `agy -p` in a shell command. The oracle keeps the sign-in of `agy` as a model account of the provider `antigravity`, and gives it to the codespaces of the presets that select it.

1. Sign in with `agy` on a Linux machine without a desktop session, for example in a codespace: `agy login --no-browser`. Without a D-Bus session, `agy` keeps the sign-in in a file instead of the keyring.
2. Copy the sign-in file: `~/.gemini/antigravity-cli/antigravity-oauth-token-unified`, or `~/.gemini/antigravity-cli/antigravity-oauth-token` if the first file does not exist.
3. On the **Models** page, add an account with the method **antigravity: agy credential**, and paste the file. The oracle checks that the file has a refresh token, and shows the email of the account.
4. Select the account in the preset:

   ```yaml
   llm:
     accounts:
       antigravity: google
   ```

The agent of the codespace writes the credential to `~/.gemini/antigravity-cli/antigravity-oauth-token` with mode 0600. Install `agy` in the codespace yourself, for example in the startup script.

Unlike the other accounts, the codespace gets the refresh token. `agy` asks Google for tokens of several scopes with the refresh token, so a short-lived access token alone does not work: `agy` then asks to sign in again when the token expires, and `agy login --status` and the shared `agy` server refuse it. Each codespace refreshes its own access tokens, and `agy` writes them back to its file. Google keeps the same refresh token on a refresh, so many codespaces can use one refresh token at the same time, and the oracle does not refresh anything.

The agent writes the file again only when the credential on the oracle changes, or when `agy` has no sign-in, for example after `agy logout`. When the preset no longer selects an account, the agent deletes the files that it wrote. A sign-in that you make yourself in a codespace without an account in the preset stays.

- The refresh token gives access to the Google account with the scope `cloud-platform` until you revoke it. Every process in the codespace, and the model, can read it. Use a Google account that you can give to the codespaces, and sign in only for Loom, so that the sign-in on your own computer stays apart.
- To revoke the credential, remove the access of Antigravity in the security settings of the Google account. This also signs out `agy` on your other computers. Then sign in again and replace the credential on the **Models** page.
- The [terms of Antigravity](https://antigravity.google/terms) allow calling the unmodified `agy` from another tool, also in headless mode. They do not allow the use of its OAuth tokens outside `agy`, or the sharing of one account among several people. Loom only stores and copies the file, and only `agy` uses the tokens. Give an account only to the codespaces of its owner.

### Git in a codespace

An environment has at most one Git credential for each Git provider. For each repository, the codespace uses the Git credential of the environment for the provider of the repository, if its scope matches the repository. A repository whose URL matches no provider, or that is out of the scope of the credential, gets no token: the codespace can only read it if it is public. See [Environment access](#environment-access).

The codespace configures Git for each provider of its Git credentials:

- The Git credential helper asks the oracle for the token of each repository when Git needs it. Git does not keep the token.
- `gh` signs in to each provider with the credential of the environment for this provider. The codespace writes the tokens to the configuration file of `gh`.
- The Git name and email come from the provider. If the provider has no name, the codespace uses the login of the credential. If the provider is github.com and has no email, the codespace uses the noreply address of the login. For other providers, set the email on the provider. When the codespace has no email for a provider, the oracle shows a warning when you save the environment. Git uses the name and the email of the provider of the remote URL of each repository.

When a provider, a credential, or the Git credentials of an environment change, the oracle sends `git_changed` to the codespaces. They read the new setup.

### Agent configuration in a codespace

The agent of a codespace writes its preset and the secrets of its environment to these files:

- `agent.yaml` goes to `~/.config/loom/agent.yaml`, and `AGENTS.md` goes to `~/.config/loom/AGENTS.md`.
- The skills go to `~/.config/loom/skills/`.
- The secrets go to `~/.local/share/loom/secrets.env`, with mode 0600. The agent reads this file as its environment file. The model sees only the variable names.
- The secret files go to their paths, with mode 0600. The agent hides their secret values from the model. See [Secret files](environment.md#secret-files).

The agent also finds the repositories in `/workspaces` when it starts. A session reads `AGENTS.md`, `.loom/skills/`, and `.agents/skills/` of each repository in its [working directory](sessions.md#working-directory), and the `AGENTS.md` files of the directories between `/workspaces` and its working directory.

The oracle keeps the notes of each directory of an environment, with a revision number. A new codespace gets the notes of its environment. While the codespace runs, the agent does not send each change of its notes to the oracle. The agent sends its notes at these times:

- When you archive a session and the notes of its directory changed, by you or by a session. If the archived session changed the notes, one model call with the model of the session cleans them up first.
- Before the codespace stops or closes. The oracle waits up to 3 minutes for the agent before it stops the instance.

The agent sends its notes with the revision that its notes started from. If a different codespace or a device changed the notes of the directory after that revision, the oracle refuses the notes. Then the agent gets the latest notes, merges them into its notes with one model call, and sends them again. After 3 refusals, the oracle keeps its notes. When a codespace resumes, the agent gets the latest notes of the directory if its own notes did not change. The agent also sends a summary of each session: the title, the state, and the model.

## Environment defaults

An environment can have a default preset, a default number of CPUs, and a default memory limit. Set them in the environment form of the desktop client.

- When a `create_codespace` request has no `preset`, the codespace gets the default preset of the environment. If the environment has no default preset, `create_codespace` refuses the request.
- When a request has no `cpus` or `memory_mib`, the codespace gets the default of the environment. If the environment has no default, the oracle uses 2 CPUs and 4096 MiB.
- The new codespace dialogs start with the defaults of the environment. For a value that the environment does not set, they use the value of the last codespace of the environment. Each new codespace must select a preset.

When you save an environment, the oracle checks that the preset exists and that the limits fit the host. You cannot delete a preset while an environment uses it as its default.

## Environment access

The access of an environment gives its codespaces Git credentials and secrets of the oracle. All codespaces of the environment use the same access, with each preset. Set the access in the **Access** section of the environment form of the desktop client.

- **Git credentials** is a list of Git credential names, at most one for each Git provider. See [Git in a codespace](#git-in-a-codespace).
- **Secret variables** gives the secret of each environment variable. Two variables can use the same secret.
- **Secret files** gives the secret of each file, for example the configuration file of a CLI. See [Secret files](environment.md#secret-files).

All names must exist when you save the environment. When you save an environment, the oracle shows a warning for a Git provider that has no email. The oracle refuses to delete a Git credential or a secret while an environment uses it.

When the access of an environment changes, the running codespaces of the environment read the new access.

## Environment volumes

A volume keeps data after a codespace closes. Each volume belongs to one host, and its name is unique on that host. Define volumes in the details of each host on the **Hosts** page of the oracle settings in the desktop client, and mount them in environments on the **Environments** page.

Each mount specifies a volume, an absolute mount path, and whether the mount is read-only.
An environment can mount only volumes of its host. If an environment moves to a different host, the oracle refuses the change when the new host does not have all mounted volumes.
Mount paths cannot overlap each other, `/workspaces/worktrees`, the agent data directories, or system directories. A mount path can be in `/workspaces`, but it cannot be `/workspaces`.
Host directory volumes must use paths permitted by their host. The oracle checks the path against the rules of the host when you create the volume. See [host setup](host.md#host-directories).
The oracle checks volume support and directory paths when it saves an environment with a connected host. It checks again before it starts each codespace.

Updating an environment replaces its mount list for new codespaces only.
Before you delete a volume, remove its mounts from all environments and close the codespaces that still use it.
If a custom volume has already been created on the host, the oracle must reach that host to delete it.

## Upgrade from workspaces

An oracle of an earlier version had workspaces. Each codespace belonged to a workspace, and the codespace cloned the repositories of its workspace. When the oracle starts with this version, it changes each workspace to an environment with the same name:

- The environment gets the host, the volumes, the access, and the defaults of the workspace, and the image of the environment that the workspace used. A workspace without an environment gets the image of the default environment.
- When the workspace had two or more Git credentials for one Git provider, the environment keeps the first.
- The codespaces of the workspace belong to the environment. The name of each codespace comes from its branch, for example `loom/k3x9` becomes `k3x9`.
- The notes of the workspace belong to the directory of its repository, for example `/workspaces/server`. When the workspace had two or more repositories, the notes belong to `/workspaces`.
- The oracle removes the repositories and the branches. Existing codespaces keep their clones. New codespaces do not clone: add the clones to the startup script of the environment.
- When the oracle has one host, each environment that no workspace used becomes an environment on this host.
- No environment is the default environment after the upgrade.

## Control service

The control service is an agent with the instance name `oracle` on the relay of the oracle. Clients connect to it as they connect to an agent: through the relay, with the Noise handshake, and with Cloudflare Access if it is set. A pairing link to the oracle has the instance name `oracle`.

Each paired peer has a role: `device`, `host`, or `codespace`. Each role has its own commands. All roles can call `oracle_info`.

- A device pairs with a link from `loom-oracle pair` or `create_device_pairing`.
- A host pairs with a link from `loom-oracle pair --host` or `create_host_pairing`. If a host with the same label pairs again, it gets the new key and keeps its environments.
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
| `set_environment` | `name`, `environment` | `environment`, `warnings` |
| `delete_environment` | `name` | |
| `rename_environment` | `name`, `new_name` | `environment` |
| `copy_environment` | `from`, `name`, optional `notes` | `environment`, `warnings` |
| `set_default_environment` | optional `name` | `environments` |
| `prebuild_environment` | `name` | `hash`, `built` |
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
| `set_model_api_key` | `account`, `provider`, `api_key`. For `antigravity`, `api_key` is the sign-in file of `agy`. | `account` |
| `delete_model_account` | `name` | |
| `list_models` | `preset` | `models`, `default_model`, `errors` |
| `list_secrets` | | `secrets` |
| `set_secret` | `name`, `value` | `secret` |
| `delete_secret` | `name` | |
| `list_notes` | `environment` | `notes`, each with `environment`, `directory`, `text`, and `updated_at` |
| `get_notes`, `set_notes` | `environment`, `directory`, and `text` to set | `environment`, `directory`, `text`, `updated_at` |
| `list_sessions` | optional `codespace` | `sessions` |
| `list_volumes` | | `volumes` |
| `list_usage` | optional `since` (Unix time) and `offset_secs` (the time zone of the days, in seconds east of UTC) | `days`: the usage of each model on each day, with `day` (the Unix time of its start), `provider`, `model`, `requests`, `failed`, `cancelled`, `input`, `output`, `cache_read`, `cache_write`, `duration_ms`, `first_chunk_ms`, and optional `cost_micros` (millionths of a USD) |
| `create_volume` | `host`, `name`, `kind` (`incus` or `directory`), optional `size_mib` or `path` | `volume` |
| `delete_volume` | `host`, `name` | |
| `list_codespaces` | | `codespaces` |
| `create_codespace` | `environment`, `name`, optional `preset`, `cpus`, `memory_mib`, `client_version`, `first_message` (`text` and optional `model`) | `codespace`, `warnings` |
| `rename_codespace` | `id`, `name` | `codespace` |
| `close_codespace` | `id` | `codespace` |

### Environments

An environment has these fields:

| Field | Meaning |
| --- | --- |
| `host` | The host of the codespaces of the environment. Each environment has exactly one host. |
| `image` | The image of the codespaces: optional `base_image`, `setup_script`, `variables`, and `features`. |
| `volumes` | The mounts. Each mount has `volume`, `path`, and optional `read_only`. The volumes must be on the host of the environment. |
| `defaults` | Optional `preset`, `cpus`, and `memory_mib` of a new codespace. |
| `access` | Optional `git_credentials` (a list of credential names, at most one for each Git provider), `secrets` (variable to secret name), and `secret_files` (path to secret name). |
| `startup_script` | Optional. The agent runs this script once, when the codespace is created. See [Startup script](host.md#startup-script). |

`set_environment` makes an environment or replaces all of its fields. The oracle checks that the host can reach the Git providers of the credentials and that the volumes are on the host. `warnings` tells about a Git provider without a Git email. The oracle refuses to change the host while the environment has open codespaces. To move an environment to a different host, close its codespaces, and select volumes on the new host.

The environment of a host has `ca_certificates` and `docker.registry_mirrors`. Both are optional. The host adds them to the image of each environment.

One environment can be the default environment. Its `default` is `true` in `list_environments`. The clients select it first in their dialogs for a new codespace. `set_default_environment` with a `name` makes that environment the default environment. Without a `name`, it clears the default environment. `prebuild_environment` builds the image of the environment on its host.

`delete_environment` deletes the environment, its closed codespaces, and its notes. The oracle refuses it while the environment has open codespaces.

`rename_environment` gives an environment a new name. The environment keeps its fields, its codespaces, its notes, its archives, and its place as the default environment. The oracle sends `environment_removed` with the old name, `environment_changed` with the new name, and `codespace_changed` and `session_changed` for the codespaces and sessions of the environment. Open codespaces get `config_changed` with the old name, and read the new name from their bundle. The open codespaces of an earlier agent version keep the old name until they restart.

`copy_environment` makes the environment `name` with the fields of the environment `from`: the host, the image, the volumes, the access, the defaults, and the startup script. With `notes: true`, it also copies the notes of `from`. The copy gets no codespaces, and it is not the default environment. `warnings` tells about a Git provider without a Git email.

A named feature has `setup_script` and `variables`, both optional. `features` of an image is a list of feature names, in the sequence of installation. Each feature must exist, and an image can have each feature one time and up to 32 features. The oracle refuses to delete a feature while an environment uses it. Before the oracle sends an image to a host, it puts the setup scripts of the features and of the image into one setup script, and merges the variables. See [Features](host.md#features).

Each volume has `host`, `name`, `kind`, `created_on_host`, and optional `size_mib` or `path`.

### Codespaces

A codespace is a launched environment on the host of the environment. `create_codespace` needs the name of the environment and a `name` for the codespace: 1 to 40 lowercase letters, digits, and `-`, that start with a letter. The open codespaces of one environment have different names. The clients show a codespace as `<environment> / <name>`.

`rename_codespace` gives an open codespace a new name. The rules for the name are the same as in `create_codespace`. The codespace keeps its ID, its container, its state, and its sessions, and it does not restart. The oracle sends `codespace_changed`. The oracle refuses the new name if the codespace is closing or closed, or if a different open codespace of the environment has this name.

The codespace does not clone repositories. Clone them in the startup script of the environment, or in a session. The working directory of a codespace is `/workspaces`.

### Notes

The notes belong to a directory in `/workspaces` of an environment, for example `/workspaces/server`. All codespaces of the environment share them. A session uses the notes of its working directory.

Commands of hosts:

| Command | Fields | Use |
| --- | --- | --- |
| `host_report` | `report`: version, driver, CPUs, memory, and optional storage driver, Incus version, architecture, maximum number of codespaces, and `checks` | The host sends it after each connection. The checks are the results of `loom-host check` without the Docker test. |
| `host_instances` | `instances`: codespace, instance, oracle, running | The oracle deletes the instances that have no open codespace. It marks a codespace `lost` when its instance is missing. |
| `instance_progress` | `codespace`, `step` | A step of `create_instance`, for example the image build. |

Calls to hosts:

- `create_instance` sends the codespace, instance name, limits, environment, bootstrap file, agent version, and optional `volumes`. Each mount has `name`, `kind`, `path`, `read_only`, and optional `size_mib` or `source`.
- `delete_instance` and `list_instances` operate on instances.
- `check_environment` sends `providers` and `directories`. The reply has a result for each item and `volumes: true` if the host supports volume calls.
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
| `codespace_bundle` | | The name and the environment of the codespace, the keys and the push tokens of the devices, the relay URL, the preset, the Git setup of each provider, the agent configuration with the secret values, the notes of each directory with their revisions, and the startup script. |
| `codespace_agent` | `address`: `host_id`, `host_key`, `instance`, `version`, `notes_sync` | The relay of the oracle accepts this agent. The `agent` of the codespace shows the `version` of the agent. With `notes_sync`, the oracle sends `codespace_notes_wanted` before the codespace stops or closes. |
| `codespace_progress` | `step` | |
| `codespace_ready` | | |
| `codespace_failed` | `error` | |
| `git_credential` | `url` | `token` with `username`, `password`, and `expires_at`, or no token |
| `model_credentials` | | `sections` (the credential of each provider, without refresh tokens except the sign-in file of `antigravity`), `accounts`, `valid_secs`, `errors` |
| `codespace_notes` | `directory`, `text`, optional `base` | `saved` and `revision`. With `base`, the oracle refuses the notes if their revision is not `base`. |
| `codespace_latest_notes` | `directory` | `text` and `revision` of the notes of the directory |
| `codespace_notes_done` | | The oracle stops waiting for the notes of the codespace. |
| `session_summaries` | `sessions`, `removed`, `full` | With `full`, the oracle removes the sessions that are not in the list. |
| `report_usage` | `records`: up to 500 records, each with `run`, `hour` (the Unix time of its start), `provider`, `model`, and the values of `list_usage` | A record has the totals of its hour so far. The oracle keeps the highest values for the same codespace, `run`, `hour`, `provider`, and `model`, so an agent can send a record again. |
| `take_first_message` | | `message`, or no message. The oracle gives the first message only once. |
| `list_archived_sessions` | | `sessions`: the sessions of the archives of the closed codespaces of the same environment that have a conversation and were not resumed, newest first. Each has `codespace`, `name`, `id`, `title`, `model`, `created_at`, and `updated_at`. |
| `get_archived_session` | `codespace`, `session`, optional `offset` | `session`, `state` (a part of at most 1 MiB of the session state from `offset`, in base64), `size` (the size of the whole state), and `tasks` |
| `archive_events` | `codespace`, `session`, optional `after` | `events` (in base64), `last`, `more` |
| `mark_session_resumed` | `codespace`, `session` | |

A codespace has one of these states: `provisioning`, `starting`, `ready`, `closing`, `closed`, `failed`, and `lost`.

The events are `device_changed`, `device_removed`, `pairing_changed`, `pairing_removed`, `host_changed`, `host_removed`, `environment_changed`, `environment_removed`, `codespace_changed`, `codespace_progress`, `codespace_removed`, `git_provider_changed`, `git_provider_removed`, `git_credential_changed`, `git_credential_removed`, `preset_changed`, and `preset_removed`. A closed codespace is removed with its environment or its host. If a client reads the events too slowly, the oracle sends `events_lost`. Then the client reads the lists again.

Volume changes send `volume_changed` and `volume_removed` (with `host` and `name`) to devices.

Other events for devices are: `model_account_changed`, `model_account_removed`, `model_login_finished`, `secret_changed`, `secret_removed`, `notes_changed` (with `environment` and `directory`), `session_changed`, `session_removed`, and `config_changed`. A device sign-in with a device code ends with `model_login_finished`.

The error codes are `bad_request`, `unknown_command`, `not_found`, `forbidden`, `conflict`, `unavailable`, and `internal`.

The oracle writes each change to the `audit` table of the store, with the peer that made it.
