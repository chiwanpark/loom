use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{ActiveTheme, Disableable, Sizable, WindowExt, h_flex, v_flex};
use loom_client::oracle_proto::{
    DEFAULT_CPUS, DEFAULT_MEMORY_MIB, RemoteRepository, Repository, VolumeInput, VolumeKind,
    Workspace, WorkspaceDefaults, WorkspaceVolume, valid_name,
};
use loom_view_model::codespaces::{directory, format_memory, parse_memory};
use loom_view_model::settings::{
    age, defaults_label, mount_label, repository_label, suggest_name, volume_label,
};

use super::form::{self, Field};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button, subheader};
use crate::oracle::OracleLink;
use crate::ui::notify;

pub struct WorkspaceDraft {
    pub name: String,
    pub name_input: Option<Entity<InputState>>,
    pub host: String,
    pub repositories: Vec<Repository>,
    pub volumes: Vec<WorkspaceVolume>,
    pub preset: Option<String>,
    pub cpus: Entity<InputState>,
    pub memory: Entity<InputState>,
    pub original: Option<Workspace>,
    _subscriptions: Vec<Subscription>,
}

impl WorkspaceDraft {
    pub fn is_new(&self) -> bool {
        self.original.is_none()
    }

    pub(super) fn typed_name(&self, cx: &App) -> String {
        match &self.name_input {
            Some(input) => input.read(cx).value().trim().to_owned(),
            None => self.name.clone(),
        }
    }

    fn typed_defaults(&self, cx: &App) -> Result<WorkspaceDefaults, String> {
        let cpus = self.cpus.read(cx).value().trim().to_owned();
        let cpus = match cpus.as_str() {
            "" => None,
            text => Some(
                text.parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| format!("{text:?} is not a number of CPUs."))?,
            ),
        };
        let memory = self.memory.read(cx).value().trim().to_owned();
        let memory_mib = match memory.as_str() {
            "" => None,
            text => Some(parse_memory(text).ok_or_else(|| {
                format!("{text:?} is not an amount of memory, such as 4 GiB or 512 MiB.")
            })?),
        };
        Ok(WorkspaceDefaults {
            preset: self.preset.clone(),
            cpus,
            memory_mib,
        })
    }

    fn defaults_changed(&self, cx: &App) -> bool {
        let original = self
            .original
            .as_ref()
            .map(|w| w.defaults.clone())
            .unwrap_or_default();
        let cpus = original.cpus.map(|n| n.to_string()).unwrap_or_default();
        let memory = original.memory_mib.map(format_memory).unwrap_or_default();
        self.preset != original.preset
            || self.cpus.read(cx).value().trim() != cpus
            || self.memory.read(cx).value().trim() != memory
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        match &self.original {
            Some(w) => {
                w.host != self.host
                    || w.repositories != self.repositories
                    || w.volumes != self.volumes
                    || self.defaults_changed(cx)
            }
            None => {
                !self.repositories.is_empty()
                    || !self.volumes.is_empty()
                    || !self.typed_name(cx).is_empty()
                    || self.defaults_changed(cx)
            }
        }
    }
}

type AddRepository = Rc<dyn Fn(Repository, &mut Window, &mut App)>;

pub struct RepositorySearch {
    link: Entity<OracleLink>,
    providers: Vec<String>,
    provider: String,
    query: Entity<InputState>,
    results: Vec<RemoteRepository>,
    errors: Vec<String>,
    more: bool,
    searching: bool,
    searched: bool,
    add: AddRepository,
    _subscription: Subscription,
}

impl RepositorySearch {
    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().trim().to_owned();
        if query.starts_with("https://") || query.starts_with("git@") || query.starts_with("ssh://")
        {
            window.close_dialog(cx);
            let add = self.add.clone();
            add(
                Repository {
                    url: query,
                    provider: None,
                    directory: None,
                    base_branch: None,
                },
                window,
                cx,
            );
            return;
        }
        if self.provider.is_empty() {
            self.errors =
                vec!["Add a Git provider first, or give the URL of the repository.".to_owned()];
            cx.notify();
            return;
        }
        self.searching = true;
        cx.notify();
        let provider = self.provider.clone();
        let task = super::call(&self.link, cx, move |client| async move {
            client.search_repositories(&provider, &query).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = false;
                this.searched = true;
                match result {
                    Ok(found) => {
                        this.results = found.repositories;
                        this.errors = found.errors;
                        this.more = found.more;
                    }
                    Err(error) => {
                        this.results.clear();
                        this.errors = vec![error];
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RepositorySearch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let providers = self.providers.clone();
        let current = self.provider.clone();
        let this = cx.entity().downgrade();
        let mut list = v_flex().gap_1();
        for (ix, repository) in self.results.iter().enumerate() {
            let add = self.add.clone();
            let picked = Repository {
                url: repository.url.clone(),
                provider: Some(self.provider.clone()),
                directory: None,
                base_branch: None,
            };
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(format!(
                                "{}/{}{}",
                                repository.owner,
                                repository.name,
                                if repository.private { " (private)" } else { "" }
                            )))
                            .when_some(repository.description.clone(), |el, text| {
                                el.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .truncate()
                                        .child(text),
                                )
                            }),
                    )
                    .child(
                        small_button(SharedString::from(format!("search-add-{ix}")), "Add")
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                add(picked.clone(), window, cx);
                            }),
                    ),
            );
        }
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("search-provider")
                            .outline()
                            .small()
                            .label(if current.is_empty() { "No provider".to_owned() } else { current.clone() })
                            .dropdown_menu(move |mut menu, _, _| {
                                for provider in &providers {
                                    let this = this.clone();
                                    let picked = provider.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(provider.clone())
                                            .checked(*provider == current)
                                            .on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                                let _ = this.update(cx, |this, cx| {
                                                    this.provider = picked.clone();
                                                    cx.notify();
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    )
                    .child(div().flex_1().child(Input::new(&self.query)))
                    .child(
                        Button::new("search-run")
                            .primary()
                            .small()
                            .label("Search")
                            .loading(self.searching)
                            .disabled(self.searching)
                            .on_click(cx.listener(|this, _, window, cx| this.search(window, cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Search the repositories that the Git credentials of the provider can read, or give the URL of a repository."),
            )
            .children(self.errors.iter().map(|e| {
                div().text_xs().text_color(theme.danger).whitespace_normal().child(e.clone())
            }))
            .when(self.searched && self.results.is_empty() && self.errors.is_empty(), |el| {
                el.child(div().text_sm().child("No repositories found."))
            })
            .child(
                div()
                    .id("search-results")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .child(list),
            )
            .when(self.more, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("There are more results. Give a longer query."),
                )
            })
    }
}

fn open_search(link: Entity<OracleLink>, add: AddRepository, window: &mut Window, cx: &mut App) {
    let providers: Vec<String> = link
        .read(cx)
        .config
        .providers
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let view = cx.new(|cx| {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("owner/name, or a URL"));
        let subscription = cx.subscribe_in(
            &query,
            window,
            |this: &mut RepositorySearch, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.search(window, cx);
                }
            },
        );
        RepositorySearch {
            link,
            provider: providers.first().cloned().unwrap_or_default(),
            providers,
            query,
            results: Vec::new(),
            errors: Vec::new(),
            more: false,
            searching: false,
            searched: false,
            add,
            _subscription: subscription,
        }
    });
    let query = view.read(cx).query.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Add repository")
            .w(px(640.))
            .child(view.clone())
    });
    window.defer(cx, move |window, cx| {
        query.update(cx, |input, cx| input.focus(window, cx));
    });
}

fn draft_update(
    this: &WeakEntity<SettingsView>,
    cx: &mut App,
    f: impl FnOnce(&mut WorkspaceDraft),
) {
    let _ = this.update(cx, |view, cx| {
        if let Some(draft) = &mut view.workspace {
            f(draft);
        }
        cx.notify();
    });
}

impl SettingsView {
    fn workspace_draft(
        &mut self,
        original: Option<Workspace>,
        host: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspaceDraft {
        let defaults = original
            .as_ref()
            .map(|w| w.defaults.clone())
            .unwrap_or_default();
        let mut limit = |value: Option<String>, placeholder: String| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                if let Some(value) = value {
                    state.set_value(value, window, cx);
                }
                state
            })
        };
        let cpus = limit(
            defaults.cpus.map(|n| n.to_string()),
            DEFAULT_CPUS.to_string(),
        );
        let memory = limit(
            defaults.memory_mib.map(format_memory),
            format_memory(DEFAULT_MEMORY_MIB),
        );
        let name_input = original
            .is_none()
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("acme")));
        let _subscriptions = vec![
            cx.subscribe(&cpus, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&memory, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        WorkspaceDraft {
            name: original
                .as_ref()
                .map(|w| w.name.clone())
                .unwrap_or_default(),
            name_input,
            host,
            repositories: original
                .as_ref()
                .map(|w| w.repositories.clone())
                .unwrap_or_default(),
            volumes: original
                .as_ref()
                .map(|w| w.volumes.clone())
                .unwrap_or_default(),
            preset: defaults.preset,
            cpus,
            memory,
            original,
            _subscriptions,
        }
    }

    fn with_workspace_closed(
        &mut self,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.as_ref().is_some_and(|w| w.is_dirty(cx)) {
            self.confirm_then(
                "Discard your changes?".to_owned(),
                "The changes to the open workspace are not saved.".to_owned(),
                "Discard",
                move |this, window, cx| {
                    this.workspace = None;
                    run(this, window, cx);
                },
                window,
                cx,
            );
        } else {
            self.workspace = None;
            run(self, window, cx);
        }
    }

    pub(super) fn new_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_workspace_closed(
            |this, window, cx| {
                let link = this.link.read(cx);
                let host = link
                    .hosts
                    .iter()
                    .find(|h| h.connected)
                    .or(link.hosts.first())
                    .map(|h| h.name.clone());
                let Some(host) = host else {
                    return notify::error(window, cx, "Add a host first.");
                };
                this.workspace = Some(this.workspace_draft(None, host, window, cx));
                cx.notify();
                this.add_repository(window, cx);
            },
            window,
            cx,
        );
    }

    fn edit_workspace(
        &mut self,
        workspace: Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_workspace_closed(
            move |this, window, cx| {
                let host = workspace.host.clone();
                this.workspace =
                    Some(this.workspace_draft(Some(workspace.clone()), host, window, cx));
                cx.notify();
            },
            window,
            cx,
        );
    }

    pub(super) fn save_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.workspace else {
            return;
        };
        let new = draft.is_new();
        let name = draft.typed_name(cx);
        if new {
            if !valid_name(&name) {
                return notify::error(
                    window,
                    cx,
                    "Give the workspace a name of lowercase letters, digits, and dashes.",
                );
            }
            if self.link.read(cx).workspaces.iter().any(|w| w.name == name) {
                return notify::error(window, cx, format!("A workspace {name} is there already."));
            }
        }
        if draft.repositories.is_empty() {
            return notify::error(window, cx, "Add a repository.");
        }
        let defaults = match draft.typed_defaults(cx) {
            Ok(defaults) => defaults,
            Err(error) => return notify::error(window, cx, error),
        };
        let host = draft.host.clone();
        let (repositories, volumes) = (draft.repositories.clone(), draft.volumes.clone());
        let workspace = name.clone();
        let task = self.call(cx, move |client| async move {
            if new {
                client
                    .create_workspace_with(&workspace, &host, repositories, volumes, defaults)
                    .await
            } else {
                client
                    .update_workspace_with(
                        &workspace,
                        Some(&host),
                        Some(repositories),
                        Some(volumes),
                        Some(defaults),
                    )
                    .await
            }
        });
        self.act(
            Some("save-workspace".to_owned()),
            task,
            move |this, workspace, window, cx| {
                this.workspace = None;
                notify::success(
                    window,
                    cx,
                    if new {
                        format!("Made the workspace {}.", workspace.name)
                    } else {
                        format!("Saved the workspace {}.", workspace.name)
                    },
                );
            },
            window,
            cx,
        );
    }

    fn delete_workspace(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the workspace {name}?"),
            "The oracle refuses this while the workspace has open codespaces.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let workspace = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_workspace(&workspace).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn add_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        open_search(
            self.link.clone(),
            Rc::new(move |repository, window, cx| {
                let _ = this.update(cx, |view, cx| {
                    let taken: Vec<String> = view
                        .link
                        .read(cx)
                        .workspaces
                        .iter()
                        .map(|w| w.name.clone())
                        .collect();
                    let Some(draft) = &mut view.workspace else {
                        return;
                    };
                    if let Some(input) = &draft.name_input
                        && input.read(cx).value().trim().is_empty()
                    {
                        let suggested = suggest_name(&directory(&repository), &taken);
                        input.update(cx, |input, cx| input.set_value(suggested, window, cx));
                    }
                    if !draft.repositories.iter().any(|r| r.url == repository.url) {
                        draft.repositories.push(repository.clone());
                    }
                    cx.notify();
                });
            }),
            window,
            cx,
        );
    }

    fn edit_repository(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repository) = self
            .workspace
            .as_ref()
            .and_then(|d| d.repositories.get(ix))
            .cloned()
        else {
            return;
        };
        let this = cx.entity().downgrade();
        form::open(
            "Repository",
            Some(repository.url.clone()),
            vec![
                Field::text("Directory")
                    .value(repository.directory.clone().unwrap_or_default())
                    .placeholder(loom_view_model::codespaces::directory(&repository))
                    .help("The directory of the clone in /workspaces. Empty for the name of the repository."),
                Field::text("Base branch")
                    .value(repository.base_branch.clone().unwrap_or_default())
                    .placeholder("main")
                    .help("Empty for the default branch of the repository."),
            ],
            "Save",
            move |values, done, window, cx| {
                let (directory, branch) = (values.optional(0), values.optional(1));
                draft_update(&this, cx, |draft| {
                    if let Some(repository) = draft.repositories.get_mut(ix) {
                        repository.directory = directory;
                        repository.base_branch = branch;
                    }
                });
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn add_mount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let volumes: Vec<String> = self
            .link
            .read(cx)
            .config
            .volumes
            .iter()
            .filter(|v| !v.deleting)
            .map(|v| v.name.clone())
            .collect();
        if volumes.is_empty() {
            return notify::error(window, cx, "Make a volume first.");
        }
        let this = cx.entity().downgrade();
        form::open(
            "Add volume",
            None,
            vec![
                Field::choice("Volume", volumes),
                Field::text("Path")
                    .placeholder("/home/dev/.cache")
                    .help("An absolute path in the codespace. It cannot be in /workspaces."),
                Field::check("Read-only", false),
            ],
            "Add",
            move |values, done, window, cx| {
                let path = values.text(1);
                if !path.starts_with('/') {
                    return done.fail("Give an absolute path.", window, cx);
                }
                let mount = WorkspaceVolume {
                    volume: values.text(0),
                    path,
                    read_only: values.checked(2),
                };
                draft_update(&this, cx, |draft| draft.volumes.push(mount));
                done.finish(Ok(()), window, cx);
            },
            window,
            cx,
        );
    }

    fn render_workspace_draft(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.workspace.as_ref()?;
        let hosts: Vec<(String, bool)> = self
            .link
            .read(cx)
            .hosts
            .iter()
            .map(|h| (h.name.clone(), h.connected))
            .collect();
        let saving = self.is_busy("save-workspace");
        let new = draft.is_new();
        let current = draft.host.clone();
        let this = cx.entity().downgrade();
        let mut el = card(cx)
            .debug_selector(|| "settings-workspace-editor".into())
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(if new {
                        "New workspace".to_owned()
                    } else {
                        format!("Workspace {}", draft.name)
                    }))
                    .child(
                        small_button("workspace-save", if new { "Create" } else { "Save" })
                            .primary()
                            .loading(saving)
                            .disabled(saving || (!new && !draft.is_dirty(cx)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_workspace(window, cx)),
                            ),
                    )
                    .child(
                        small_button("workspace-close", "Close").on_click(cx.listener(
                            |this, _, window, cx| {
                                this.with_workspace_closed(|_, _, cx| cx.notify(), window, cx)
                            },
                        )),
                    ),
            )
            .when_some(draft.name_input.clone(), |el, input| {
                el.child(
                    h_flex()
                        .gap_2()
                        .child(div().w_12().text_sm().child("Name"))
                        .child(div().flex_1().child(Input::new(&input).small())),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("Host"))
                    .child(
                        Button::new("workspace-host")
                            .outline()
                            .xsmall()
                            .label(current.clone())
                            .dropdown_menu(move |mut menu, _, _| {
                                for (host, connected) in &hosts {
                                    let this = this.clone();
                                    let picked = host.clone();
                                    let label = if *connected {
                                        host.clone()
                                    } else {
                                        format!("{host} (offline)")
                                    };
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(*host == current)
                                            .on_click(
                                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                                let picked = picked.clone();
                                                draft_update(&this, cx, |draft| draft.host = picked)
                                            },
                                        ),
                                    );
                                }
                                menu
                            }),
                    ),
            )
            .child(subheader(
                "Repositories",
                vec![
                    small_button("workspace-add-repository", "Add repository…")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.add_repository(window, cx)),
                        )
                        .into_any_element(),
                ],
            ));
        if draft.repositories.is_empty() {
            el = el.child(detail(
                "No repositories. A workspace needs at least one.",
                cx,
            ));
        }
        for (ix, repository) in draft.repositories.iter().enumerate() {
            el = el.child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .whitespace_normal()
                            .child(repository_label(repository)),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("workspace-edit-repository-{ix}")),
                            "Edit…",
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.edit_repository(ix, window, cx),
                        )),
                    )
                    .child(
                        small_button(
                            SharedString::from(format!("workspace-remove-repository-{ix}")),
                            "Remove",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(draft) = &mut this.workspace
                                && ix < draft.repositories.len()
                            {
                                draft.repositories.remove(ix);
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
        el = el.child(subheader(
            "Volumes",
            vec![
                small_button("workspace-add-volume", "Add volume…")
                    .on_click(cx.listener(|this, _, window, cx| this.add_mount(window, cx)))
                    .into_any_element(),
            ],
        ));
        if draft.volumes.is_empty() {
            el = el.child(detail("No volumes.", cx));
        }
        for (ix, mount) in draft.volumes.iter().enumerate() {
            el = el.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(mount_label(mount)))
                    .child(
                        small_button(
                            SharedString::from(format!("workspace-remove-volume-{ix}")),
                            "Remove",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(draft) = &mut this.workspace
                                && ix < draft.volumes.len()
                            {
                                draft.volumes.remove(ix);
                            }
                            cx.notify();
                        })),
                    ),
            );
        }
        el = el.child(self.render_workspace_defaults(draft, cx));
        el = el.child(detail(
            if new {
                "Each codespace of the workspace clones the repositories and mounts the volumes."
            } else {
                "A change applies to new codespaces. Open codespaces keep their repositories and volumes."
            },
            cx,
        ));
        Some(el.into_any_element())
    }

    fn render_workspace_defaults(&self, draft: &WorkspaceDraft, cx: &Context<Self>) -> AnyElement {
        let mut el = v_flex().gap_2().child(subheader("Defaults", Vec::new()));
        let presets: Vec<String> = self
            .link
            .read(cx)
            .presets
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let current = draft.preset.clone();
        let this = cx.entity().downgrade();
        let preset_menu = Button::new("workspace-preset")
            .outline()
            .xsmall()
            .label(current.clone().unwrap_or_else(|| "No default".to_owned()))
            .dropdown_menu(move |mut menu, _, _| {
                let pick = |preset: Option<String>| {
                    let this = this.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let preset = preset.clone();
                        draft_update(&this, cx, |draft| draft.preset = preset)
                    }
                };
                for name in &presets {
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(current.as_deref() == Some(name))
                            .on_click(pick(Some(name.clone()))),
                    );
                }
                menu.separator().item(
                    PopupMenuItem::new("No default")
                        .checked(current.is_none())
                        .on_click(pick(None)),
                )
            });
        el = el
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("Preset"))
                    .child(preset_menu),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w_12().text_sm().child("CPUs"))
                    .child(div().w(px(120.)).child(Input::new(&draft.cpus).small()))
                    .child(div().w_16().text_sm().child("Memory"))
                    .child(div().w(px(120.)).child(Input::new(&draft.memory).small())),
            )
            .child(detail(
                format!(
                    "A new codespace starts with these values. Without a default preset, each new codespace must select a preset. For an empty value, the new codespace dialog uses the value of the last codespace of the workspace, or the oracle default ({DEFAULT_CPUS} CPUs, {}).",
                    format_memory(DEFAULT_MEMORY_MIB)
                ),
                cx,
            ));
        el.into_any_element()
    }

    fn new_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        form::open(
            "New volume",
            Some("A volume keeps its files when codespaces close. An Incus volume is a custom storage volume on the host. A host directory is a directory on the host.".to_owned()),
            vec![
                Field::text("Name").placeholder("cache"),
                Field::choice("Kind", vec!["incus".to_owned(), "directory".to_owned()]),
                Field::text("Size limit")
                    .placeholder("20GiB")
                    .help("Only for an Incus volume. Empty for no limit."),
                Field::text("Host path")
                    .placeholder("/srv/data")
                    .help("Only for a host directory: an absolute path on the host."),
            ],
            "Create",
            move |values, done, window, cx| {
                let name = values.text(0);
                if !valid_name(&name) {
                    return done.fail("Use lowercase letters, digits, and dashes.", window, cx);
                }
                let kind = VolumeKind::parse(&values.text(1));
                let size_mib = match values.optional(2) {
                    None => None,
                    Some(text) => match parse_memory(&text) {
                        Some(mib) => Some(mib),
                        None => return done.fail(format!("{text:?} is not a size such as 20GiB."), window, cx),
                    },
                };
                let input = VolumeInput {
                    name,
                    kind,
                    size_mib: size_mib.filter(|_| kind == VolumeKind::Incus),
                    path: values.optional(3).filter(|_| kind == VolumeKind::Directory),
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.create_volume(input).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_volume(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the volume {name}?"),
            "The hosts delete the files of the volume. The oracle refuses this while a workspace uses the volume.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let volume = name.clone();
                let task = this.call(cx, move |client| async move { client.delete_volume(&volume).await });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn render_workspaces(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let link = self.link.read(cx);
        let workspaces = link.workspaces.clone();
        let volumes = link.config.volumes.clone();
        let hosts = link.hosts.clone();
        let codespaces = link.codespaces.clone();
        let add = small_button("new-workspace", "New workspace…")
            .on_click(cx.listener(|this, _, window, cx| this.new_workspace(window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Workspaces",
            "The repositories and volumes of each workspace, and its host.",
            vec![add],
            cx,
        ));
        if let Some(draft) = self.render_workspace_draft(cx) {
            page = page.child(draft);
        }
        if workspaces.is_empty() {
            page = page.child(empty("No workspaces.", cx));
        }
        for (ix, workspace) in workspaces.iter().enumerate() {
            let open = codespaces
                .iter()
                .filter(|c| {
                    c.workspace == workspace.name && loom_view_model::codespaces::is_listed(c)
                })
                .count();
            let online = hosts
                .iter()
                .any(|h| h.name == workspace.host && h.connected);
            let (edit, delete) = (workspace.clone(), workspace.name.clone());
            let mut el = card(cx)
                .debug_selector(move || format!("settings-workspace-{ix}"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().text_sm().child(workspace.name.clone()))
                        .child(
                            small_button(
                                SharedString::from(format!("edit-workspace-{ix}")),
                                "Edit",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_workspace(edit.clone(), window, cx)
                                },
                            )),
                        )
                        .child(
                            small_button(
                                SharedString::from(format!("delete-workspace-{ix}")),
                                "Delete…",
                            )
                            .danger()
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.delete_workspace(delete.clone(), window, cx)
                                },
                            )),
                        ),
                )
                .child(detail(
                    format!(
                        "host {} · {open} open codespaces · made {}",
                        workspace.host,
                        age(now, workspace.created_at)
                    ),
                    cx,
                ));
            if !online {
                el = el.child(danger(
                    format!("The host {} is offline.", workspace.host),
                    cx,
                ));
            }
            for repository in &workspace.repositories {
                el = el.child(detail(repository_label(repository), cx));
            }
            for mount in &workspace.volumes {
                el = el.child(detail(format!("volume {}", mount_label(mount)), cx));
            }
            if let Some(defaults) = defaults_label(&workspace.defaults) {
                el = el.child(detail(format!("defaults: {defaults}"), cx));
            }
            page = page.child(el);
        }
        page = page.child(subheader(
            "Volumes",
            vec![
                small_button("new-volume", "New volume…")
                    .on_click(cx.listener(|this, _, window, cx| this.new_volume(window, cx)))
                    .into_any_element(),
            ],
        ));
        if volumes.is_empty() {
            page = page.child(empty("No volumes.", cx));
        }
        for (ix, volume) in volumes.iter().enumerate() {
            let used: Vec<String> = workspaces
                .iter()
                .filter(|w| w.volumes.iter().any(|m| m.volume == volume.name))
                .map(|w| w.name.clone())
                .collect();
            let delete = volume.name.clone();
            let mut facts = vec![volume_label(volume)];
            facts.push(if volume.hosts.is_empty() {
                "on no host yet".to_owned()
            } else {
                format!("on {}", volume.hosts.join(", "))
            });
            facts.push(if used.is_empty() {
                "no workspaces".to_owned()
            } else {
                format!("workspaces {}", used.join(", "))
            });
            page = page.child(
                card(cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().text_sm().child(volume.name.clone()))
                            .child(
                                small_button(
                                    SharedString::from(format!("delete-volume-{ix}")),
                                    "Delete…",
                                )
                                .danger()
                                .disabled(volume.deleting)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.delete_volume(delete.clone(), window, cx)
                                    },
                                )),
                            ),
                    )
                    .child(detail(facts.join(" · "), cx)),
            );
        }
        page.into_any_element()
    }
}
