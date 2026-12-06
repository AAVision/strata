use serde::{Deserialize, Serialize};
use stratadb_evidence_sources::SourceError;

use crate::api::{Api, Identity};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogGroupInfo {
    pub name: String,
    pub arn: Option<String>,
    pub retention_days: Option<i32>,
    /// Compressed bytes stored (CloudWatch `storedBytes`).
    pub stored_bytes: Option<i64>,
    pub created_ms: Option<i64>,
    pub class: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Validation {
    pub region: String,
    pub identity: Option<Identity>,
    pub identity_error: Option<String>,
    pub can_list_log_groups: bool,
    pub list_error: Option<String>,
    pub sample_groups: Vec<String>,
}

/// Check credentials and the DescribeLogGroups permission. Read-only.
pub async fn validate(api: &Api) -> Validation {
    let (identity, identity_error) = match api.caller_identity().await {
        Ok(i) => (Some(i), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let (can_list, list_error, sample) = match api.describe_log_groups(None, 5, None).await {
        Ok(out) => (
            true,
            None,
            out.log_groups()
                .iter()
                .filter_map(|g| g.log_group_name().map(str::to_owned))
                .collect(),
        ),
        Err(e) => (false, Some(e.to_string()), vec![]),
    };
    Validation {
        region: api.region().to_owned(),
        identity,
        identity_error,
        can_list_log_groups: can_list,
        list_error,
        sample_groups: sample,
    }
}

/// List log groups (paginated, bounded by `max`).
pub async fn list_log_groups(
    api: &Api,
    pattern: Option<&str>,
    max: usize,
) -> Result<(Vec<LogGroupInfo>, bool), SourceError> {
    let mut out = Vec::new();
    let mut token = None;
    let max = max.clamp(1, 5_000);
    loop {
        let page = api.describe_log_groups(pattern, 50, token.take()).await?;
        for g in page.log_groups() {
            out.push(LogGroupInfo {
                name: g.log_group_name().unwrap_or_default().to_owned(),
                arn: g.arn().map(str::to_owned),
                retention_days: g.retention_in_days(),
                stored_bytes: g.stored_bytes(),
                created_ms: g.creation_time(),
                class: g.log_group_class().map(|c| c.as_str().to_owned()),
            });
            if out.len() >= max {
                return Ok((out, true));
            }
        }
        match page.next_token() {
            Some(t) if !t.is_empty() => token = Some(t.to_owned()),
            _ => return Ok((out, false)),
        }
    }
}
