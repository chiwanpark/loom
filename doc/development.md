# Development

## Crates

| Crate | Contents |
| --- | --- |
| `crates/loom-agent` | The agent `loom-agent` of a codespace and its commands. |
| `crates/loom-gui` | The desktop client `loom`, built with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui). |
| `crates/loom-relay` | The relay that the oracle runs. |
| `crates/loom-oracle` | The oracle `loom-oracle`: the relay, the control service, and the store. See [Oracle](oracle.md). |
| `loom-oracle-proto` | The JSON messages of the control service. |
| `crates/loom-host` | The host daemon `loom-host`. It starts and deletes the codespaces of the oracle. See [Hosts and codespaces](host.md). |
| `loom-incus` | A client for the REST API of Incus, over the local socket or HTTPS with a client certificate. The feature `fake` adds a fake Incus server for tests. |
| `loom-agent-core` | The agent core. |
| `loom-llm` | The model providers. |
| `loom-tools` | The tools. |
| `loom-proto` | The wire protocol. |
| `loom-transport` | The transports. |
| `loom-client` | The client library for agents and the oracle control service. |
| `loom-view-model` | The view model that the clients share. |
| `loom-mermaid` | The renderer of Mermaid diagrams that the clients share. |
| `loom-mobile` | The Rust core of the Android client and its Kotlin bindings. |
| `loom-config` | The configuration. |
| `loom-crypto` | The key management. |
| `loom-vt` | The terminal emulation. |
| `loom-telemetry` | The OpenTelemetry export. |

The Android app is in `android/`.

## Checks

```sh
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
cargo deny check
```

To build from source, see [Build from source](install.md#build-from-source). To build the Android app, see [Android app](android.md#build).

For the Android app, run the unit tests and render the previews of `android/app/src/screenshotTest` to images:

```sh
cd android
./gradlew :app:testDebugUnitTest :app:updateDebugScreenshotTestDefaultTestSuite
```

The images go to `android/app/src/screenshotTestDefaultDebug/reference`. Git ignores this directory.

The previews cannot call the Rust core. To draw Mermaid diagrams as the app does, run an ignored test with the directory of the Android system fonts, for example from a phone or from the `layoutlib-runtime` library in the Gradle cache. The images go to `target/screenshots`:

```sh
LOOM_ANDROID_FONTS=/path/to/fonts cargo test -p loom-mobile --lib diagram -- --ignored
```

For the desktop client, an ignored test renders the **New session** dialog, in the light and dark themes, to images with the GPU:

```sh
cargo test -p loom-gui --lib screenshots -- --ignored
```

The images go to `target/screenshots`. Without a GPU, install a software Vulkan driver, for example `mesa-vulkan-drivers` on Debian, and fonts, for example `fonts-noto-core`.

## Licenses of dependencies

The About dialogs of the clients show the licenses of the Rust crates that each client is built from. `crates/loom-gui/assets/licenses.json` has the crates of the desktop client, and `android/app/src/main/assets/licenses.json` has the crates of the Android app. When you change the dependencies, write these files again with [cargo-about](https://github.com/EmbarkStudios/cargo-about) 0.9:

```sh
cargo install --locked --features cli cargo-about
cargo fetch --locked
scripts/licenses/generate.py
```

`about.toml` sets the licenses that the script can use. When a crate has a choice of licenses, the script uses the first license of the list that the crate offers. CI fails when a file is not current. The Android app gets the licenses of its Android libraries from the AboutLibraries Gradle plugin when it is built.
