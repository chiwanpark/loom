use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyWindowHandle, AppContext, Entity, HeadlessAppContext, Keystroke, px, size};
use gpui_component::Root;
use loom_config::{ClientConfig, Dirs, HostEntry, Theme};

use super::Workspace;
use crate::connection::Env;
use crate::state::AgentConnection;
use crate::test_agent::TestAgent;

struct Shot {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    connection: Entity<AgentConnection>,
    _agent: TestAgent,
}

impl Shot {
    fn open(agent: TestAgent, theme: Theme) -> Self {
        let text_system = Arc::new(gpui_wgpu::CosmicTextSystem::new("Noto Sans"));
        let mut cx = HeadlessAppContext::with_platform(
            text_system,
            Arc::new(crate::assets::AppAssets),
            gpui_platform::current_headless_renderer,
        );
        cx.allow_parking();
        let mut config = ClientConfig::default();
        config.appearance.theme = theme;
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::themes::load(None, cx);
            crate::app::apply_appearance(&config, cx);
            crate::ui::bind_keys(&config.keymap, cx);
        });
        let (client, notifications) = agent.client("screenshots");
        let backend = agent.backend.clone();
        let connection = cx.new(|cx| {
            AgentConnection::new(
                HostEntry::Oracle {
                    name: "local".into(),
                    url: "ws://127.0.0.1:1".into(),
                    host_id: "0".repeat(64),
                    host_key: "A".repeat(43),
                    cloudflare_access: None,
                },
                client,
                notifications,
                backend.clone(),
                cx,
            )
        });
        let root = agent.dir.path().to_path_buf();
        let env = Env {
            dirs: Dirs {
                home: root.clone(),
                config_home: root.join("gui-config"),
                data_home: root.join("gui-data"),
                state_home: root.join("gui-state"),
                runtime_dir: None,
            },
            codespaces: Default::default(),
        };
        let slot = Rc::new(RefCell::new(None));
        let window = cx
            .open_window(size(px(1280.), px(820.)), {
                let slot = slot.clone();
                move |window, cx| {
                    let workspace = cx.new(|cx| {
                        Workspace::new(backend, env, config, root.join("client.yaml"), window, cx)
                    });
                    *slot.borrow_mut() = Some(workspace.clone());
                    cx.new(|cx| Root::new(workspace, window, cx))
                }
            })
            .unwrap()
            .into();
        let workspace: Entity<Workspace> = slot.borrow_mut().take().unwrap();
        let mut shot = Self {
            cx,
            window,
            workspace,
            connection,
            _agent: agent,
        };
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| {
            ws.connections.push(conn.clone());
            ws.watch_connection(&conn, window, cx);
            ws.active_connection = Some(conn);
        });
        shot.settle();
        shot
    }

    fn in_workspace(
        &mut self,
        f: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>),
    ) {
        let workspace = self.workspace.clone();
        self.cx
            .update_window(self.window, move |_, window, cx| {
                workspace.update(cx, |ws, cx| f(ws, window, cx))
            })
            .unwrap();
    }

    fn settle(&mut self) {
        for _ in 0..40 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(25));
        }
        self.cx.run_until_parked();
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            let source = ch.to_string();
            let keystroke =
                Keystroke::parse_with_os(&source, gpui::OperatingSystem::Linux).unwrap();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .unwrap();
        }
        self.settle();
    }

    fn save(&mut self, name: &str) -> PathBuf {
        self.settle();
        self.cx.advance_clock(Duration::from_secs(1));
        self.settle();
        self.cx
            .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let image = self.cx.capture_screenshot(self.window).unwrap();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.png"));
        image.save(&path).unwrap();
        path
    }
}

fn agent_with_directories() -> TestAgent {
    let agent = TestAgent::start();
    for dir in [
        "loom/android",
        "loom/crates",
        "loom/doc",
        "loom/scripts",
        "website",
    ] {
        std::fs::create_dir_all(agent.workspace.join(dir)).unwrap();
    }
    agent
}

#[test]
#[ignore = "renders with the GPU; run with --ignored to write target/screenshots"]
fn new_session_dialog() {
    for (theme, mode) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        let mut shot = Shot::open(agent_with_directories(), theme);
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| ws.ask_new_session(conn, window, cx));
        shot.settle();
        shot.type_text("Fix the login form");
        shot.cx
            .update_window(shot.window, |_, window, cx| window.focus_next(cx))
            .unwrap();
        shot.settle();
        shot.type_text("fix-login");
        let path = shot.save(&format!("new-session-{mode}"));
        println!("{}", path.display());
    }
}

const README: &str = "# Loom\n\n\
Loom runs coding agents in **codespaces** and lets you follow them from the \
[desktop client](doc/desktop.md) and the Android app.\n\n\
![logo](assets/logo.png)\n\n\
## Build\n\n\
1. Install Rust.\n\
2. Run the tests:\n\n\
```bash\ncargo test -p loom-gui\n```\n\n\
| Crate | What it does |\n| --- | --- |\n| `loom-gui` | The desktop client |\n\
| `loom-agent` | The agent |\n\n\
> Notes are shared by all sessions.\n\n\
- [x] Rendered Markdown\n- [ ] Something else\n";

#[test]
#[ignore = "renders with the GPU; run with --ignored to write target/screenshots"]
fn markdown_file() {
    for (theme, mode) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        let agent = TestAgent::start();
        agent.write("README.md", README);
        agent.write(
            "assets/logo.png",
            include_bytes!("../../../../../assets/logo-64.png").as_slice(),
        );
        let mut shot = Shot::open(agent, theme);
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| ws.new_session(conn, window, cx));
        shot.settle();
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| ws.open_file(conn, "README.md".into(), window, cx));
        let path = shot.save(&format!("markdown-{mode}"));
        println!("{}", path.display());
    }
}
