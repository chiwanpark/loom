use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use loom_config::{AgentConfig, Dirs};
use loom_github::{
    ApiRequest, ApiResponse, Direct, GitHub, GitHubError, Transport, default_api_url,
    repository_path,
};
use loom_oracle_proto::{
    CheckResult, EnvironmentCheck, EnvironmentCheckResult, ErrorCode, Event, GhLogin,
    GitCredential, GitCredentialInput, GitProvider, GitProviderInput, GitProviderSetup, GitSetup,
    GitToken, GitTokenResult, HostCall, OracleError, Preset, ProviderEndpoint, ProviderRequest,
    ProviderRoute, Secret, valid_name,
};

use super::{Oracle, bad_request, not_found};
use crate::store::{CredentialCheck, CredentialRow, PresetRow, ProviderRow};

pub(super) const REACH_TTL: Duration = Duration::from_secs(600);
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PRESET: usize = 256 * 1024;
const MAX_TOKEN: usize = 1000;
const PRESET_HOME: &str = "/home/dev";
const GITHUB_HOST: &str = "github.com";
const TOKEN_USER: &str = "x-access-token";

pub(super) type ReachCache = HashMap<u64, HashMap<String, (Instant, Option<String>)>>;

fn unavailable(message: impl Into<String>) -> OracleError {
    OracleError::new(ErrorCode::Unavailable, message)
}

pub fn normalize_url(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split('/').next().unwrap_or_default();
    let valid = !host.is_empty()
        && url.len() <= 500
        && url.chars().all(|c| c.is_ascii_graphic())
        && !url.contains(['?', '#', '@', '\\'])
        && !rest.contains("//")
        && !rest.split('/').any(|part| part == "..");
    valid.then(|| url.to_owned())
}

fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':']).next().unwrap_or_default()
}

pub fn provider_path(web_url: &str, url: &str) -> Option<(String, String)> {
    loom_github::repository_of(web_url, url)
}

fn valid_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

fn rank(credential: &CredentialRow) -> u8 {
    match (&credential.owner, &credential.repository) {
        (Some(_), Some(_)) => 0,
        (Some(_), None) => 1,
        _ => 2,
    }
}

pub fn select_credential<'a>(
    credentials: &'a [CredentialRow],
    provider: u64,
    owner: &str,
    repository: &str,
) -> Option<&'a CredentialRow> {
    credentials
        .iter()
        .filter(|c| c.provider == provider)
        .filter(|c| match (&c.owner, &c.repository) {
            (Some(o), Some(r)) => {
                o.eq_ignore_ascii_case(owner) && r.eq_ignore_ascii_case(repository)
            }
            (Some(o), None) => o.eq_ignore_ascii_case(owner),
            _ => true,
        })
        .min_by_key(|c| rank(c))
}

pub(super) fn git_provider(row: &ProviderRow) -> GitProvider {
    GitProvider {
        name: row.name.clone(),
        web_url: row.web_url.clone(),
        api_url: row.api_url.clone(),
        git_name: row.git_name.clone(),
        git_email: row.git_email.clone(),
        route: row.route,
        created_at: row.created_at,
    }
}

pub(super) fn git_credential(row: &CredentialRow) -> GitCredential {
    GitCredential {
        name: row.name.clone(),
        provider: row.provider_name.clone(),
        owner: row.owner.clone(),
        repository: row.repository.clone(),
        login: row.login.clone(),
        expires_at: row.expires_at,
        checked_at: row.checked_at,
        check_error: row.check_error.clone(),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

pub(super) fn preset(row: &PresetRow) -> Preset {
    Preset {
        name: row.name.clone(),
        yaml: row.yaml.clone(),
        agents_md: row.agents_md.clone(),
        skills: row.skills.clone(),
        model_accounts: row
            .accounts
            .iter()
            .map(|(provider, _, name)| (provider.clone(), name.clone()))
            .collect(),
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

pub fn preset_dirs() -> Dirs {
    let home = std::path::PathBuf::from(PRESET_HOME);
    Dirs {
        config_home: home.join(".config"),
        data_home: home.join(".local/share"),
        state_home: home.join(".local/state"),
        runtime_dir: None,
        home,
    }
}

pub fn parse_preset(name: &str, yaml: &str) -> Result<AgentConfig, OracleError> {
    if yaml.len() > MAX_PRESET {
        return Err(bad_request(format!(
            "the YAML file of a preset has up to {MAX_PRESET} bytes"
        )));
    }
    AgentConfig::parse_preset(yaml, &format!("preset {name}"), &preset_dirs())
        .map_err(|err| bad_request(err.to_string()))
}

struct HostTransport {
    oracle: Arc<Oracle>,
    provider: String,
    api_url: String,
    token: Option<Secret>,
}

#[async_trait]
impl Transport for HostTransport {
    async fn send(&self, request: &ApiRequest) -> Result<ApiResponse, GitHubError> {
        let route = |message: String| GitHubError::Route(message);
        let host = self
            .oracle
            .host_for_provider(&self.provider, &self.api_url)
            .await
            .map_err(|err| route(err.message))?;
        let call = HostCall::ProviderRequest(Box::new(ProviderRequest {
            api_url: self.api_url.clone(),
            token: self.token.clone(),
            method: request.method.as_str().to_owned(),
            path: request.path.clone(),
            query: request.query.clone(),
            body: request.body.clone(),
        }));
        let value = self
            .oracle
            .call_host(host, call, PROVIDER_TIMEOUT)
            .await
            .map_err(|err| route(format!("the host cannot send the request: {err}")))?;
        serde_json::from_value(value).map_err(|err| GitHubError::Decode(err.to_string()))
    }
}

impl Oracle {
    fn lock_reach(&self) -> std::sync::MutexGuard<'_, ReachCache> {
        self.reach.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn host_reach(&self, host: u64) -> Vec<CheckResult> {
        let mut results: Vec<CheckResult> = self
            .lock_reach()
            .get(&host)
            .map(|providers| {
                providers
                    .iter()
                    .map(|(name, (_, error))| CheckResult {
                        name: name.clone(),
                        error: error.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        results.sort_by(|a, b| a.name.cmp(&b.name));
        results
    }

    fn forget_reach(&self, provider: &str) {
        for providers in self.lock_reach().values_mut() {
            providers.remove(provider);
        }
    }

    fn provider_row(&self, name: &str) -> Result<ProviderRow, OracleError> {
        self.store
            .provider_by_name(name)?
            .ok_or_else(|| not_found(format!("no Git provider has the name {name}")))
    }

    pub(super) async fn reach(
        &self,
        host: u64,
        providers: &[ProviderRow],
    ) -> Result<HashMap<String, Option<String>>, OracleError> {
        let mut results = HashMap::new();
        let mut missing = Vec::new();
        {
            let cache = self.lock_reach();
            for provider in providers {
                match cache.get(&host).and_then(|c| c.get(&provider.name)) {
                    Some((at, error)) if at.elapsed() < REACH_TTL => {
                        results.insert(provider.name.clone(), error.clone());
                    }
                    _ => missing.push(ProviderEndpoint {
                        name: provider.name.clone(),
                        api_url: provider.api_url.clone(),
                    }),
                }
            }
        }
        if missing.is_empty() {
            return Ok(results);
        }
        let value = self
            .call_host(
                host,
                HostCall::CheckEnvironment(EnvironmentCheck {
                    providers: missing.clone(),
                    directories: Vec::new(),
                }),
                CHECK_TIMEOUT,
            )
            .await?;
        let checked: EnvironmentCheckResult = serde_json::from_value(value).map_err(|err| {
            OracleError::new(
                ErrorCode::Internal,
                format!("the host sent a malformed check: {err}"),
            )
        })?;
        {
            let now = Instant::now();
            let mut cache = self.lock_reach();
            let entry = cache.entry(host).or_default();
            for endpoint in &missing {
                let error = checked
                    .providers
                    .iter()
                    .find(|r| r.name == endpoint.name)
                    .map_or_else(
                        || Some("the host did not check the provider".to_owned()),
                        |r| r.error.clone(),
                    );
                entry.insert(endpoint.name.clone(), (now, error.clone()));
                results.insert(endpoint.name.clone(), error);
            }
        }
        self.host_changed(host);
        Ok(results)
    }

    pub(super) fn refresh_reach(self: &Arc<Self>, host: u64) {
        let oracle = self.clone();
        tokio::spawn(async move {
            let providers = match oracle.store.providers() {
                Ok(providers) if !providers.is_empty() => providers,
                Ok(_) => return,
                Err(err) => {
                    tracing::error!(error = %err, "cannot read the Git providers");
                    return;
                }
            };
            if let Err(err) = oracle.reach(host, &providers).await {
                tracing::debug!(host, error = %err, "cannot check the reach of a host");
            }
        });
    }

    async fn host_for_provider(&self, provider: &str, api_url: &str) -> Result<u64, OracleError> {
        let mut hosts: Vec<u64> = self.lock_links().keys().copied().collect();
        hosts.sort_unstable();
        let row = ProviderRow {
            id: 0,
            name: provider.to_owned(),
            web_url: String::new(),
            api_url: api_url.to_owned(),
            git_name: None,
            git_email: None,
            route: ProviderRoute::Hosts,
            created_at: 0,
        };
        let fresh = |host: &u64| {
            self.lock_reach()
                .get(host)
                .and_then(|c| c.get(provider))
                .is_some_and(|(at, error)| error.is_none() && at.elapsed() < REACH_TTL)
        };
        if let Some(host) = hosts.iter().find(|host| fresh(host)) {
            return Ok(*host);
        }
        for host in hosts {
            if let Ok(results) = self.reach(host, std::slice::from_ref(&row)).await
                && results.get(provider).is_some_and(Option::is_none)
            {
                return Ok(host);
            }
        }
        Err(unavailable(format!(
            "no connected host reaches the Git provider {provider}"
        )))
    }

    fn github(self: &Arc<Self>, provider: &ProviderRow, token: Option<Secret>) -> GitHub {
        match provider.route {
            ProviderRoute::Hosts => GitHub::new(Arc::new(HostTransport {
                oracle: self.clone(),
                provider: provider.name.clone(),
                api_url: provider.api_url.clone(),
                token,
            })),
            _ => GitHub::new(Arc::new(Direct::new(
                self.http.clone(),
                &provider.api_url,
                token.map(|t| t.expose().to_owned()),
            ))),
        }
    }

    fn token(&self, credential: &CredentialRow) -> Result<Secret, OracleError> {
        Ok(Secret::new(
            self.store.credential_token(credential.id)?.as_str(),
        ))
    }

    fn git_changed(&self) {
        self.emit(Event::GitChanged {
            environments: Vec::new(),
        });
    }

    fn credential_changed(&self, id: u64) -> Result<(), OracleError> {
        let environments = self.store.environments_with_credential(id)?;
        if !environments.is_empty() {
            self.emit(Event::GitChanged { environments });
        }
        Ok(())
    }

    pub fn git_providers(&self) -> Result<Vec<GitProvider>, OracleError> {
        Ok(self.store.providers()?.iter().map(git_provider).collect())
    }

    pub fn set_git_provider(
        self: &Arc<Self>,
        input: &GitProviderInput,
        by: Option<u64>,
    ) -> Result<GitProvider, OracleError> {
        let name = &input.name;
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a provider name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        let web_url = normalize_url(&input.web_url).ok_or_else(|| {
            bad_request(format!(
                "{:?} is not an HTTPS URL of a server",
                input.web_url
            ))
        })?;
        let api_url = match &input.api_url {
            Some(url) => normalize_url(url)
                .ok_or_else(|| bad_request(format!("{url:?} is not an HTTPS URL of an API")))?,
            None => default_api_url(&web_url),
        };
        if let Some(git_name) = &input.git_name
            && !valid_text(git_name, 100)
        {
            return Err(bad_request("the Git name is one line of up to 100 bytes"));
        }
        if let Some(email) = &input.git_email
            && (!valid_text(email, 200) || !email.contains('@') || email.contains(' '))
        {
            return Err(bad_request(format!("{email:?} is not an email address")));
        }
        if input.route == ProviderRoute::Unknown {
            return Err(bad_request("the route is direct or hosts"));
        }
        let old = self.store.provider_by_name(name)?;
        let row = self.store.put_provider(&ProviderRow {
            id: 0,
            name: name.clone(),
            web_url,
            api_url,
            git_name: input.git_name.clone(),
            git_email: input.git_email.clone(),
            route: input.route,
            created_at: 0,
        })?;
        if old.as_ref().is_none_or(|old| old.api_url != row.api_url) {
            self.forget_reach(name);
            let hosts: Vec<u64> = self.lock_links().keys().copied().collect();
            for host in hosts {
                self.refresh_reach(host);
            }
        }
        self.audit(by, "git_provider_set", &format!("provider {name}"));
        let provider = git_provider(&row);
        self.emit(Event::GitProviderChanged {
            provider: provider.clone(),
        });
        self.git_changed();
        Ok(provider)
    }

    pub fn delete_git_provider(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_provider(name)? {
            return Err(not_found(format!("no Git provider has the name {name}")));
        }
        self.forget_reach(name);
        self.audit(by, "git_provider_deleted", &format!("provider {name}"));
        self.emit(Event::GitProviderRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub fn git_credentials(&self) -> Result<Vec<GitCredential>, OracleError> {
        Ok(self
            .store
            .credentials()?
            .iter()
            .map(git_credential)
            .collect())
    }

    pub async fn set_git_credential(
        self: &Arc<Self>,
        input: GitCredentialInput,
        by: Option<u64>,
    ) -> Result<GitCredential, OracleError> {
        let name = &input.name;
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a credential name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        let provider = self.provider_row(&input.provider)?;
        match (&input.owner, &input.repository) {
            (None, Some(_)) => {
                return Err(bad_request(
                    "a credential for a repository also needs its owner",
                ));
            }
            (Some(owner), repository) => {
                let path = format!("{owner}/{}", repository.as_deref().unwrap_or("x"));
                if repository_path(&path).is_none() {
                    return Err(bad_request(format!(
                        "{path:?} is not an owner and a repository of GitHub"
                    )));
                }
            }
            (None, None) => {}
        }
        if let Some(token) = &input.token {
            let token = token.expose();
            if token.is_empty()
                || token.len() > MAX_TOKEN
                || !token.chars().all(|c| c.is_ascii_graphic())
            {
                return Err(bad_request(format!(
                    "a token is 1 to {MAX_TOKEN} printable ASCII characters"
                )));
            }
        }
        let row = self.store.put_credential(
            name,
            provider.id,
            input.owner.as_deref(),
            input.repository.as_deref(),
            input.token.as_ref().map(Secret::expose),
        )?;
        self.audit(
            by,
            "git_credential_set",
            &format!(
                "credential {name} for {} ({}){}",
                provider.name,
                git_credential(&row).scope(),
                if input.token.is_some() {
                    " with a new token"
                } else {
                    ""
                }
            ),
        );
        if row.checked_at.is_none() {
            return self.check_git_credential(name).await;
        }
        self.credential_changed(row.id)?;
        let credential = git_credential(&row);
        self.emit(Event::GitCredentialChanged {
            credential: credential.clone(),
        });
        Ok(credential)
    }

    pub async fn check_git_credential(
        self: &Arc<Self>,
        name: &str,
    ) -> Result<GitCredential, OracleError> {
        let row = self
            .store
            .credential_by_name(name)?
            .ok_or_else(|| not_found(format!("no Git credential has the name {name}")))?;
        let provider = self.provider_row(&row.provider_name)?;
        let github = self.github(&provider, Some(self.token(&row)?));
        let check = match github.user().await {
            Ok(user) => CredentialCheck {
                login: Some(user.login),
                user_id: Some(user.id),
                expires_at: user.expires_at,
                error: None,
            },
            Err(err) => CredentialCheck {
                login: row.login.clone(),
                user_id: row.user_id,
                expires_at: row.expires_at,
                error: Some(err.to_string()),
            },
        };
        self.store.set_credential_check(row.id, &check)?;
        let row = self
            .store
            .credential_by_name(name)?
            .ok_or_else(|| not_found(format!("no Git credential has the name {name}")))?;
        self.credential_changed(row.id)?;
        let credential = git_credential(&row);
        self.emit(Event::GitCredentialChanged {
            credential: credential.clone(),
        });
        Ok(credential)
    }

    pub fn delete_git_credential(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_credential(name)? {
            return Err(not_found(format!("no Git credential has the name {name}")));
        }
        self.audit(by, "git_credential_deleted", &format!("credential {name}"));
        self.emit(Event::GitCredentialRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub fn presets(&self) -> Result<Vec<Preset>, OracleError> {
        Ok(self.store.presets()?.iter().map(preset).collect())
    }

    pub(super) fn resolve_environment_credentials(
        &self,
        name: &str,
        names: &[String],
    ) -> Result<Vec<CredentialRow>, OracleError> {
        let mut credentials = Vec::<CredentialRow>::new();
        for credential in names {
            let row = self.store.credential_by_name(credential)?.ok_or_else(|| {
                bad_request(format!(
                    "environment {name}: no Git credential has the name {credential:?}"
                ))
            })?;
            if credentials.iter().any(|other| other.id == row.id) {
                return Err(bad_request(format!(
                    "environment {name}: Git credential {credential:?} is listed twice"
                )));
            }
            if let Some(other) = credentials
                .iter()
                .find(|other| other.provider == row.provider)
            {
                return Err(bad_request(format!(
                    "environment {name}: the Git credentials {} and {credential} are both for the Git provider {}; select one",
                    other.name, row.provider_name
                )));
            }
            credentials.push(row);
        }
        Ok(credentials)
    }

    pub fn delete_preset(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_preset(name)? {
            return Err(not_found(format!("no preset has the name {name}")));
        }
        self.audit(by, "preset_deleted", &format!("preset {name}"));
        self.emit(Event::PresetRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }

    pub(super) fn preset_by_name(&self, name: &str) -> Result<PresetRow, OracleError> {
        self.store
            .preset_by_name(name)?
            .ok_or_else(|| not_found(format!("no preset has the name {name}")))
    }

    pub(super) fn credential_providers(
        &self,
        credentials: &[String],
    ) -> Result<Vec<ProviderRow>, OracleError> {
        let mut rows: Vec<ProviderRow> = Vec::new();
        for name in credentials {
            let Some(credential) = self.store.credential_by_name(name)? else {
                continue;
            };
            if !rows.iter().any(|row| row.id == credential.provider) {
                rows.push(self.provider_row(&credential.provider_name)?);
            }
        }
        Ok(rows)
    }

    pub(super) async fn check_reach(
        &self,
        host: u64,
        host_name: &str,
        providers: &[ProviderRow],
        required: bool,
    ) -> Result<(), OracleError> {
        if providers.is_empty() {
            return Ok(());
        }
        if !self.host_connected(host) {
            return if required {
                Err(unavailable(format!(
                    "the host {host_name} is not connected"
                )))
            } else {
                Ok(())
            };
        }
        let results = match self.reach(host, providers).await {
            Ok(results) => results,
            Err(err) if err.code == ErrorCode::UnknownCommand => {
                return Err(unavailable(format!(
                    "the host {host_name} cannot check the Git providers; update loom-host"
                )));
            }
            Err(err) => return Err(err),
        };
        for provider in providers {
            if let Some(Some(error)) = results.get(&provider.name) {
                return Err(unavailable(format!(
                    "the host {host_name} cannot reach the Git provider {}: {error}",
                    provider.name
                )));
            }
        }
        Ok(())
    }

    pub(super) fn credential_warnings(
        &self,
        credentials: &[CredentialRow],
    ) -> Result<Vec<String>, OracleError> {
        let mut warnings = Vec::new();
        for credential in credentials {
            let provider = self.provider_row(&credential.provider_name)?;
            if identity(&provider, Some(credential)).1.is_none() {
                warnings.push(format!(
                    "the Git provider {} has no Git email; set one, or commits to its repositories fail",
                    provider.name
                ));
            }
        }
        Ok(warnings)
    }

    pub(super) fn git_setup(&self, environment: u64) -> Result<GitSetup, OracleError> {
        let all = self.store.providers()?;
        let credentials = self.store.environment_credentials(environment)?;
        let mut setup = GitSetup::default();
        for credential in &credentials {
            let Some(provider) = all.iter().find(|p| p.id == credential.provider) else {
                continue;
            };
            if setup.providers.iter().any(|p| p.name == provider.name) {
                continue;
            }
            let (git_name, git_email) = identity(provider, Some(credential));
            let gh = Some(GhLogin {
                user: credential
                    .login
                    .clone()
                    .unwrap_or_else(|| TOKEN_USER.to_owned()),
                token: self.token(credential)?,
            });
            setup.providers.push(GitProviderSetup {
                name: provider.name.clone(),
                web_url: provider.web_url.clone(),
                api_url: provider.api_url.clone(),
                git_name,
                git_email,
                credentials: true,
                gh,
            });
        }
        Ok(setup)
    }

    pub fn git_token(&self, peer: u64, url: &str) -> Result<GitTokenResult, OracleError> {
        let row = self.codespace_of_peer(peer)?;
        let Some(url) = normalize_url(url) else {
            return Err(bad_request(format!("{url:?} is not an HTTPS URL")));
        };
        let providers = self.store.providers()?;
        let found = providers
            .iter()
            .find_map(|p| provider_path(&p.web_url, &url).map(|path| (p, path)));
        let Some((provider, (owner, repository))) = found else {
            return Ok(GitTokenResult { token: None });
        };
        let credentials = self.store.environment_credentials(row.environment)?;
        let Some(credential) = select_credential(&credentials, provider.id, &owner, &repository)
        else {
            return Ok(GitTokenResult { token: None });
        };
        tracing::debug!(codespace = %row.id, credential = %credential.name, %owner, %repository, "gave a Git token");
        Ok(GitTokenResult {
            token: Some(GitToken {
                username: credential
                    .login
                    .clone()
                    .unwrap_or_else(|| TOKEN_USER.to_owned()),
                password: self.token(credential)?,
                expires_at: credential.expires_at,
            }),
        })
    }
}

fn identity(
    provider: &ProviderRow,
    credential: Option<&CredentialRow>,
) -> (Option<String>, Option<String>) {
    let name = provider
        .git_name
        .clone()
        .or_else(|| credential.and_then(|c| c.login.clone()));
    let email = provider.git_email.clone().or_else(|| {
        let credential = credential?;
        let host = url_host(&provider.web_url);
        let login = credential.login.as_deref()?;
        let id = credential.user_id?;
        host.eq_ignore_ascii_case(GITHUB_HOST)
            .then(|| format!("{id}+{login}@users.noreply.{GITHUB_HOST}"))
    });
    (name, email)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(id: u64, name: &str, web_url: &str) -> ProviderRow {
        ProviderRow {
            id,
            name: name.into(),
            web_url: web_url.into(),
            api_url: default_api_url(web_url),
            git_name: None,
            git_email: None,
            route: ProviderRoute::Direct,
            created_at: 0,
        }
    }

    fn credential(
        id: u64,
        provider: u64,
        owner: Option<&str>,
        repository: Option<&str>,
    ) -> CredentialRow {
        CredentialRow {
            id,
            name: format!("c{id}"),
            provider,
            provider_name: "p".into(),
            owner: owner.map(str::to_owned),
            repository: repository.map(str::to_owned),
            login: None,
            user_id: None,
            expires_at: None,
            checked_at: None,
            check_error: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn urls_are_normalized_and_checked() {
        assert_eq!(
            normalize_url(" https://ghe.example.com/ ").as_deref(),
            Some("https://ghe.example.com")
        );
        for bad in [
            "ftp://x",
            "https://",
            "https://user:pw@x/a",
            "https://x/a?b",
            "https://x/../y",
            "https://x//y",
        ] {
            assert_eq!(normalize_url(bad), None, "{bad}");
        }
        assert_eq!(
            provider_path("https://github.com", "https://GitHub.com/Acme/Server.git"),
            Some(("Acme".into(), "Server".into()))
        );
        assert_eq!(
            provider_path("https://github.com", "https://github.community/a/b"),
            None
        );
    }

    #[test]
    fn the_smallest_matching_scope_wins() {
        let credentials = [
            credential(1, 1, None, None),
            credential(2, 1, Some("acme"), None),
            credential(3, 1, Some("acme"), Some("server")),
            credential(4, 2, None, None),
            credential(5, 1, None, None),
        ];
        let pick = |owner: &str, repository: &str| {
            select_credential(&credentials, 1, owner, repository).map(|c| c.id)
        };
        assert_eq!(pick("acme", "server"), Some(3));
        assert_eq!(pick("ACME", "Server"), Some(3));
        assert_eq!(pick("acme", "client"), Some(2));
        assert_eq!(pick("other", "x"), Some(1));
        assert_eq!(select_credential(&credentials, 3, "a", "b"), None);
    }

    #[test]
    fn the_identity_comes_from_the_provider_or_the_login() {
        let github = provider(1, "github", "https://github.com");
        let mut known = credential(1, 1, None, None);
        known.login = Some("octocat".into());
        known.user_id = Some(583231);
        assert_eq!(
            identity(&github, Some(&known)),
            (
                Some("octocat".into()),
                Some("583231+octocat@users.noreply.github.com".into())
            )
        );
        let ghe = ProviderRow {
            git_name: Some("Me".into()),
            ..provider(1, "ghe", "https://ghe.example.com")
        };
        assert_eq!(identity(&ghe, Some(&known)), (Some("Me".into()), None));
        assert_eq!(identity(&github, None), (None, None));
    }

    #[test]
    fn presets_are_agent_files_with_credentials() {
        let config = parse_preset("work", "git:\n  credentials: [ghe-work]\n").unwrap();
        assert_eq!(config.git.credentials, vec!["ghe-work".to_owned()]);
        assert!(parse_preset("work", "git:\n  tokens: []\n").is_err());
        assert!(parse_preset("work", &"#".repeat(MAX_PRESET + 1)).is_err());
        assert!(parse_preset("work", "skills:\n  paths: [x]\n").is_ok());
    }
}
