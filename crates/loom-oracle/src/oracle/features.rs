use std::collections::{BTreeMap, HashSet};

use loom_oracle_proto::{Environment, Event, Feature, NamedFeature, OracleError, valid_name};

use super::codespaces::{MAX_SCRIPT, validate_script, validate_variables};
use super::{Oracle, bad_request, not_found};

pub(super) const MAX_FEATURES: usize = 32;
const ENVIRONMENT_SCRIPT: &str = "/root/loom-environment.sh";

pub(super) fn validate_feature_names(names: &[String]) -> Result<(), OracleError> {
    if names.len() > MAX_FEATURES {
        return Err(bad_request(format!(
            "an environment has up to {MAX_FEATURES} features"
        )));
    }
    let mut seen = HashSet::new();
    for name in names {
        if !valid_name(name) {
            return Err(bad_request(format!("{name:?} is not a feature name")));
        }
        if !seen.insert(name.as_str()) {
            return Err(bad_request(format!("the feature {name} is there twice")));
        }
    }
    Ok(())
}

fn write_file(path: &str, script: &str) -> String {
    let mut delimiter = "LOOM_SCRIPT_END".to_owned();
    while script.lines().any(|line| line == delimiter) {
        delimiter.push('_');
    }
    let newline = if script.ends_with('\n') { "" } else { "\n" };
    format!("cat > {path} <<'{delimiter}'\n{script}{newline}{delimiter}\n")
}

fn run_file(path: &str, what: &str) -> String {
    format!(
        "bash {path} || {{ code=$?; echo \"{what} failed with exit code $code\" >&2; exit \"$code\"; }}\n"
    )
}

fn compose(environment: &Environment, features: &[NamedFeature]) -> Environment {
    if environment.features.is_empty() {
        return environment.clone();
    }
    let mut variables = BTreeMap::new();
    let mut script = String::new();
    for feature in features {
        variables.extend(feature.feature.variables.clone());
        if let Some(body) = &feature.feature.setup_script {
            let path = format!("/root/loom-feature-{}.sh", feature.name);
            script.push_str(&write_file(&path, body));
            script.push_str(&run_file(
                &path,
                &format!("the setup script of the feature {}", feature.name),
            ));
        }
    }
    variables.extend(environment.variables.clone());
    if let Some(body) = &environment.setup_script {
        script.push_str(&write_file(ENVIRONMENT_SCRIPT, body));
        script.push_str(&run_file(
            ENVIRONMENT_SCRIPT,
            "the setup script of the environment",
        ));
    }
    Environment {
        base_image: environment.base_image.clone(),
        setup_script: (!script.is_empty()).then(|| format!("set -e\n{script}")),
        variables,
        features: Vec::new(),
    }
}

fn check_length(composed: &Environment, environment: &str) -> Result<(), OracleError> {
    if composed
        .setup_script
        .as_ref()
        .is_some_and(|script| script.len() > MAX_SCRIPT)
    {
        return Err(bad_request(format!(
            "the setup scripts of the environment{environment} and its features are longer than {MAX_SCRIPT} bytes"
        )));
    }
    Ok(())
}

impl Oracle {
    pub fn features(&self) -> Result<Vec<NamedFeature>, OracleError> {
        Ok(self
            .store
            .features()?
            .iter()
            .map(NamedFeature::from)
            .collect())
    }

    fn load_features(
        &self,
        names: &[String],
        changed: Option<&NamedFeature>,
    ) -> Result<Vec<NamedFeature>, OracleError> {
        names
            .iter()
            .map(|name| {
                if let Some(changed) = changed.filter(|f| &f.name == name) {
                    return Ok(changed.clone());
                }
                self.store
                    .feature_by_name(name)?
                    .map(|row| NamedFeature::from(&row))
                    .ok_or_else(|| not_found(format!("no feature has the name {name}")))
            })
            .collect()
    }

    pub(super) fn compose_environment(
        &self,
        environment: &Environment,
    ) -> Result<Environment, OracleError> {
        if environment.features.is_empty() {
            return Ok(environment.clone());
        }
        let features = self.load_features(&environment.features, None)?;
        let composed = compose(environment, &features);
        check_length(&composed, "")?;
        Ok(composed)
    }

    pub fn set_feature(
        &self,
        name: &str,
        feature: &Feature,
        by: Option<u64>,
    ) -> Result<NamedFeature, OracleError> {
        if !valid_name(name) {
            return Err(bad_request(format!(
                "{name:?} is not a feature name: use 1 to 40 lowercase letters, digits, and '-', and start with a letter"
            )));
        }
        validate_script(feature.setup_script.as_deref())?;
        validate_variables(&feature.variables)?;
        let changed = NamedFeature {
            name: name.to_owned(),
            feature: feature.clone(),
            created_at: 0,
            updated_at: 0,
        };
        for env in self.store.environments()? {
            if env.environment.features.iter().any(|f| f == name) {
                let features = self.load_features(&env.environment.features, Some(&changed))?;
                let composed = compose(&env.environment, &features);
                check_length(&composed, &format!(" {}", env.name))?;
            }
        }
        let row = self.store.set_feature(name, feature)?;
        self.audit(by, "feature_set", &format!("feature {name}"));
        let feature = NamedFeature::from(&row);
        self.emit(Event::FeatureChanged {
            feature: feature.clone(),
        });
        Ok(feature)
    }

    pub fn delete_feature(&self, name: &str, by: Option<u64>) -> Result<(), OracleError> {
        if !self.store.delete_feature(name)? {
            return Err(not_found(format!("no feature has the name {name}")));
        }
        self.audit(by, "feature_deleted", &format!("feature {name}"));
        self.emit(Event::FeatureRemoved {
            name: name.to_owned(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(name: &str, script: Option<&str>, variables: &[(&str, &str)]) -> NamedFeature {
        NamedFeature {
            name: name.to_owned(),
            feature: Feature {
                setup_script: script.map(str::to_owned),
                variables: variables
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                    .collect(),
            },
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn an_environment_without_features_does_not_change() {
        let environment = Environment {
            base_image: Some("images:debian/13".into()),
            setup_script: Some("apt-get update".into()),
            variables: BTreeMap::from([("A".into(), "1".into())]),
            features: Vec::new(),
        };
        assert_eq!(compose(&environment, &[]), environment);
    }

    #[test]
    fn features_run_in_order_before_the_environment_script() {
        let environment = Environment {
            base_image: Some("images:debian/13".into()),
            setup_script: Some("echo env".into()),
            variables: BTreeMap::from([("SHARED".into(), "env".into())]),
            features: vec!["rust".into(), "empty".into(), "zsh".into()],
        };
        let features = [
            feature(
                "rust",
                Some("echo rust\n"),
                &[("SHARED", "rust"), ("CARGO_HOME", "/opt/cargo")],
            ),
            feature("empty", None, &[("ONLY", "empty")]),
            feature("zsh", Some("echo zsh"), &[]),
        ];
        let composed = compose(&environment, &features);
        assert_eq!(composed.base_image, environment.base_image);
        assert!(composed.features.is_empty());
        assert_eq!(
            composed.variables,
            BTreeMap::from([
                ("CARGO_HOME".into(), "/opt/cargo".into()),
                ("ONLY".into(), "empty".into()),
                ("SHARED".into(), "env".into()),
            ])
        );
        let script = composed.setup_script.unwrap();
        let rust = script.find("echo rust").unwrap();
        let zsh = script.find("echo zsh").unwrap();
        let env = script.find("echo env").unwrap();
        assert!(script.starts_with("set -e\n"));
        assert!(rust < zsh && zsh < env);
        assert!(!script.contains("loom-feature-empty.sh"));
        assert!(script.contains("bash /root/loom-feature-rust.sh || "));
        assert!(script.contains("bash /root/loom-environment.sh || "));
    }

    #[test]
    fn a_script_cannot_end_the_file_early() {
        let environment = Environment {
            features: vec!["tricky".into()],
            ..Environment::default()
        };
        let body = "echo a\nLOOM_SCRIPT_END\nLOOM_SCRIPT_END_\necho b";
        let composed = compose(&environment, &[feature("tricky", Some(body), &[])]);
        let script = composed.setup_script.unwrap();
        assert!(script.contains("<<'LOOM_SCRIPT_END__'\n"));
        assert!(script.contains("echo b\nLOOM_SCRIPT_END__\n"));
    }

    #[test]
    fn feature_names_must_be_valid_and_unique() {
        assert!(validate_feature_names(&["rust".into(), "zsh".into()]).is_ok());
        assert!(validate_feature_names(&["Rust".into()]).is_err());
        assert!(validate_feature_names(&["rust".into(), "rust".into()]).is_err());
        let many: Vec<String> = (0..=MAX_FEATURES).map(|i| format!("f{i}")).collect();
        assert!(validate_feature_names(&many).is_err());
    }
}
