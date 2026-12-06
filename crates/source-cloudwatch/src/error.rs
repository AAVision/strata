use aws_sdk_cloudwatchlogs::error::{ProvideErrorMetadata, SdkError};
use stratadb_evidence_sources::SourceError;

/// Map any SDK error to a [`SourceError`] with an actionable message. Never includes credentials.
pub fn map_err<E, R>(e: SdkError<E, R>) -> SourceError
where
    E: ProvideErrorMetadata + std::error::Error + 'static,
    R: std::fmt::Debug,
{
    let code = e.code().map(str::to_owned);
    let message = e.message().map(str::to_owned);
    match code.as_deref() {
        Some("AccessDeniedException" | "AccessDenied" | "UnauthorizedOperation") => {
            SourceError::AccessDenied(message.unwrap_or_else(|| {
                "the credentials lack a required read permission (see TESTING.md §5.1)".into()
            }))
        }
        Some(
            "ThrottlingException"
            | "Throttling"
            | "LimitExceededException"
            | "TooManyRequestsException",
        ) => SourceError::Throttled(message.unwrap_or_else(|| "rate exceeded".into())),
        Some("ResourceNotFoundException") => {
            SourceError::NotFound(message.unwrap_or_else(|| "log group not found".into()))
        }
        Some("InvalidParameterException" | "MalformedQueryException" | "ValidationException") => {
            SourceError::Invalid(message.unwrap_or_default())
        }
        Some(
            "ExpiredToken"
            | "ExpiredTokenException"
            | "InvalidClientTokenId"
            | "UnrecognizedClientException"
            | "InvalidSignatureException",
        ) => SourceError::Credentials(format!(
            "{} (for SSO profiles, run `aws sso login --profile <name>`)",
            message.unwrap_or_else(|| "credentials were rejected or have expired".into())
        )),
        Some(other) => SourceError::Service(format!("{other}: {}", message.unwrap_or_default())),
        None => {
            // Dispatch/construction failures: no credentials, no network, bad endpoint.
            let text = aws_smithy_display(&e);
            if text.contains("credentials") || text.contains("Credentials") {
                SourceError::Credentials(format!(
                    "no usable AWS credentials ({text}). Check the profile, run `aws sso login`, or set AWS_PROFILE"
                ))
            } else {
                SourceError::Service(text)
            }
        }
    }
}

fn aws_smithy_display<E: std::error::Error + 'static, R: std::fmt::Debug>(
    e: &SdkError<E, R>,
) -> String {
    // Walk the source chain for the most specific message.
    let mut msg = e.to_string();
    let mut cur: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(e);
    while let Some(s) = cur {
        msg = s.to_string();
        cur = s.source();
    }
    msg
}
