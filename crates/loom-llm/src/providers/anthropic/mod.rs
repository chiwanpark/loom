mod auth;
mod inference;
pub(super) mod request;
pub(super) mod stream;
mod threads;
mod version;

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

use crate::auth::{
    AccountIdentity, AccountInfo, AccountStatus, LentCredential, LoginInput, LoginMethod,
    LoginMethodInfo, LoginPrompt, ProviderStatus, RedirectSpec,
};
use crate::error::{LlmError, Result};
use crate::kind::{
    PendingLogin, ProviderKind, Shared, StartedLogin, check_http_url, parse_settings,
};
use crate::provider::{LlmProvider, ProviderId};
use auth::{Client, Credential};

pub(crate) const ID: ProviderId = ProviderId::from_static("anthropic");
const REFRESH_MARGIN_SECS: u64 = 300;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthMode {
    #[default]
    AnthropicOauth,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    #[serde(rename = "auth")]
    _auth: AuthMode,
    base_url: Option<String>,
    message_threads: Option<bool>,
    entrypoint: Option<String>,
}

impl Settings {
    fn check(&self) -> Result<(), String> {
        if let Some(url) = &self.base_url {
            check_http_url(url).map_err(|e| format!("base_url: {e}"))?;
        }
        if let Some(label) = &self.entrypoint
            && !valid_entrypoint(label)
        {
            return Err(format!(
                "entrypoint: must be letters, digits, `.`, `_`, and `-`, and start with a letter or digit, got {label:?}"
            ));
        }
        Ok(())
    }
}

fn valid_entrypoint(label: &str) -> bool {
    let mut bytes = label.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn client(shared: &Shared) -> Client {
    Client::new(
        shared.http.clone(),
        shared.auth_base_url(&ID, Client::default_base()),
    )
}

fn not_signed_in() -> LlmError {
    LlmError::NotAuthenticated {
        provider: ID.to_string(),
        message: "sign in to Anthropic first".into(),
    }
}

async fn fresh_credential(
    shared: &Shared,
    margin_secs: u64,
    rejected: Option<&str>,
) -> Result<Credential> {
    let usable = |credential: &Credential| {
        credential.is_fresh(margin_secs) && rejected != Some(credential.access_token.as_str())
    };
    let credential = shared
        .store
        .load_section::<Credential>(ID.as_str())
        .await?
        .ok_or_else(not_signed_in)?;
    if usable(&credential) {
        return Ok(credential);
    }
    let guard = shared.store.lock().await?;
    let credential = guard
        .load_section::<Credential>(ID.as_str())
        .await?
        .ok_or_else(not_signed_in)?;
    if usable(&credential) {
        return Ok(credential);
    }
    if credential.refresh_token.is_empty() {
        let message = match rejected {
            Some(_) => "Anthropic rejected the access token; sign in again",
            None => "missing refresh token; sign in again",
        };
        return Err(LlmError::NotAuthenticated {
            provider: ID.to_string(),
            message: message.into(),
        });
    }
    let refreshed = client(shared).refresh(&credential).await?;
    guard.save_section(ID.as_str(), Some(&refreshed)).await?;
    Ok(refreshed)
}

async fn access_token(shared: &Shared) -> Result<String> {
    Ok(fresh_credential(shared, REFRESH_MARGIN_SECS, None)
        .await?
        .access_token)
}

async fn replace_token(shared: &Shared, rejected: &str) -> Result<String> {
    Ok(
        fresh_credential(shared, REFRESH_MARGIN_SECS, Some(rejected))
            .await?
            .access_token,
    )
}

struct BrowserLogin {
    client: Client,
    pending: auth::Pending,
    shared: Shared,
}

#[async_trait]
impl PendingLogin for BrowserLogin {
    async fn complete(&self, input: LoginInput) -> Result<AccountInfo> {
        let text = match input {
            LoginInput::Redirect { url } => url,
            LoginInput::Code { code } => code,
        };
        let credential = self.client.complete(&self.pending, &text).await?;
        let info = AccountInfo {
            provider: ID,
            account_id: credential.account_id.clone(),
            label: credential.label.clone(),
        };
        self.shared
            .store
            .update_section::<Credential, _, _>(ID.as_str(), move |s| *s = Some(credential))
            .await?;
        Ok(info)
    }
}

pub(crate) struct Kind;

#[async_trait]
impl ProviderKind for Kind {
    fn id(&self) -> ProviderId {
        ID
    }

    fn display_name(&self) -> String {
        "Anthropic (Claude Pro/Max)".into()
    }

    fn login_methods(&self) -> Vec<LoginMethodInfo> {
        vec![LoginMethodInfo::Browser {
            redirect: RedirectSpec {
                host: "localhost".into(),
                port: Some(auth::CALLBACK_PORT),
                path: "/callback".into(),
            },
        }]
    }

    fn validate(&self, settings: &Value) -> Result<(), String> {
        parse_settings::<Settings>(Some(settings))?.check()
    }

    fn build(&self, settings: Option<&Value>, shared: &Shared) -> Result<Arc<dyn LlmProvider>> {
        let settings = parse_settings::<Settings>(settings)
            .and_then(|s| s.check().map(|()| s))
            .map_err(|message| LlmError::Config {
                field: format!("llm.providers.{ID}"),
                message,
            })?;
        Ok(Arc::new(inference::AnthropicProvider::new(
            shared.clone(),
            settings,
        )))
    }

    async fn start_login(&self, shared: &Shared, method: LoginMethod) -> Result<StartedLogin> {
        let LoginMethod::Browser { redirect_uri, .. } = method else {
            return Err(LlmError::Unsupported(
                "Anthropic does not support device-code login".into(),
            ));
        };
        let client = client(shared);
        let pending = client.start(redirect_uri)?;
        Ok(StartedLogin {
            prompt: LoginPrompt::OpenUrl {
                url: pending.url.clone(),
                redirect_uri: pending.redirect_uri.clone(),
            },
            pending: Arc::new(BrowserLogin {
                client,
                pending,
                shared: shared.clone(),
            }),
        })
    }

    async fn status(&self, shared: &Shared) -> Result<ProviderStatus> {
        let credential = shared.store.load_section::<Credential>(ID.as_str()).await?;
        Ok(ProviderStatus {
            provider: ID,
            display_name: self.display_name(),
            login_methods: self.login_methods(),
            api_key_set: false,
            accounts: credential
                .into_iter()
                .map(|c| AccountStatus {
                    id: c.account_id.unwrap_or_else(|| "default".into()),
                    label: c.label,
                    active: true,
                    signed_in: !c.access_token.is_empty(),
                })
                .collect(),
        })
    }

    async fn logout(&self, shared: &Shared) -> Result<()> {
        shared
            .store
            .update_section::<Credential, _, _>(ID.as_str(), |s| *s = None)
            .await
    }

    async fn account_identity(&self, shared: &Shared) -> Result<Option<AccountIdentity>> {
        let credential = shared.store.load_section::<Credential>(ID.as_str()).await?;
        Ok(credential
            .filter(|c| !c.access_token.is_empty())
            .map(|c| AccountIdentity {
                email: c.label,
                account_uuid: c.account_id,
                organization_uuid: c.organization_id,
            }))
    }

    async fn lend(&self, shared: &Shared, margin_secs: u64) -> Result<Option<LentCredential>> {
        if shared
            .store
            .load_section::<Credential>(ID.as_str())
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let mut credential = fresh_credential(shared, margin_secs, None).await?;
        credential.refresh_token = String::new();
        Ok(Some(LentCredential::new(
            &credential,
            Some(credential.expires_at),
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrypoint_labels_are_checked() {
        let check = |label: &str| Kind.validate(&serde_json::json!({"entrypoint": label}));
        for label in ["sdk-cli", "cli", "my.tool_2", "9a"] {
            assert!(check(label).is_ok(), "{label}");
        }
        for label in ["", "-cli", ".x", "a b", "a;b", "a\"b", "é"] {
            assert!(check(label).is_err(), "{label:?}");
        }
    }
}
