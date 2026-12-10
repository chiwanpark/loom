use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, Disableable, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::oracle_proto::{
    GitCredential, GitCredentialInput, GitProvider, GitProviderInput, HostCheckStatus,
    ProviderRoute, Secret,
};
use loom_view_model::settings::{age, credential_environments, expiry_warning, until};

use super::form::{self, Field};
use super::parts::{
    INDENT, MenuEntry, capitalize, icon_button, menu_button, section, short_error, stat, stats,
    status_icon, status_line, title,
};
use super::{SettingsView, card, detail, empty, header, now_unix, small_button};
use crate::ui::notify;

impl SettingsView {
    fn edit_provider(
        &mut self,
        provider: Option<&GitProvider>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let editing = provider.map(|p| p.name.clone());
        let route = provider.map(|p| p.route).unwrap_or_default();
        let routes = if route == ProviderRoute::Hosts {
            vec!["hosts".to_owned(), "direct".to_owned()]
        } else {
            vec!["direct".to_owned(), "hosts".to_owned()]
        };
        let mut fields = Vec::new();
        if editing.is_none() {
            fields.push(Field::text("Name").placeholder("github"));
        }
        fields.extend([
            Field::text("Web URL")
                .placeholder("https://github.com")
                .value(provider.map(|p| p.web_url.clone()).unwrap_or_default()),
            Field::text("API URL")
                .placeholder("https://api.github.com")
                .value(provider.map(|p| p.api_url.clone()).unwrap_or_default())
                .help("Empty for the default: https://api.github.com for github.com, and <web URL>/api/v3 for other servers."),
            Field::text("Git name")
                .placeholder("Your Name")
                .value(provider.and_then(|p| p.git_name.clone()).unwrap_or_default()),
            Field::text("Git email")
                .placeholder("you@example.com")
                .value(provider.and_then(|p| p.git_email.clone()).unwrap_or_default()),
            Field::choice("Route", routes).help(
                "direct: the oracle calls the API. hosts: the oracle sends the calls through a host that reaches the provider.",
            ),
        ]);
        let title = match &editing {
            Some(name) => format!("Git provider {name}"),
            None => "Add Git provider".to_owned(),
        };
        form::open(
            title,
            Some("The clones of each provider use its Git name and email.".to_owned()),
            fields,
            "Save",
            move |values, done, window, cx| {
                let offset = usize::from(editing.is_none());
                let name = editing.clone().unwrap_or_else(|| values.text(0));
                if name.is_empty() {
                    return done.fail("Give a name.", window, cx);
                }
                let input = GitProviderInput {
                    name,
                    web_url: values.text(offset),
                    api_url: values.optional(offset + 1),
                    git_name: values.optional(offset + 2),
                    git_email: values.optional(offset + 3),
                    route: ProviderRoute::parse(&values.text(offset + 4)),
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.set_git_provider(input).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_provider(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the Git provider {name}?"),
            "The oracle refuses this while Git credentials use the provider.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let provider = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_git_provider(&provider).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn edit_credential(
        &mut self,
        provider: &str,
        credential: Option<&GitCredential>,
        token_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let provider = provider.to_owned();
        let editing = credential.cloned();
        let mut fields = Vec::new();
        if editing.is_none() {
            fields.push(Field::text("Name").placeholder("github-work"));
        }
        if !token_only {
            fields.extend([
                Field::text("Owner")
                    .placeholder("acme")
                    .value(credential.and_then(|c| c.owner.clone()).unwrap_or_default())
                    .help("Empty for all owners of the provider. Give an owner, or an owner and a repository, to make the scope smaller."),
                Field::text("Repository")
                    .placeholder("server")
                    .value(credential.and_then(|c| c.repository.clone()).unwrap_or_default()),
            ]);
        }
        fields.push(
            Field::secret("Token")
                .placeholder(if editing.is_some() { "Keep the token" } else { "github_pat_…" })
                .help("A fine-grained personal access token needs Contents (write), Pull requests (write), and Metadata (read). The oracle keeps it encrypted, and you cannot read it again."),
        );
        let title = match (&editing, token_only) {
            (Some(c), true) => format!("Replace the token of {}", c.name),
            (Some(c), false) => format!("Git credential {}", c.name),
            (None, _) => format!("Add a Git credential for {provider}"),
        };
        form::open(
            title,
            None,
            fields,
            "Save",
            move |values, done, window, cx| {
                let mut ix = 0;
                let mut next = || {
                    ix += 1;
                    ix - 1
                };
                let name = match &editing {
                    Some(c) => c.name.clone(),
                    None => values.text(next()),
                };
                if name.is_empty() {
                    return done.fail("Give a name.", window, cx);
                }
                let (owner, repository) = if token_only {
                    let c = editing.as_ref();
                    (
                        c.and_then(|c| c.owner.clone()),
                        c.and_then(|c| c.repository.clone()),
                    )
                } else {
                    (values.optional(next()), values.optional(next()))
                };
                let token = values.optional(next()).map(Secret::new);
                if token.is_none() && (editing.is_none() || token_only) {
                    return done.fail("Give a token.", window, cx);
                }
                let input = GitCredentialInput {
                    name,
                    provider: provider.clone(),
                    owner,
                    repository,
                    token,
                };
                let task = super::call(&link, cx, move |client| async move {
                    client.set_git_credential(input).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn check_credential(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let credential = name.clone();
        let task = self.call(cx, move |client| async move {
            client.check_git_credential(&credential).await
        });
        self.act(
            Some(format!("credential:{name}")),
            task,
            |_, credential, window, cx| match &credential.check_error {
                None => notify::success(
                    window,
                    cx,
                    format!(
                        "The token of {} works{}.",
                        credential.name,
                        credential
                            .login
                            .as_ref()
                            .map(|l| format!(" for {l}"))
                            .unwrap_or_default()
                    ),
                ),
                Some(error) => notify::error(
                    window,
                    cx,
                    format!("The token of {} does not work: {error}", credential.name),
                ),
            },
            window,
            cx,
        );
    }

    fn delete_credential(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the Git credential {name}?"),
            "The oracle refuses this while an environment uses the credential.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let credential = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_git_credential(&credential).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn render_credential(
        &self,
        id: &str,
        credential: &GitCredential,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_unix();
        let link = self.link.read(cx);
        let environments = credential_environments(link.environments(), &credential.name);
        let checking = self.is_busy(&format!("credential:{}", credential.name));
        let name = credential.name.clone();
        let provider = credential.provider.clone();
        let (check, replace, edit, delete) = (
            name.clone(),
            credential.clone(),
            credential.clone(),
            name.clone(),
        );
        let (p1, p2) = (provider.clone(), provider);
        let expiring = expiry_warning(now, credential.expires_at);
        let status = if credential.check_error.is_some() {
            HostCheckStatus::Failed
        } else if expiring.is_some() {
            HostCheckStatus::Warning
        } else {
            HostCheckStatus::Ok
        };
        let checked = match credential.checked_at {
            Some(checked) => format!("Checked {}", age(now, checked)),
            None => "Not checked yet".to_owned(),
        };
        let problem = credential.check_error.as_ref().map(|error| {
            (
                format!("Check failed: {}", short_error(error)),
                format!("{checked}: {error}"),
            )
        });
        let row = h_flex()
            .gap_2()
            .child(status_icon(status, cx))
            .child(
                div()
                    .w(px(110.))
                    .flex_none()
                    .text_sm()
                    .truncate()
                    .child(name),
            )
            .child(
                stats()
                    .flex_1()
                    .child(stat(
                        format!("credential-scope-{id}"),
                        IconName::FolderGit2,
                        credential.scope(),
                        Some("Repositories that the token can use".to_owned()),
                        cx,
                    ))
                    .when_some(credential.login.clone(), |el, login| {
                        el.child(stat(
                            format!("credential-login-{id}"),
                            IconName::User,
                            login,
                            Some(checked.clone()),
                            cx,
                        ))
                    })
                    .child(
                        stat(
                            format!("credential-expiry-{id}"),
                            IconName::Hourglass,
                            match credential.expires_at {
                                Some(expires) => capitalize(&until(now, expires)),
                                None => "No expiry".to_owned(),
                            },
                            expiring
                                .as_ref()
                                .map(|_| "Replace the token before it expires".to_owned()),
                            cx,
                        )
                        .when(expiring.is_some(), |el| el.text_color(cx.theme().warning)),
                    )
                    .child(stat(
                        format!("credential-environments-{id}"),
                        IconName::Container,
                        if environments.is_empty() {
                            "Not used".to_owned()
                        } else {
                            environments.join(", ")
                        },
                        Some("Environments that use this credential".to_owned()),
                        cx,
                    )),
            )
            .child(
                icon_button(
                    format!("check-credential-{id}"),
                    IconName::ShieldCheck,
                    "Check the token",
                )
                .loading(checking)
                .disabled(checking)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.check_credential(check.clone(), window, cx)
                })),
            )
            .child(menu_button(
                format!("credential-menu-{id}"),
                "Credential actions",
                vec![
                    MenuEntry::new("Replace token…", move |this, window, cx| {
                        this.edit_credential(&p1, Some(&replace), true, window, cx)
                    }),
                    MenuEntry::new("Scope…", move |this, window, cx| {
                        this.edit_credential(&p2, Some(&edit), false, window, cx)
                    }),
                    MenuEntry::Separator,
                    MenuEntry::new("Delete…", move |this, window, cx| {
                        this.delete_credential(delete.clone(), window, cx)
                    }),
                ],
                cx,
            ));
        v_flex()
            .gap_0p5()
            .child(row)
            .when_some(problem, |el, (text, note)| {
                el.child(div().pl(px(INDENT)).child(status_line(
                    format!("credential-problem-{id}"),
                    status,
                    text,
                    Some(note),
                    cx,
                )))
            })
            .into_any_element()
    }

    pub(super) fn render_git(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let link = self.link.read(cx);
        let providers = link.config.providers.clone();
        let credentials = link.config.credentials.clone();
        let add = small_button("add-provider", "Add provider…")
            .on_click(cx.listener(|this, _, window, cx| this.edit_provider(None, window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Git providers",
            "GitHub instances and the credentials for your repositories. Select credentials on the Environments page.",
            vec![add],
            cx,
        ));
        if providers.is_empty() {
            page = page.child(empty(
                "No Git providers. Add github.com or your GitHub Enterprise Server.",
                cx,
            ));
        }
        for (ix, provider) in providers.iter().enumerate() {
            let identity = match (&provider.git_name, &provider.git_email) {
                (Some(name), Some(email)) => {
                    (name.clone(), Some(format!("Commits as {name} <{email}>")))
                }
                (Some(name), None) => (name.clone(), Some(format!("Commits as {name}"))),
                (None, Some(email)) => (email.clone(), Some(format!("Commits as <{email}>"))),
                (None, None) => ("No Git identity".to_owned(), None),
            };
            let site = provider
                .web_url
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_owned();
            let route = match provider.route {
                ProviderRoute::Hosts => "Through hosts",
                ProviderRoute::Direct => "Direct",
                ProviderRoute::Unknown => "Unknown route",
            };
            let (edit, delete, add) = (
                provider.clone(),
                provider.name.clone(),
                provider.name.clone(),
            );
            let mut el = card(cx)
                .debug_selector(move || format!("settings-provider-{ix}"))
                .child(
                    h_flex()
                        .gap_2()
                        .child(title(IconName::Github, provider.name.clone(), cx))
                        .child(div().flex_1())
                        .child(
                            icon_button(
                                format!("add-credential-{ix}"),
                                IconName::Plus,
                                "Add credential",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_credential(&add, None, false, window, cx)
                                },
                            )),
                        )
                        .child(
                            icon_button(format!("edit-provider-{ix}"), IconName::Pencil, "Edit")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_provider(Some(&edit), window, cx)
                                })),
                        )
                        .child(menu_button(
                            format!("provider-menu-{ix}"),
                            "Provider actions",
                            vec![MenuEntry::new("Delete…", move |this, window, cx| {
                                this.delete_provider(delete.clone(), window, cx)
                            })],
                            cx,
                        )),
                )
                .child(
                    div().pl(px(INDENT)).child(
                        stats()
                            .child(stat(
                                format!("provider-site-{ix}"),
                                IconName::Globe,
                                site,
                                Some(format!("{}\nAPI {}", provider.web_url, provider.api_url)),
                                cx,
                            ))
                            .child(stat(
                                format!("provider-route-{ix}"),
                                IconName::Route,
                                route,
                                Some(match provider.route {
                                    ProviderRoute::Hosts => {
                                        "The oracle calls the API through a host".to_owned()
                                    }
                                    _ => "The oracle calls the API".to_owned(),
                                }),
                                cx,
                            ))
                            .child(stat(
                                format!("provider-identity-{ix}"),
                                IconName::User,
                                identity.0,
                                identity.1,
                                cx,
                            )),
                    ),
                );
            let own: Vec<&GitCredential> = credentials
                .iter()
                .filter(|c| c.provider == provider.name)
                .collect();
            let mut rows =
                v_flex()
                    .pl(px(INDENT))
                    .gap_1()
                    .child(section("Credentials", None, Vec::new(), cx));
            for (cix, credential) in own.iter().enumerate() {
                rows = rows.child(self.render_credential(&format!("{ix}-{cix}"), credential, cx));
            }
            if own.is_empty() {
                rows = rows.child(detail(
                    "None. Codespaces can read only public repositories.",
                    cx,
                ));
            }
            el = el.child(rows);
            page = page.child(el);
        }
        page.into_any_element()
    }
}
