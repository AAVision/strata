use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ConnectorError;

/// Hard upper bound on pool size: the tool must never be able to flood production.
pub const MAX_POOL_SIZE: u32 = 8;

/// TLS mode, mirroring libpq's `sslmode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    Disable,
    Allow,
    #[default]
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
}

impl std::str::FromStr for SslMode {
    type Err = ConnectorError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "disable" => SslMode::Disable,
            "allow" => SslMode::Allow,
            "prefer" => SslMode::Prefer,
            "require" => SslMode::Require,
            "verify-ca" => SslMode::VerifyCa,
            "verify-full" => SslMode::VerifyFull,
            other => return Err(ConnectorError::Config(format!("unknown sslmode: {other}"))),
        })
    }
}

impl SslMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SslMode::Disable => "disable",
            SslMode::Allow => "allow",
            SslMode::Prefer => "prefer",
            SslMode::Require => "require",
            SslMode::VerifyCa => "verify-ca",
            SslMode::VerifyFull => "verify-full",
        }
    }
}

/// Where to connect. Contains no secrets: passwords are passed separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub dbname: String,
    pub user: String,
    #[serde(default)]
    pub sslmode: SslMode,
    #[serde(default)]
    pub ssl_root_cert: Option<String>,
}

/// Session safety limits applied to every connection and every transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionLimits {
    pub statement_timeout: Duration,
    pub lock_timeout: Duration,
    pub idle_in_transaction_timeout: Duration,
    pub max_connections: u32,
    pub acquire_timeout: Duration,
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self {
            statement_timeout: Duration::from_secs(30),
            lock_timeout: Duration::from_secs(2),
            idle_in_transaction_timeout: Duration::from_secs(10),
            max_connections: 2,
            acquire_timeout: Duration::from_secs(30),
        }
    }
}

impl SessionLimits {
    /// Reject settings that would disable a safety layer.
    pub fn validate(&self) -> Result<(), ConnectorError> {
        let nonzero = |d: Duration, name: &str| {
            if d.is_zero() {
                Err(ConnectorError::Config(format!(
                    "{name} must be > 0 (0 disables it in PostgreSQL)"
                )))
            } else {
                Ok(())
            }
        };
        nonzero(self.statement_timeout, "statement_timeout")?;
        nonzero(self.lock_timeout, "lock_timeout")?;
        nonzero(
            self.idle_in_transaction_timeout,
            "idle_in_transaction_timeout",
        )?;
        if self.max_connections == 0 || self.max_connections > MAX_POOL_SIZE {
            return Err(ConnectorError::Config(format!(
                "max_connections must be between 1 and {MAX_POOL_SIZE}"
            )));
        }
        Ok(())
    }

    pub(crate) fn statement_timeout_ms(&self) -> u128 {
        self.statement_timeout.as_millis()
    }
    pub(crate) fn lock_timeout_ms(&self) -> u128 {
        self.lock_timeout.as_millis()
    }
    pub(crate) fn idle_timeout_ms(&self) -> u128 {
        self.idle_in_transaction_timeout.as_millis()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_limits_are_valid() {
        SessionLimits::default().validate().expect("defaults valid");
    }

    #[test]
    fn zero_timeouts_and_big_pools_rejected() {
        let d = SessionLimits::default;
        let bad = [
            SessionLimits {
                statement_timeout: Duration::ZERO,
                ..d()
            },
            SessionLimits {
                lock_timeout: Duration::ZERO,
                ..d()
            },
            SessionLimits {
                idle_in_transaction_timeout: Duration::ZERO,
                ..d()
            },
            SessionLimits {
                max_connections: MAX_POOL_SIZE + 1,
                ..d()
            },
            SessionLimits {
                max_connections: 0,
                ..d()
            },
        ];
        for l in bad {
            assert!(l.validate().is_err(), "{l:?}");
        }
    }

    #[test]
    fn sslmode_parse() {
        assert_eq!(
            "verify-full".parse::<SslMode>().expect("ok"),
            SslMode::VerifyFull
        );
        assert!("bogus".parse::<SslMode>().is_err());
    }
}
