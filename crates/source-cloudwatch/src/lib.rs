//! Read-only AWS CloudWatch Logs adapter.
//!
//! * Credentials come from the standard AWS chain (profiles, SSO, env, IMDS),
//!   optionally with an assumed role. StrataDB stores no AWS secrets.
//! * Every AWS call goes through [`api::Api`], whose operations are an
//!   allow-list of read-only calls (enforced by a unit test).
//! * Historical queries use `FilterLogEvents` (no per-GB scan charge),
//!   Logs Insights is opt-in with a cost estimate first, and follow mode
//!   polls with an overlap window + event-id dedup so late events are not lost.
#![forbid(unsafe_code)]

pub mod api;
pub mod config;
pub mod cost;
pub mod discover;
pub mod error;
pub mod follow;
pub mod insights;
pub mod keys;
pub mod profiles;
pub mod query;

pub use config::{ClientOptions, CwSourceConfig};
pub use cost::{InsightsPricing, estimate_insights_cost};
pub use discover::{LogGroupInfo, Validation};
pub use follow::{FollowBatch, Follower};
pub use insights::{InsightsRequest, InsightsResult, InsightsStats};
pub use keys::{AwsKeys, KeysPreview};
pub use query::CloudWatchSource;
