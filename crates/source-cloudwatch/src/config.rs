use std::time::Duration;

use aws_config::retry::RetryConfig;
use aws_config::timeout::TimeoutConfig;
use aws_config::{BehaviorVersion, Region};
use aws_credential_types::provider::SharedCredentialsProvider;
use serde::{Deserialize, Serialize};

use crate::api::Api;

/// A saved CloudWatch source. Contains no secrets: only where to look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CwSourceConfig {
    pub name: String,
    /// AWS profile from ~/.aws/config; `None` = default credential chain.
    pub profile: Option<String>,
    pub region: String,
    /// Optional role to assume (read-only role recommended).
    pub role_arn: Option<String>,
    /// Where credentials come from. Pasted keys live in the OS keychain (or in
    /// memory for the session), never in this config.
    #[serde(default)]
    pub credentials: CredentialMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialMode {
    /// Standard AWS chain: profile, SSO, environment variables, instance role.
    #[default]
    Chain,
    /// Access keys pasted by the user.
    PastedKeys,
}

/// How to build the AWS clients.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub max_attempts: u32,
    /// Adaptive retry (client-side rate limiting after throttles). Standard retry if false.
    pub adaptive_retry: bool,
    pub initial_backoff: Duration,
    pub operation_timeout: Duration,
    /// Testing only: point the clients at a local mock server.
    pub endpoint_url: Option<String>,
    /// Testing only: fixed fake credentials (never used with real AWS).
    pub static_test_credentials: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            adaptive_retry: true,
            initial_backoff: Duration::from_millis(500),
            operation_timeout: Duration::from_secs(60),
            endpoint_url: None,
            static_test_credentials: false,
        }
    }
}

/// `STRATADB_CW_ENDPOINT` redirects all CloudWatch calls to a local mock
/// (`stratadb-cw-mock`) with fake credentials. Only loopback URLs are honoured.
pub fn mock_endpoint_from_env() -> Option<String> {
    let v = std::env::var("STRATADB_CW_ENDPOINT").ok()?;
    let ok = v.starts_with("http://127.0.0.1:")
        || v.starts_with("http://localhost:")
        || v.starts_with("http://[::1]:");
    ok.then_some(v)
}

/// Default options, pointed at the mock if `STRATADB_CW_ENDPOINT` is set.
pub fn options_from_env() -> ClientOptions {
    match mock_endpoint_from_env() {
        Some(url) => ClientOptions {
            endpoint_url: Some(url),
            static_test_credentials: true,
            ..ClientOptions::default()
        },
        None => ClientOptions::default(),
    }
}

pub fn validate_config(cfg: &CwSourceConfig) -> Result<(), String> {
    let region_ok = !cfg.region.is_empty()
        && cfg.region.len() <= 32
        && cfg
            .region
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !region_ok {
        return Err(format!("'{}' is not a valid AWS region name", cfg.region));
    }
    if let Some(r) = &cfg.role_arn
        && (!r.starts_with("arn:aws") || !r.contains(":role/"))
    {
        return Err("role ARN must look like arn:aws:iam::123456789012:role/Name".into());
    }
    if let Some(p) = &cfg.profile
        && (p.is_empty() || p.len() > 128 || p.chars().any(char::is_whitespace))
    {
        return Err("profile name is invalid".into());
    }
    Ok(())
}

/// Build the read-only API wrapper for a source.
pub async fn connect(cfg: &CwSourceConfig, opts: &ClientOptions) -> Result<Api, String> {
    connect_with_keys(cfg, opts, None).await
}

/// Like [`connect`], using pasted access keys instead of the credential chain.
pub async fn connect_with_keys(
    cfg: &CwSourceConfig,
    opts: &ClientOptions,
    keys: Option<&crate::keys::AwsKeys>,
) -> Result<Api, String> {
    validate_config(cfg)?;
    let base_retry = if opts.adaptive_retry {
        RetryConfig::adaptive()
    } else {
        RetryConfig::standard()
    };
    let retry = base_retry
        .with_max_attempts(opts.max_attempts.max(1))
        .with_initial_backoff(opts.initial_backoff);
    let mut loader = aws_config::defaults(BehaviorVersion::latest())
        .region(Region::new(cfg.region.clone()))
        .retry_config(retry)
        .timeout_config(
            TimeoutConfig::builder()
                .operation_timeout(opts.operation_timeout)
                .build(),
        );
    if let Some(p) = &cfg.profile {
        loader = loader.profile_name(p);
    }
    if let (Some(k), false) = (keys, opts.static_test_credentials) {
        use secrecy::ExposeSecret;
        loader = loader.credentials_provider(aws_credential_types::Credentials::new(
            k.access_key_id.clone(),
            k.secret_access_key.expose_secret().to_owned(),
            k.session_token
                .as_ref()
                .map(|t| t.expose_secret().to_owned()),
            None,
            "stratadb-pasted-keys",
        ));
    } else if cfg.credentials == CredentialMode::PastedKeys && !opts.static_test_credentials {
        return Err(
            "this source uses pasted access keys, but none are available; paste them again".into(),
        );
    }
    if let Some(url) = &opts.endpoint_url {
        loader = loader.endpoint_url(url);
    }
    if opts.static_test_credentials {
        loader = loader.credentials_provider(aws_credential_types::Credentials::new(
            "AKIDTESTONLY",
            "test-secret",
            None,
            None,
            "stratadb-test",
        ));
    }
    let mut sdk = loader.load().await;
    if let Some(role) = &cfg.role_arn {
        let provider = aws_config::sts::AssumeRoleProvider::builder(role)
            .session_name("stratadb-readonly")
            .configure(&sdk)
            .build()
            .await;
        sdk = sdk
            .to_builder()
            .credentials_provider(SharedCredentialsProvider::new(provider))
            .build();
    }
    Ok(Api::new(&sdk, cfg.region.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(region: &str, role: Option<&str>) -> CwSourceConfig {
        CwSourceConfig {
            name: "x".into(),
            profile: None,
            region: region.into(),
            role_arn: role.map(Into::into),
            credentials: CredentialMode::Chain,
        }
    }

    #[test]
    fn validation() {
        assert!(validate_config(&cfg("eu-west-1", None)).is_ok());
        assert!(validate_config(&cfg("EU WEST", None)).is_err());
        assert!(
            validate_config(&cfg(
                "us-east-1",
                Some("arn:aws:iam::123456789012:role/ReadLogs")
            ))
            .is_ok()
        );
        assert!(validate_config(&cfg("us-east-1", Some("not-an-arn"))).is_err());
    }
}
