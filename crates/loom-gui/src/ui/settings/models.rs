use std::time::Duration;

use gpui::{
    AnyElement, AsyncWindowContext, ClipboardItem, Context, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::button::ButtonVariants;
use gpui_component::{ActiveTheme, h_flex, v_flex};
use gpui_kit_assets::IconName;
use loom_client::BrowserCallback;
use loom_client::oracle_proto::{
    ANTIGRAVITY_PROVIDER, AccountKind, HostCheckStatus, MAX_SECRET, ModelAccount, ModelLogin,
    ModelLoginInput, ModelLoginMethod, ModelLoginPrompt,
};
use loom_client::proto::RedirectSpec;
use loom_view_model::settings::{
    DEVICE_CODE_PROVIDERS, SIGN_IN_PROVIDERS, parse_redirect, secret_uses,
};

use super::form::{self, Field};
use super::parts::{
    INDENT, MenuEntry, age_stat, badge, icon_button, list, list_row, menu_button, stat, stats,
    status_line, title,
};
use super::{SettingsView, card, danger, detail, empty, header, now_unix, small_button};
use crate::ui::notify;

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const AGY_METHOD: &str = "antigravity: agy credential";
const AGY_HELP: &str = "Sign in with agy login, then paste its sign-in file from ~/.gemini/antigravity-cli/: antigravity-oauth-token-unified, or antigravity-oauth-token.";
const API_KEY_METHOD: &str = "API key";

pub struct PendingLogin {
    pub login: ModelLogin,
    pub catching: bool,
}

impl SettingsView {
    pub(super) fn login_finished(
        &mut self,
        login: &str,
        account: Option<&ModelAccount>,
        error: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.login.as_ref().is_none_or(|p| p.login.login != login) {
            return;
        }
        self.login = None;
        match (account, error) {
            (Some(account), _) => notify::success(
                window,
                cx,
                format!("Signed in the model account {}.", account.name),
            ),
            (None, error) => notify::error(
                window,
                cx,
                format!("The sign-in failed: {}", error.unwrap_or("no reason")),
            ),
        }
        cx.notify();
    }

    fn sign_in(
        &mut self,
        account: String,
        provider: String,
        device_code: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = self.login.take() {
            let login = pending.login.login;
            let task = self.call(cx, move |client| async move {
                client.cancel_model_login(&login).await
            });
            self.act(None, task, |_, _, _, _| {}, window, cx);
        }
        let method = if device_code {
            ModelLoginMethod::DeviceCode
        } else {
            ModelLoginMethod::Browser { redirect_uri: None }
        };
        let task = self.call(cx, move |client| async move {
            client.start_model_login(&account, &provider, method).await
        });
        self.act(
            Some("login".to_owned()),
            task,
            |this, login, window, cx| this.show_login(login, window, cx),
            window,
            cx,
        );
    }

    fn show_login(&mut self, login: ModelLogin, window: &mut Window, cx: &mut Context<Self>) {
        let mut catching = false;
        match &login.prompt {
            ModelLoginPrompt::OpenUrl { url, redirect_uri } => {
                cx.open_url(url);
                if let Some(redirect) = parse_redirect(redirect_uri) {
                    catching = true;
                    self.catch_redirect(login.login.clone(), redirect, window, cx);
                }
            }
            ModelLoginPrompt::DeviceCode {
                verification_uri, ..
            } => cx.open_url(verification_uri),
            ModelLoginPrompt::Unknown => {}
        }
        self.login = Some(PendingLogin { login, catching });
        cx.notify();
    }

    fn catch_redirect(
        &mut self,
        login: String,
        redirect: loom_view_model::settings::Redirect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let spec = RedirectSpec {
            host: redirect.host,
            port: Some(redirect.port),
            path: redirect.path,
        };
        let link = self.link.read(cx);
        let Some(client) = link.client() else {
            return;
        };
        let task = link.backend().run(async move {
            let callback = BrowserCallback::bind(&spec)
                .await
                .map_err(|err| format!("cannot catch the browser redirect: {err}"))?;
            let url = callback
                .wait(CALLBACK_TIMEOUT)
                .await
                .map_err(|err| err.to_string())?;
            client
                .complete_model_login(&login, ModelLoginInput::Redirect { url })
                .await
                .map_err(|err| err.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(pending) = &mut this.login {
                    pending.catching = false;
                }
                match result {
                    Some(Ok(account)) => {
                        this.login = None;
                        notify::success(
                            window,
                            cx,
                            format!("Signed in the model account {}.", account.name),
                        );
                    }
                    Some(Err(error)) if this.login.is_some() => notify::info(
                        window,
                        cx,
                        format!("{error}. Paste the URL from the browser."),
                    ),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn paste_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = &self.login else {
            return;
        };
        let login = pending.login.login.clone();
        let link = self.link.clone();
        let this = cx.entity().downgrade();
        form::open(
            "Finish the sign-in",
            Some("After you sign in, the browser shows a code or goes to a URL. Paste the code or the full URL.".to_owned()),
            vec![Field::text("Code or URL")],
            "Finish",
            move |values, done, window, cx| {
                let text = values.text(0);
                if text.is_empty() {
                    return done.fail("Paste the code or the URL.", window, cx);
                }
                let input = if text.starts_with("http://") || text.starts_with("https://") {
                    ModelLoginInput::Redirect { url: text }
                } else {
                    ModelLoginInput::Code { code: text }
                };
                let login = login.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.complete_model_login(&login, input).await
                });
                let this = this.clone();
                done.wait(
                    task,
                    move |account, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.login = None;
                            cx.notify();
                        });
                        notify::success(
                            window,
                            cx,
                            format!("Signed in the model account {}.", account.name),
                        );
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn cancel_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.login.take() else {
            return;
        };
        let login = pending.login.login;
        let task = self.call(cx, move |client| async move {
            client.cancel_model_login(&login).await
        });
        self.act(None, task, |_, _, _, _| {}, window, cx);
    }

    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let link = self.link.clone();
        let mut methods: Vec<String> = Vec::new();
        for provider in SIGN_IN_PROVIDERS {
            methods.push(format!("{provider}: sign in"));
            if DEVICE_CODE_PROVIDERS.contains(provider) {
                methods.push(format!("{provider}: sign in with a device code"));
            }
        }
        for provider in DEVICE_CODE_PROVIDERS {
            if !SIGN_IN_PROVIDERS.contains(provider) {
                methods.push(format!("{provider}: sign in with a device code"));
            }
        }
        methods.push(AGY_METHOD.to_owned());
        methods.push(API_KEY_METHOD.to_owned());
        form::open(
            "Add model account",
            Some("The oracle keeps the credentials and refreshes the tokens. Codespaces get short-lived tokens only, but an agy credential goes to the codespaces whole, and agy refreshes it there.".to_owned()),
            vec![
                Field::text("Name").placeholder("anthropic-work"),
                Field::choice("Method", methods),
                Field::text("Provider")
                    .placeholder("openrouter")
                    .help("Only for an API key: the provider of the key, for example openai, opencode-go, or a provider from llm.providers of a preset."),
                Field::secret("API key or credential").help(format!("For an API key or an agy credential. {AGY_HELP}")),
            ],
            "Add",
            move |values, done, window, cx| {
                let name = values.text(0);
                if name.is_empty() {
                    return done.fail("Give a name.", window, cx);
                }
                let method = values.text(1);
                if method == AGY_METHOD {
                    let credential = values.text(3);
                    if credential.is_empty() {
                        return done.fail("Paste the agy credential.", window, cx);
                    }
                    let task = super::call(&link, cx, move |client| async move {
                        client.set_model_api_key(&name, ANTIGRAVITY_PROVIDER, &credential).await
                    });
                    return done.wait(task, |_, _, _| {}, window, cx);
                }
                if method == API_KEY_METHOD {
                    let provider = values.text(2);
                    let key = values.text(3);
                    if provider.is_empty() || key.is_empty() {
                        return done.fail("Give the provider and the API key.", window, cx);
                    }
                    let task = super::call(&link, cx, move |client| async move {
                        client.set_model_api_key(&name, &provider, &key).await
                    });
                    return done.wait(task, |_, _, _| {}, window, cx);
                }
                let Some((provider, how)) = method.split_once(": ") else {
                    return done.fail("Select a method.", window, cx);
                };
                let device_code = how.contains("device code");
                let provider = provider.to_owned();
                done.finish(Ok(()), window, cx);
                let _ = this.update(cx, |view, cx| {
                    view.sign_in(name, provider, device_code, window, cx)
                });
            },
            window,
            cx,
        );
    }

    fn replace_key(&mut self, account: &ModelAccount, window: &mut Window, cx: &mut Context<Self>) {
        let link = self.link.clone();
        let (name, provider) = (account.name.clone(), account.provider.clone());
        let (title, field) = if provider == ANTIGRAVITY_PROVIDER {
            (
                format!("Replace the agy credential of {name}"),
                Field::secret("Credential").help(AGY_HELP),
            )
        } else {
            (
                format!("Replace the API key of {name}"),
                Field::secret("API key"),
            )
        };
        form::open(
            title,
            None,
            vec![field],
            "Save",
            move |values, done, window, cx| {
                let key = values.text(0);
                if key.is_empty() {
                    return done.fail("Give the key.", window, cx);
                }
                let (name, provider) = (name.clone(), provider.clone());
                let task = super::call(&link, cx, move |client| async move {
                    client.set_model_api_key(&name, &provider, &key).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_account(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the model account {name}?"),
            "The oracle refuses this while a preset uses the account.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let account = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_model_account(&account).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn render_login(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.login.as_ref()?;
        let theme = cx.theme().clone();
        let login = &pending.login;
        let mut el = card(cx).debug_selector(|| "settings-login".into()).child(
            div()
                .text_sm()
                .child(format!("Signing in {} ({})", login.account, login.provider)),
        );
        let mut actions = h_flex().gap_2();
        match &login.prompt {
            ModelLoginPrompt::OpenUrl { url, .. } => {
                el = el.child(detail(
                    if pending.catching {
                        "The browser opened the sign-in page. Loom catches the result when you finish. If the browser shows a code, paste it."
                    } else {
                        "The browser opened the sign-in page. When you finish, paste the code or the URL that you get."
                    },
                    cx,
                ));
                let (open, copy) = (url.clone(), url.clone());
                actions = actions
                    .child(
                        small_button("login-open", "Open again")
                            .on_click(move |_, _, cx| cx.open_url(&open)),
                    )
                    .child(
                        small_button("login-copy", "Copy URL").on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            notify::info(window, cx, "Copied the URL.");
                        }),
                    )
                    .child(
                        small_button("login-paste", "Paste code…")
                            .primary()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.paste_login(window, cx)),
                            ),
                    );
            }
            ModelLoginPrompt::DeviceCode {
                user_code,
                verification_uri,
                expires_in_secs,
            } => {
                el = el
                    .child(detail(
                        format!(
                            "Open {verification_uri} and enter this code. The code expires in {} min.",
                            expires_in_secs / 60
                        ),
                        cx,
                    ))
                    .child(
                        div()
                            .text_xl()
                            .font_family(theme.mono_font_family.clone())
                            .child(user_code.clone()),
                    );
                let (open, code) = (verification_uri.clone(), user_code.clone());
                actions = actions
                    .child(
                        small_button("login-open", "Open page")
                            .on_click(move |_, _, cx| cx.open_url(&open)),
                    )
                    .child(small_button("login-copy", "Copy code").on_click(
                        move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                            notify::info(window, cx, "Copied the code.");
                        },
                    ));
            }
            ModelLoginPrompt::Unknown => {
                el = el.child(danger(
                    "The oracle sent a sign-in step that this version does not know.",
                    cx,
                ));
            }
        }
        actions = actions.child(
            small_button("login-cancel", "Cancel")
                .on_click(cx.listener(|this, _, window, cx| this.cancel_login(window, cx))),
        );
        Some(el.child(actions).into_any_element())
    }

    pub(super) fn render_models(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = now_unix();
        let accounts = self.link.read(cx).config.accounts.clone();
        let add = small_button("add-account", "Add account…")
            .loading(self.is_busy("login"))
            .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx)))
            .into_any_element();
        let mut page = v_flex().gap_2().child(header(
            "Models",
            "Model accounts for the agents. A preset selects the account for each provider.",
            vec![add],
            cx,
        ));
        if let Some(login) = self.render_login(cx) {
            page = page.child(login);
        }
        if accounts.is_empty() {
            return page
                .child(empty("No model accounts.", cx))
                .into_any_element();
        }
        let mut rows = list(cx);
        for (ix, account) in accounts.iter().enumerate() {
            let sign_in = account.kind == AccountKind::SignIn;
            let agy = account.provider == ANTIGRAVITY_PROVIDER;
            let device = DEVICE_CODE_PROVIDERS.contains(&account.provider.as_str());
            let (renew, key, delete) = (account.clone(), account.clone(), account.name.clone());
            let renew_button = if sign_in {
                icon_button(format!("sign-in-{ix}"), IconName::LogIn, "Sign in again").on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.sign_in(
                            renew.name.clone(),
                            renew.provider.clone(),
                            device,
                            window,
                            cx,
                        )
                    }),
                )
            } else {
                icon_button(
                    format!("replace-key-{ix}"),
                    IconName::KeyRound,
                    if agy {
                        "Replace the credential"
                    } else {
                        "Replace the key"
                    },
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.replace_key(&key, window, cx)),
                )
            };
            let (kind_icon, kind) = match (account.kind, agy) {
                (AccountKind::ApiKey, true) => (IconName::LogIn, "agy sign-in"),
                (AccountKind::SignIn, _) => (IconName::LogIn, "Sign-in"),
                (AccountKind::ApiKey, false) => (IconName::KeyRound, "API key"),
                (AccountKind::Unknown, _) => (IconName::CircleQuestionMark, "Unknown"),
            };
            let who = account.email.clone().or(account.organization.clone());
            rows = rows.child(
                list_row(ix == 0, cx)
                    .debug_selector(move || format!("settings-account-{ix}"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(title(IconName::Bot, account.name.clone(), cx))
                            .child(badge(None, account.provider.clone(), cx))
                            .child(div().flex_1())
                            .child(
                                stats()
                                    .child(stat(
                                        format!("account-kind-{ix}"),
                                        kind_icon,
                                        kind,
                                        None,
                                        cx,
                                    ))
                                    .when_some(who, |el, who| {
                                        el.child(stat(
                                            format!("account-who-{ix}"),
                                            IconName::User,
                                            who,
                                            account
                                                .organization
                                                .clone()
                                                .map(|o| format!("Organization {o}")),
                                            cx,
                                        ))
                                    })
                                    .child(stat(
                                        format!("account-presets-{ix}"),
                                        IconName::SlidersHorizontal,
                                        if account.presets.is_empty() {
                                            "Not used".to_owned()
                                        } else {
                                            account.presets.join(", ")
                                        },
                                        Some("Presets that use this account".to_owned()),
                                        cx,
                                    ))
                                    .child(age_stat(
                                        format!("account-changed-{ix}"),
                                        "Changed",
                                        now,
                                        account.updated_at,
                                        cx,
                                    )),
                            )
                            .child(renew_button)
                            .child(menu_button(
                                format!("account-menu-{ix}"),
                                "Account actions",
                                vec![MenuEntry::new("Delete…", move |this, window, cx| {
                                    this.delete_account(delete.clone(), window, cx)
                                })],
                                cx,
                            )),
                    )
                    .when_some(account.error.clone(), |el, error| {
                        el.child(div().pl(px(INDENT)).child(status_line(
                            format!("account-error-{ix}"),
                            HostCheckStatus::Failed,
                            format!("{error}. Sign in again."),
                            None,
                            cx,
                        )))
                    }),
            );
        }
        page.child(rows).into_any_element()
    }

    pub(super) fn edit_secret(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        let mut fields = Vec::new();
        if name.is_none() {
            fields.push(Field::text("Name").placeholder("npm-work"));
        }
        fields.push(Field::secret("Value").help("One line, for example a token for a variable."));
        fields.push(Field::lines("File content", 4).help(
            "Or the content of a file, for example ~/.kube/config. You cannot read the value again. The oracle keeps it encrypted.",
        ));
        let title = match &name {
            Some(name) => format!("Replace the value of {name}"),
            None => "Add secret".to_owned(),
        };
        let first = usize::from(name.is_none());
        form::open(
            title,
            None,
            fields,
            "Save",
            move |values, done, window, cx| {
                let secret = match &name {
                    Some(name) => name.clone(),
                    None => values.text(0),
                };
                let (line, file) = (values.raw(first), values.raw(first + 1));
                let value = match (line.is_empty(), file.trim().is_empty()) {
                    (false, false) => {
                        return done.fail(
                            "Give the value or the file content, not both.",
                            window,
                            cx,
                        );
                    }
                    (true, false) => file,
                    _ => line,
                };
                if secret.is_empty() || value.is_empty() {
                    return done.fail("Give the name and the value.", window, cx);
                }
                let task = super::call(&link, cx, move |client| async move {
                    client.set_secret(&secret, &value).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn add_secret_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Load".into()),
        });
        cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
            let path = match paths.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => path,
                    None => return,
                },
                Ok(Err(err)) => {
                    let _ = cx.update(|window, cx| notify::error(window, cx, err.to_string()));
                    return;
                }
                _ => return,
            };
            let _ = this.update_in(cx, |this, window, cx| match read_secret_file(&path) {
                Ok(value) => this.save_secret_file(path, value, window, cx),
                Err(error) => notify::error(window, cx, error),
            });
        })
        .detach();
    }

    pub(super) fn save_secret_file(
        &mut self,
        path: std::path::PathBuf,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = self.link.clone();
        form::open(
            "Add secret from a file",
            Some(format!(
                "The value is the content of {} ({} bytes). You cannot read the value again. The oracle keeps it encrypted.",
                path.display(),
                value.len()
            )),
            vec![Field::text("Name").placeholder("kubeconfig")],
            "Save",
            move |values, done, window, cx| {
                let secret = values.text(0);
                if secret.is_empty() {
                    return done.fail("Give the name.", window, cx);
                }
                let value = value.clone();
                let task = super::call(&link, cx, move |client| async move {
                    client.set_secret(&secret, &value).await
                });
                done.wait(task, |_, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    fn delete_secret(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_then(
            format!("Delete the secret {name}?"),
            "The oracle refuses this while an environment uses the secret.".to_owned(),
            "Delete",
            move |this, window, cx| {
                let secret = name.clone();
                let task = this.call(cx, move |client| async move {
                    client.delete_secret(&secret).await
                });
                this.act(None, task, |_, _, _, _| {}, window, cx);
            },
            window,
            cx,
        );
    }

    pub(super) fn render_secrets(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = now_unix();
        let link = self.link.read(cx);
        let secrets = link.config.secrets.clone();
        let environments = link.environments().to_vec();
        let add = small_button("add-secret", "Add secret…")
            .on_click(cx.listener(|this, _, window, cx| this.edit_secret(None, window, cx)))
            .into_any_element();
        let add_file = small_button("add-secret-file", "Add from file…")
            .on_click(cx.listener(|this, _, window, cx| this.add_secret_from_file(window, cx)))
            .into_any_element();
        let page = v_flex().gap_2().child(header(
            "Secrets",
            "Values and files for codespaces, such as tokens. Select them on the Environments page.",
            vec![add_file, add],
            cx,
        ));
        if secrets.is_empty() {
            return page.child(empty("No secrets.", cx)).into_any_element();
        }
        let mut rows = list(cx);
        for (ix, secret) in secrets.iter().enumerate() {
            let uses = secret_uses(&environments, &secret.name);
            let mut used: Vec<String> = uses.iter().map(|(e, _)| e.clone()).collect();
            used.dedup();
            let targets = (!uses.is_empty()).then(|| {
                uses.iter()
                    .map(|(environment, target)| format!("{target} in {environment}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            let (replace, delete) = (secret.name.clone(), secret.name.clone());
            rows = rows.child(
                list_row(ix == 0, cx).child(
                    h_flex()
                        .gap_2()
                        .child(title(IconName::KeyRound, secret.name.clone(), cx))
                        .child(div().flex_1())
                        .child(
                            stats()
                                .child(stat(
                                    format!("secret-used-{ix}"),
                                    IconName::Container,
                                    if used.is_empty() {
                                        "Not used".to_owned()
                                    } else {
                                        used.join(", ")
                                    },
                                    targets,
                                    cx,
                                ))
                                .child(age_stat(
                                    format!("secret-changed-{ix}"),
                                    "Changed",
                                    now,
                                    secret.updated_at,
                                    cx,
                                )),
                        )
                        .child(
                            icon_button(
                                format!("replace-secret-{ix}"),
                                IconName::Pencil,
                                "Replace the value",
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.edit_secret(Some(replace.clone()), window, cx)
                                },
                            )),
                        )
                        .child(menu_button(
                            format!("secret-menu-{ix}"),
                            "Secret actions",
                            vec![MenuEntry::new("Delete…", move |this, window, cx| {
                                this.delete_secret(delete.clone(), window, cx)
                            })],
                            cx,
                        )),
                ),
            );
        }
        page.child(rows).into_any_element()
    }
}

pub(super) fn read_secret_file(path: &std::path::Path) -> Result<String, String> {
    let display = path.display();
    let size = std::fs::metadata(path)
        .map_err(|err| format!("Cannot read {display}: {err}"))?
        .len();
    if size == 0 || size > MAX_SECRET as u64 {
        return Err(format!("{display} must have 1 to {MAX_SECRET} bytes."));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("Cannot read {display}: {err}"))?;
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or_else(|| format!("{display} is not a text file."))
}
