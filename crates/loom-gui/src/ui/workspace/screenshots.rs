use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyWindowHandle, AppContext, Entity, HeadlessAppContext, Keystroke, px, size};
use gpui_component::Root;
use loom_config::{ClientConfig, Dirs, HostEntry, Theme};

use super::{RightTab, Workspace};
use crate::connection::Env;
use crate::state::{AgentConnection, SessionStart};
use crate::test_agent::TestAgent;
use crate::ui::diff::DiffKind;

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

#[test]
#[ignore = "renders with the GPU; run with --ignored to write target/screenshots"]
fn archive_dialog() {
    for (theme, mode) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        for (jobs, name) in [(0, "archive"), (2, "archive-jobs")] {
            let mut shot = Shot::open(TestAgent::start(), theme);
            let start = SessionStart {
                title: Some("Fix the login form".into()),
                ..SessionStart::default()
            };
            let conn = shot.connection.clone();
            shot.in_workspace(move |ws, window, cx| ws.start_session(conn, start, window, cx));
            shot.settle();
            let workspace = shot.workspace.clone();
            let session = shot.cx.update(|cx| {
                let group = workspace.read(cx).active_group().unwrap();
                group.session.clone().unwrap()
            });
            for _ in 0..jobs {
                shot._agent.start_job(&session, "sleep 30");
            }
            shot.settle();
            let conn = shot.connection.clone();
            shot.in_workspace(move |ws, window, cx| {
                ws.archive_session(conn, session, window, cx);
            });
            println!("{}", shot.save(&format!("{name}-{mode}")).display());
        }
    }
}

fn agent_with_worktree() -> TestAgent {
    let agent = TestAgent::start();
    let git = |directory: &str, args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(agent.workspace.join(directory))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    let source = |name: &str, lines: usize, step: Option<usize>| -> String {
        (1..=lines)
            .map(|line| match step {
                Some(step) if line % step == 0 => {
                    format!("    let {name}_{line} = session.load({line}).await?;\n")
                }
                _ => format!("    let {name}_{line} = load({line});\n"),
            })
            .collect()
    };
    agent.write("app/README.md", "# App\n\nA small web app.\n");
    agent.write("app/src/login.rs", source("user", 90, None));
    agent.write("app/src/menu.rs", source("item", 40, None));
    agent.write("app/src/server.rs", source("route", 60, None));
    git("app", &["init", "-q", "-b", "main"]);
    git("app", &["add", "-A"]);
    git("app", &["commit", "-q", "-m", "Start the app"]);
    git("app", &["worktree", "add", "-q", "../app-login"]);
    git("app-login", &["branch", "-q", "--set-upstream-to=main"]);
    agent.write("app/src/menu.rs", source("item", 40, Some(9)));
    agent.write("app-login/src/server.rs", source("route", 60, Some(20)));
    git("app-login", &["commit", "-q", "-am", "Load the routes"]);
    agent.write(
        "app-login/README.md",
        "# App\n\nA small web app with a login.\n",
    );
    agent.write("app-login/src/login.rs", source("user", 90, Some(6)));
    agent.write("app-login/src/menu.rs", source("item", 40, Some(15)));
    agent.write("app-login/src/token.rs", source("token", 12, None));
    agent
}

#[test]
#[ignore = "renders with the GPU; run with --ignored to write target/screenshots"]
fn merged_diff() {
    for (theme, mode) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        let agent = agent_with_worktree();
        let workspace = agent.workspace.clone();
        let mut shot = Shot::open(agent, theme);
        shot.in_workspace(|ws, _, _| {
            ws.show_right = true;
            ws.right_tab = RightTab::Changes;
        });
        for (directory, title, file) in [
            ("app", "Fix the menu", "src/menu.rs"),
            ("app-login", "Add a login form", "src/login.rs"),
        ] {
            let start = SessionStart {
                directory: Some(workspace.join(directory).display().to_string()),
                title: Some(title.into()),
                ..SessionStart::default()
            };
            let conn = shot.connection.clone();
            shot.in_workspace(move |ws, window, cx| ws.start_session(conn, start, window, cx));
            shot.settle();
            let conn = shot.connection.clone();
            shot.in_workspace(move |ws, window, cx| {
                let changes = conn.read(cx).git.changes.clone().unwrap();
                let change = changes.files.iter().find(|c| c.path == file).unwrap();
                ws.open_git_diff(conn, change.clone(), false, window, cx);
            });
            shot.settle();
        }
        println!("{}", shot.save(&format!("diff-file-{mode}")).display());
        let root = workspace.join("app-login");
        for (name, distance) in [("top", -10000.), ("sticky", 700.)] {
            let root = root.clone();
            shot.in_workspace(move |ws, _, cx| {
                let group = ws.active_group().unwrap();
                let (_, _, view) = group.find_diff(&root, cx).unwrap();
                view.update(cx, |view, cx| view.scroll_by(px(distance), cx));
            });
            println!("{}", shot.save(&format!("diff-{name}-{mode}")).display());
        }
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| {
            let changes = conn.read(cx).git.changes.clone().unwrap();
            let change = changes.committed.as_ref().unwrap().files[0].clone();
            ws.open_git_diff(conn, change, true, window, cx);
            assert!(ws.open_diff_path(DiffKind::Committed, cx).is_some());
        });
        println!("{}", shot.save(&format!("diff-committed-{mode}")).display());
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

const DIAGRAMS: &[(&str, &str)] = &[
    (
        "flowchart",
        "flowchart LR\n  subgraph Client\n    A[Desktop] & B[Android]\n  end\n  \
         A & B --> C{Paired?}\n  C -->|yes| D[(Oracle)]\n  C -->|아니요| E[페어링 링크]\n  \
         D --> F([Agent])\n",
    ),
    (
        "sequence",
        "sequenceDiagram\n  participant C as Client\n  participant O as Oracle\n  \
         C->>+O: Start a codespace\n  Note over C,O: The host starts a container\n  \
         loop until ready\n    O-->>C: Progress\n  end\n  O-->>-C: Ready\n",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Running: prompt\n  \
         Running --> Waiting: approval\n  Waiting --> Running\n  Running --> Idle\n  Idle --> [*]\n",
    ),
    (
        "class",
        "classDiagram\n  class Session {\n    +String title\n    +prompt(text) Turn\n  }\n  \
         class Turn\n  Session \"1\" *-- \"many\" Turn\n",
    ),
    (
        "pie",
        "pie title Crates\n  \"Agent\" : 45\n  \"Clients\" : 35\n  \"Oracle\" : 20\n",
    ),
    (
        "wide",
        "flowchart LR\n  A[Read the request] --> B[Look at the files] --> C[Write a plan] \
         --> D[Edit the code] --> E[Run the tests] --> F[Check the result] --> G[Report]\n",
    ),
    (
        "labels",
        "---\ntitle: The title\n---\nflowchart LR\n  A[\"One <b>bold</b><br/><i>line</i>\"] \
         --> B[\"`**md** text`\"]\n  click A \"https://example.com\"\n",
    ),
    ("broken", "flowchart LR\n  A[Start --> B\n"),
];

#[test]
#[ignore = "renders with the GPU; run with --ignored to write target/screenshots"]
fn mermaid_diagrams() {
    for (theme, mode) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        let agent = TestAgent::start();
        for (name, code) in DIAGRAMS {
            let text = format!("# {name}\n\nBefore.\n\n```mermaid\n{code}```\n\nAfter.\n");
            agent.write(&format!("{name}.md"), text);
        }
        let mut shot = Shot::open(agent, theme);
        let conn = shot.connection.clone();
        shot.in_workspace(move |ws, window, cx| ws.new_session(conn, window, cx));
        shot.settle();
        for (name, _) in DIAGRAMS {
            let conn = shot.connection.clone();
            let file = format!("{name}.md");
            shot.in_workspace(move |ws, window, cx| ws.open_file(conn, file, window, cx));
            println!("{}", shot.save(&format!("mermaid-{name}-{mode}")).display());
        }
    }
}
