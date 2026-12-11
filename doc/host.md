# Hosts and codespaces

A host runs the codespaces of the oracle. The daemon `loom-host` connects out to the oracle and starts, stops, and deletes the codespaces of the host.

An environment has one host, an image, a startup script, persistent volumes, access, and defaults. A codespace is a launched environment: an Incus container on the host of the environment. In the container, the agent sets up Git with the Git credentials of the environment, runs the startup script of the environment, and registers with the relay of the oracle. Clients connect to the agent through this relay, or over SSH.

Prebuilt binaries of `loom-host` and `loom-agent` are on the [releases page](https://github.com/chiwanpark/loom/releases). Or build them from source:

```sh
cargo build --release --bin loom-host --bin loom-agent
```

## Drivers

| Driver | Use |
| --- | --- |
| `incus` | The default. Each codespace is a container in an Incus project. `loom-host` uses the local Incus socket, or the HTTPS API with a client certificate. |
| `process` | Starts each codespace agent as a local process of the user of `loom-host`. There is no container and no limit. Use it for tests and for the development of Loom. |

The `incus` driver needs Incus 6.0 or later. The tests used Incus 6.0.4 with the `dir` pool and Incus 7.6 on IncusOS with ZFS.
Custom volumes also need the `storage_initial_owner` Incus API extension (Incus 6.0.3 or later in the 6.0 series).

## Set up a Linux host

On a Linux host, `loom-host` runs as a systemd service and uses the local Incus socket.

1. Install Incus and initialize it, for example with `sudo incus admin init --minimal`. Incus must have a storage pool and a bridge network.
2. Make the user and install the binaries:

   ```sh
   sudo useradd --system --home-dir /var/lib/loom-host --create-home --shell /usr/sbin/nologin loom-host
   sudo usermod -aG incus-admin loom-host
   sudo install -m755 loom-host loom-agent /usr/local/bin/
   sudo loom-host --config /etc/loom/host.yaml config init
   ```

3. In `/etc/loom/host.yaml`, set `data_dir: /var/lib/loom-host`, `incus.pool`, `incus.network`, and `agent.path: /usr/local/bin/loom-agent`.
4. Make the Incus project. `loom-host setup` makes the restricted project `incus.project` if it does not exist:

   ```sh
   sudo -u loom-host loom-host --config /etc/loom/host.yaml setup
   ```

5. In the desktop client, click **Add host…** on the **Hosts** page of the oracle settings to get a one-time link. Then join the oracle and check the host:

   ```sh
   sudo -u loom-host loom-host --config /etc/loom/host.yaml join '<link>' --name <name>
   sudo -u loom-host loom-host --config /etc/loom/host.yaml check --docker
   ```

6. Start the service:

   ```sh
   sudo install -m644 contrib/systemd/loom-host.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now loom-host.service
   ```

The **Hosts** page of the oracle settings then shows the host as `connected`.

The members of `incus-admin` have full control of Incus. If you do not want this, use a restricted client certificate as in the next section, with the HTTPS address of the local Incus.

## Set up a host with IncusOS or a remote Incus

`loom-host` can run on a different machine and use the HTTPS API of Incus with a restricted client certificate. This is the setup for IncusOS.

1. On the machine of `loom-host`, set `driver: incus` and `incus.url`, for example `https://incus.example.com:8443`, in `host.yaml`. Also set `incus.project`, `incus.pool`, `incus.network`, and the `rules`.
2. Run `loom-host setup`. With `incus.url`, it does not change Incus. It shows the commands for the Incus administrator: the project with all its keys, the lines for `/etc/subuid` and `/etc/subgid` if you mount host directories, and a trust token for this project only. Run these commands on a machine that controls Incus.
3. Run `loom-host trust '<token>'`. It does these steps:
   - It connects to the URL, and compares the server certificate with the fingerprint in the token.
   - It makes a client key and certificate in `incus/` in the data directory.
   - It keeps the server certificate there, and then accepts only this certificate.
   - It adds the client certificate to Incus with the token.
4. Join the oracle, check the host, and start `loom-host serve`, as for a Linux host.

`--no-pin` uses the CA certificates of the system, and does not keep the server certificate. `incus.client_certificate`, `incus.client_key`, and `incus.server_certificate` select different files.

### Run `loom-host` in a container on IncusOS

`loom-host` can run in a system container from the Incus image of the release, with SSH for the desktop clients. The oracle can run in a container too. See [Incus deployment](incus.md).

## `host.yaml`

| Key | Meaning |
| --- | --- |
| `driver` | `incus` or `process`. The default is `incus`. |
| `data_dir` | The directory of the key, the address of the oracle, the Incus certificates, and the agent binaries. The default is `~/.local/share/loom/host`. |
| `incus.socket` | The Incus socket. The default is `/var/lib/incus/unix.socket` or `/run/incus/unix.socket`. |
| `incus.url` | The HTTPS API of Incus. If it is set, `loom-host` does not use the socket. |
| `incus.client_certificate`, `incus.client_key`, `incus.server_certificate` | The certificates for `incus.url`. The defaults are in `incus/` in the data directory. |
| `incus.project` | The Incus project of the codespaces. The default is `loom`. |
| `incus.pool` | The storage pool. The default is `default`. |
| `incus.network` | The bridge network. The default is `incusbr0`. |
| `process.root` | The directory of the codespaces of the `process` driver. The default is `codespaces` in `data_dir`. |
| `agent.path` | The `loom-agent` binary for the codespaces. If it is not set, the host downloads the release of the version of each client and keeps it in `agents/` in the data directory. To update the agent of a codespace, the host uses this binary if it has the requested version, and otherwise downloads the release to `agents/`. |
| `rules.max_codespaces` | The maximum number of codespaces on this host. The oracle cannot change this rule. |
| `rules.directories` | The allowed absolute paths for host directory volumes. Each path allows that directory and its descendants. |
| `rules.host_user` | The non-root host `uid` and `gid` that Incus maps to `dev` (1000:1000). |
| `rules.network.isolate` | If `true`, codespaces cannot reach each other and cannot use other MAC or IP addresses. The default is `true`. See [Network rules](#network-rules). |
| `rules.network.acls` | The names of Incus network ACLs for the network interface of each codespace. The default is no ACL. |
| `rules.network.default_egress` | The action for outgoing traffic that no ACL rule matches: `allow`, `reject`, or `drop`. The default is `allow`. It needs `rules.network.acls`. |
| `rules.network.default_ingress` | The action for incoming traffic that no ACL rule matches. The default is `allow`. It needs `rules.network.acls`. |
| `report_interval` | How often the host sends its instances to the oracle. The default is `60s`. |
| `logging.level` | The log level. |

`loom-host config check` validates the file, and `loom-host config schema` shows its JSON Schema. `--config` or `LOOM_HOST_CONFIG` selects a different file.

For development builds, set `agent.path` to a local `loom-agent` binary.

## The codespace image

The `incus` driver builds an image for each combination of the image of an environment and the network settings of the host. It builds a new image when the image or the host settings change, and keeps the images that the environments of the host still use.

1. It starts a container from the base image. The default is `images:debian/13`. The base image can be `images:<alias>`, `ubuntu:<alias>`, or the alias of a local image. It must be Debian or Ubuntu.
2. It puts the environment variables into `/etc/loom/environment`, the CA certificates into `/usr/local/share/ca-certificates/`, and the registry mirrors into `/etc/docker/daemon.json`.
3. It runs the base script as root. The script installs Git, the GitHub CLI, curl, sudo, and Docker CE. It makes the user `dev` (UID 1000) with sudo and the `docker` group, and the directory `/workspaces`.
4. It runs the setup script of the environment as root, if there is one. The setup scripts of the features of the environment are part of this script. See [Features](#features).
5. It stops the container and publishes it as `loom-image-<hash>`, with zstd compression if Incus can use it. The description of the image has the name of the environment and the base image, for example `Loom image of the environment rust from images:debian/13`.

The hash comes from the content of the image and the host settings, not from the name of the environment. Environments with the same image use one image, and its description has the name of the environment that built it. Renaming an environment does not build a new image.

Define environments and their images on the **Environments** page of the oracle settings in the desktop client. You can prebuild the image of an environment on its host with **Prebuild** before launching a codespace. Otherwise, the first codespace after a change waits for the build. On a test host with the `dir` pool, the first codespace took 50 seconds with the build. On the test hosts, a codespace from an existing image took 4 to 6 seconds.

`loom-host check --docker` starts a test container from the newest image, and runs `docker run hello-world` in it.

When `loom-host serve` connects, it sends the results of `loom-host check` without the Docker test to the oracle. The oracle can run the check again, with or without the Docker test. The desktop client shows the results on the **Hosts** page.

Each result has a short summary and notes. `loom-host check` shows the summary and then the notes on one line. The `codespaces` check counts only the containers of Loom codespaces of the oracle that the host joined. It does not count other containers on the host. It shows the number of Loom codespaces of other oracles in a note.

### Features

A feature is a setup script and environment variables that many environments can use, for example the installation of zsh, btop, Rust, Java, or Python. Define features on the **Environments** page of the oracle settings, below the environments. Then select the features of each environment in **Edit…** of the environment, one name on each line.

When the oracle sends an environment to a host, it makes one setup script from the features and the environment:

1. The setup script of each feature runs as root, in the sequence of the environment, with `bash`. Each script runs in its own process, so a `cd` or a variable of one script does not go to the next script.
2. The setup script of the environment runs last.
3. If a script fails, the build stops. The error shows the name of the feature that failed and its exit code.

The variables of the features and of the environment go into `/etc/loom/environment`. If two features set the same variable, the later feature wins. The variables of the environment replace the variables of the features.

A change to a feature changes the image of each environment that uses it. The next build or **Prebuild…** makes the new image. An environment without features keeps the same image as before.

For example, a feature `rust` can have this setup script:

```bash
set -euo pipefail
apt-get update
apt-get install -y build-essential pkg-config libssl-dev
curl -fsSL https://sh.rustup.rs | sudo -u dev -H sh -s -- -y --profile minimal
```

And a feature `zsh` can have this setup script:

```bash
set -euo pipefail
apt-get update
apt-get install -y zsh
chsh -s /usr/bin/zsh dev
```

## Codespace containers

Each codespace is the container `loom-<codespace>`:

- It has the limits of the codespace (`limits.cpu`, `limits.memory`) and `security.nesting=true` for Docker.
- It has no profiles. Its root disk is on `incus.pool`, and its network interface is on `incus.network`.
- Its network interface has the network rules of the host. See [Network rules](#network-rules).
- The keys `user.loom.oracle` and `user.loom.codespace` name its oracle and its codespace. `loom-host` changes only the containers with the key of its oracle.
- Before the start, `loom-host` puts in the `loom-agent` binary, the systemd unit of the agent, and the bootstrap file.

## Network rules

Without rules, a container can reach all addresses that its host can reach. This includes the other codespaces on the bridge and the Incus API of the host. The network rules in `host.yaml` limit this. The oracle cannot change them.

`rules.network.isolate` is `true` by default. Then `loom-host` sets these options on the network interface of each container that it makes:

| Option | Effect |
| --- | --- |
| `security.port_isolation` | The container cannot reach the other containers with this option. Thus, codespaces cannot reach each other. Other instances on the bridge, such as the instance of `loom-host` on IncusOS, stay reachable. |
| `security.mac_filtering` | The container cannot send frames from a different MAC address. |
| `security.ipv4_filtering`, `security.ipv6_filtering` | The container cannot send packets from a different IP address. |

Docker in the container continues to work, because Docker uses the address of the container for its traffic. These options need a bridge network. For a different network type, set `isolate: false`.

Isolation does not stop the traffic to the host and to other networks. For that, use Incus network ACLs:

```yaml
rules:
  network:
    acls: [loom-codespaces]
```

`loom-host` adds the ACLs to the network interface of each container. `default_egress` and `default_ingress` set the action for traffic that no rule of the ACLs matches. The default is `allow`, so the ACLs list only the traffic to stop. Incus applies `drop` and `reject` rules before `allow` rules. To permit only some destinations, set `default_egress: reject` and add `allow` rules.

Make the ACLs with the `incus` CLI as an administrator. A restricted certificate cannot make them. With a shared bridge, the ACLs are in the `default` project. This example stops the traffic from codespaces to the Incus API of the host at `10.0.0.1`. The commands come from the Incus documentation and were not tested:

```sh
incus network acl create loom-codespaces
incus network acl rule add loom-codespaces egress action=reject protocol=tcp \
  destination=10.0.0.1/32 destination_port=8443
```

`loom-host check` reports the isolation and the ACLs. If an ACL does not exist, the check fails. The rules apply to the containers that `loom-host` makes after a change. The containers that run keep their rules.

## Persistent volumes

The first codespace that uses a custom volume on a host creates `loom-<volume>` in `incus.pool`.
The new volume belongs to `dev`, and it stays after all codespaces close.
Codespaces on the same host share the data, but Loom does not copy it to another host.
Use a dedicated Incus project with `features.storage.volumes=true`.
If you specify a size limit, `loom-host check` reports pool support and checks for project quota mount options on a local `dir` pool when it can read the backing filesystem.

### Host directories

You can mount an existing directory of the Incus host, for example an NFS mount. This works with the local Incus socket and with the HTTPS API.
List only directories that the host administrator intends to share. Use canonical paths. Keep the directories and their ancestors under administrator control.

```yaml
rules:
  directories: [/srv/codespace-data]
  host_user:
    uid: 12000
    gid: 12000
```

1. Set the UID and GID to those of a dedicated host user and group with access to the shared data.
2. As an administrator, make sure that `/etc/subuid` and `/etc/subgid` allow `root` to map these IDs. For this example, add `root:12000:1` to each file if its ranges do not already include the ID. Restart Incus after you change the ranges.
3. Run `loom-host setup` to apply the disk path and ID mapping rules to the Incus project. With `incus.url`, `loom-host setup` shows the commands for the Incus administrator. Then run `loom-host check`.

With the local socket, `loom-host` makes sure that each path is in `rules.directories`, is a directory, and has no link that leads out. With `incus.url`, `loom-host` cannot see the files of the Incus host, so it only compares the path with `rules.directories`. Incus then mounts only the paths in `restricted.devices.disk.paths` of the project, and maps only the IDs in `restricted.idmap.uid` and `restricted.idmap.gid`. A restricted certificate cannot change these keys.

The mapping applies to all new codespaces on the host. A read-only mount cannot be used to write to the directory.
The process driver uses symlinks and permits mount paths only below `/workspaces/`. It does not apply quotas, read-only marks, or UID/GID mappings.

See [Environment volumes](oracle.md#environment-volumes) for how to create, mount, and delete volumes.

## Make a codespace

Configure the oracle on the settings pages of the desktop client (see [Oracle settings](desktop.md#oracle-settings)):

1. Add a Git provider and a Git credential on **Git providers**.
2. Add a model account on **Models**.
3. Create a preset on **Presets** whose `agent.yaml` names the model account:

```yaml
llm:
  default_model: anthropic/claude-sonnet-4-5
  accounts:
    anthropic: work
```

4. Create an environment with its host on **Environments**. Under **Startup script**, clone your repositories, for example `git clone https://github.com/acme/server.git`. Under **Access**, select the Git credential. Under **Defaults**, select the preset.
5. Click **+** in the header of the Codespaces panel (or in the Android app), select the environment, and type a name for the codespace.

You can give a first message when you create the codespace: the agent starts a session with it when the codespace is ready, without a connected client.

Closing a codespace from its menu deletes the container of the codespace and revokes the keys of its agent. Before that, the close guard checks for unsaved work. See [Git in a codespace](#git-in-a-codespace).

## Stop and resume a codespace

Choose **Stop codespace…** in the codespace menu to stop the instance of a codespace. The disk of the instance and its volumes stay. The sessions, the terminals, and the processes in the codespace end. The oracle also stops a codespace after a time without activity. See [Codespace lifecycle](oracle.md#codespace-lifecycle).

Choose **Resume codespace…** (or click a stopped codespace) to start the instance again. The agent starts with its sessions and the files in `/workspaces`, and reports `ready` again. The oracle deletes a codespace that stays stopped for longer than its retention.

With the `incus` driver, `loom-host` first asks the container to stop. If the container does not stop in time, it forces the stop. With the `process` driver, `loom-host` stops the agent process.

## SSH connections

When a host has an SSH destination (set on the **Hosts** page of the oracle settings), a client can connect to the agent of a codespace through SSH instead of the relay of the oracle:

```sh
ssh <destination> loom-host stdio --codespace <id>
```

`loom-host stdio` finds the instance of the codespace and runs `loom-agent stdio --managed` in it. With the `incus` driver, it uses the exec API of Incus with WebSockets. The command needs the `host.yaml` and the join state of the `loom-host` service. Thus, the SSH user must be the user of the `loom-host` service, and `loom-host` must be on the `PATH` of this user.

The Incus image of `loom-host` has its own SSH server for this command. See [SSH connections](incus.md#ssh-connections) in the Incus deployment.

The desktop app tries SSH first when the host has an SSH destination. It uses `BatchMode=yes`, so SSH must not ask for a password. If SSH fails, the app uses the relay and does not try SSH again for 10 minutes.

## Git providers

The oracle asks each connected host which Git providers it reaches. The host sends a request to the API URL of each provider. Any HTTP answer counts as a reach.

For a provider with the route `hosts`, the oracle sends API calls through a host that reaches the provider, for example the search of repositories. The host sends each call to the API URL that the oracle gives. It sends only `GET`, `POST`, and `PATCH` requests to paths in the API.

See [the oracle document](oracle.md#git-providers) for providers, credentials, and presets.

## Codespace agents

In a codespace, `loom-agent serve --managed` runs the agent:

1. The bootstrap file `~/.config/loom/bootstrap.json` of the agent contains a one-time link for this codespace.
2. The agent makes its keys and pairs with the oracle. Then it deletes the bootstrap file. It keeps the address of the oracle in `managed.json` in its data directory, so it can start again without the link.
3. The agent sets up Git for the providers of the Git credentials of the environment, and writes the secrets and the secret files of the environment.
4. In a new codespace, the agent runs the startup script of the environment. See [Startup script](#startup-script).
5. The agent writes the agent configuration of its preset and gets the model credentials from the oracle. See [Agent configuration in a codespace](oracle.md#agent-configuration-in-a-codespace). If the configuration is not valid, the codespace fails.
6. The agent accepts the keys of the devices of the oracle. It also gets the push token of each device, so it can send notifications to the Android app through the relay of the oracle. When you pair or revoke a device, or a device sets a new push token, the agent gets the change.
7. The agent registers with the relay of the oracle and reports `ready`. If the codespace has a first message, the agent then starts a session with it.

`--bootstrap <path>` selects a different bootstrap file.

The root directory of the agent is `/workspaces`. You can clone more than one repository into it. The agent finds the repositories in `/workspaces` and in its subdirectories, two levels deep. It does not look in `/workspaces/worktrees`.

The Git setup of a codespace is in the data directory of the agent (`~/.local/share/loom/git`). The global Git configuration of the user includes the file `git/config`:

- For each provider with a credential in the environment, `loom-agent git-credential` is the only credential helper. It asks the agent through the socket `git/credential.sock`, and the agent asks the oracle.
- Each repository of a provider gets the Git name and email of the provider through `includeIf "hasconfig:remote.*.url:…"`.
- The agent writes the token for `gh` of each provider into `~/.config/gh/hosts.yml`. Thus `gh` is signed in to each provider of the environment. The agent keeps the hosts that it did not write.

When the oracle sends `git_changed`, the agent writes these files again.

## Startup script

An environment can have a startup script. The agent runs it with `bash` once, when the codespace is created, as the user `dev` in `/workspaces`. Git, the secrets, and the secret files are ready before it runs. Use it to clone repositories and to prepare them, for example:

```sh
git clone https://github.com/acme/server.git
git clone https://github.com/acme/web.git
(cd web && npm ci)
```

The setup script of the image runs before, as root, when the host builds the image. See [The codespace image](#the-codespace-image). The startup script gets the environment of the agent and the secret variables of the environment. It can run for up to 45 minutes. The agent does not run it again after a restart or a resume, also when it failed. A change of the startup script applies to new codespaces only.

If the script fails, the codespace does not fail, so that you can examine the problem in it. The progress of the codespace shows the failure as a warning. The output of the script is in `~/.local/share/loom/startup/startup.log` in the codespace.

Loom does not read `devcontainer.json`. The base image and the setup script of the environment set the environment.

## Git in a codespace

A client asks the agent of a codespace for these Git actions:

| Action | What the agent does |
| --- | --- |
| Status | Reports the branch, the base branch, the changed files, the commits after the base, and the commits that are not pushed, for each repository in `/workspaces`. The base is the default branch of `origin`. |
| Push | Pushes the branch of each repository that has commits that are not pushed, optionally committing uncommitted changes first. |
| Pull request | For each repository of a provider with commits after the base, pushes the branch and opens a pull request into the base. If the branch has an open pull request, the agent uses it. When it opens more than one, it adds links to the others to each body. |

The agent sends the API calls for pull requests to the provider with the token that the oracle selects for the repository. It does not use `gh`. A repository without a provider gets no pull request.

When `/workspaces` is not a repository, the **Changes** panel shows the changes of all repositories in it. The path of each file starts with the directory of its repository.

The close guard runs before a codespace closes. It asks the agent for the state of each repository. A repository has unsaved work when it has changed files or commits that are not pushed. For each repository with unsaved work, choose **Push** (with a commit message if there are uncommitted changes) or **Discard**. If a push fails or the agent does not answer, the codespace stays open unless you force the close.

## Codespace states

The oracle compares the instances that the host reports with its codespaces:

- It deletes an instance that has no open codespace.
- A codespace whose instance is missing for more than 60 seconds becomes `lost`. This also applies to a stopped codespace.
- A ready codespace whose instance stopped outside Loom becomes `stopped`.
- A stopped codespace whose instance runs again becomes `starting`. It becomes `ready` when its agent reports it.
- If the host was not connected when you closed a codespace, the oracle deletes the instance after the host connects again.
