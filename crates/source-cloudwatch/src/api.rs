//! The ONLY place that talks to AWS. Every method here is a read-only call.
//! `tests::only_read_only_operations` fails if another operation is added.

use aws_sdk_cloudwatchlogs::operation::describe_log_groups::DescribeLogGroupsOutput;
use aws_sdk_cloudwatchlogs::operation::filter_log_events::FilterLogEventsOutput;
use aws_sdk_cloudwatchlogs::operation::get_query_results::GetQueryResultsOutput;
use stratadb_evidence_sources::SourceError;

use crate::error::map_err;

/// Read-only CloudWatch Logs + STS client.
#[derive(Debug, Clone)]
pub struct Api {
    logs: aws_sdk_cloudwatchlogs::Client,
    sts: aws_sdk_sts::Client,
    region: String,
}

/// Identity of the credentials in use.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Identity {
    pub account: String,
    pub arn: String,
}

impl Api {
    pub fn new(sdk: &aws_config::SdkConfig, region: String) -> Self {
        Self {
            logs: aws_sdk_cloudwatchlogs::Client::new(sdk),
            sts: aws_sdk_sts::Client::new(sdk),
            region,
        }
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    /// sts:GetCallerIdentity (needs no IAM permission).
    pub async fn caller_identity(&self) -> Result<Identity, SourceError> {
        let out = self
            .sts
            .get_caller_identity()
            .send()
            .await
            .map_err(map_err)?;
        Ok(Identity {
            account: out.account().unwrap_or_default().to_owned(),
            arn: out.arn().unwrap_or_default().to_owned(),
        })
    }

    /// logs:DescribeLogGroups. `pattern` is a case-insensitive substring.
    pub async fn describe_log_groups(
        &self,
        pattern: Option<&str>,
        limit: i32,
        next_token: Option<String>,
    ) -> Result<DescribeLogGroupsOutput, SourceError> {
        let mut req = self.logs.describe_log_groups().limit(limit.clamp(1, 50));
        if let Some(p) = pattern.filter(|p| !p.is_empty()) {
            req = req.log_group_name_pattern(p);
        }
        if let Some(t) = next_token {
            req = req.next_token(t);
        }
        req.send().await.map_err(map_err)
    }

    /// logs:FilterLogEvents for one log group. Never sets `unmask`
    /// (data-protection masking stays in place).
    pub async fn filter_log_events(
        &self,
        group: &str,
        start_ms: i64,
        end_ms: i64,
        pattern: Option<&str>,
        limit: i32,
        next_token: Option<String>,
    ) -> Result<FilterLogEventsOutput, SourceError> {
        let mut req = self
            .logs
            .filter_log_events()
            .log_group_identifier(group)
            .start_time(start_ms)
            .end_time(end_ms)
            .limit(limit.clamp(1, 10_000));
        if let Some(p) = pattern.filter(|p| !p.trim().is_empty()) {
            req = req.filter_pattern(p);
        }
        if let Some(t) = next_token {
            req = req.next_token(t);
        }
        req.send().await.map_err(map_err)
    }

    /// logs:StartQuery (Logs Insights). Billed per GB scanned: callers must show a cost estimate first.
    pub async fn start_query(
        &self,
        groups: &[String],
        start_s: i64,
        end_s: i64,
        query: &str,
        limit: i32,
    ) -> Result<String, SourceError> {
        let mut req = self
            .logs
            .start_query()
            .start_time(start_s)
            .end_time(end_s)
            .query_string(query)
            .limit(limit.clamp(1, 10_000));
        for g in groups {
            req = req.log_group_identifiers(g);
        }
        let out = req.send().await.map_err(map_err)?;
        out.query_id()
            .map(str::to_owned)
            .ok_or_else(|| SourceError::Service("StartQuery returned no query id".into()))
    }

    /// logs:GetQueryResults.
    pub async fn get_query_results(
        &self,
        query_id: &str,
    ) -> Result<GetQueryResultsOutput, SourceError> {
        self.logs
            .get_query_results()
            .query_id(query_id)
            .send()
            .await
            .map_err(map_err)
    }

    /// logs:StopQuery: stops StrataDB's own query only (cancel / limit reached).
    pub async fn stop_query(&self, query_id: &str) -> Result<(), SourceError> {
        self.logs
            .stop_query()
            .query_id(query_id)
            .send()
            .await
            .map_err(map_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// The AWS operations this crate may call. Anything else is a review-blocking change.
    const ALLOWED: &[&str] = &[
        "get_caller_identity",
        "describe_log_groups",
        "filter_log_events",
        "start_query",
        "get_query_results",
        "stop_query",
    ];

    #[test]
    fn only_read_only_operations() {
        let src = include_str!("api.rs");
        let body = src.split("#[cfg(test)]").next().unwrap_or(src);
        for marker in ["self.logs.", "self.sts."] {
            for (i, _) in body.match_indices(marker) {
                let rest = &body[i + marker.len()..];
                let op: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                assert!(
                    ALLOWED.contains(&op.as_str()),
                    "operation '{op}' is not on the read-only allow-list"
                );
            }
        }
    }

    #[test]
    fn no_other_module_uses_the_sdk_clients() {
        for (name, src) in [
            ("query.rs", include_str!("query.rs")),
            ("discover.rs", include_str!("discover.rs")),
            ("insights.rs", include_str!("insights.rs")),
            ("follow.rs", include_str!("follow.rs")),
            ("cost.rs", include_str!("cost.rs")),
        ] {
            assert!(
                !src.contains("aws_sdk_cloudwatchlogs::Client"),
                "{name} must go through Api"
            );
            assert!(!src.contains(".send()"), "{name} must go through Api");
        }
    }
}
