//! Authentication for the native CLI -> Worker sync endpoint.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncAuthError {
    Unauthorized,
    Unconfigured,
}

impl SyncAuthError {
    pub const fn status_code(self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::Unconfigured => 503,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::Unconfigured => "service_unavailable",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::Unauthorized => "missing or invalid bearer token",
            Self::Unconfigured => "SYNC_TOKEN is not configured",
        }
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    let length = left.len().max(right.len());
    for index in 0..length {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        diff |= usize::from(a ^ b);
    }
    diff == 0
}

/// Validate an `Authorization: Bearer <token>` header against `SYNC_TOKEN`.
///
/// Missing or wrong credentials return [`SyncAuthError::Unauthorized`] (401);
/// an unset/empty configured secret returns [`SyncAuthError::Unconfigured`]
/// (503). The token comparison is constant-time.
pub fn authorize_sync(
    authorization: Option<&str>,
    expected: Option<&str>,
) -> Result<(), SyncAuthError> {
    let expected = expected
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SyncAuthError::Unconfigured)?;
    let authorization = authorization.ok_or(SyncAuthError::Unauthorized)?;
    let mut parts = authorization.trim().splitn(2, char::is_whitespace);
    let scheme = parts.next().unwrap_or_default();
    let token = parts.next().unwrap_or_default();
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return Err(SyncAuthError::Unauthorized);
    }
    if constant_time_eq(token.as_bytes(), expected.as_bytes()) {
        Ok(())
    } else {
        Err(SyncAuthError::Unauthorized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_matching_bearer_token() {
        assert_eq!(
            authorize_sync(Some("Bearer s3cret"), Some("s3cret")),
            Ok(())
        );
        assert_eq!(
            authorize_sync(Some("bearer s3cret"), Some("s3cret")),
            Ok(())
        );
    }

    #[test]
    fn rejects_missing_wrong_empty_and_length_mismatched_tokens() {
        for authorization in [
            None,
            Some(""),
            Some("Bearer wrong"),
            Some("Bearer "),
            Some("Basic s3cret"),
            Some("Bearer s3cret-extra"),
        ] {
            assert_eq!(
                authorize_sync(authorization, Some("s3cret")),
                Err(SyncAuthError::Unauthorized),
                "authorization={authorization:?}"
            );
        }
    }

    #[test]
    fn unset_or_empty_expected_secret_is_service_unavailable() {
        assert_eq!(
            authorize_sync(Some("Bearer anything"), None),
            Err(SyncAuthError::Unconfigured)
        );
        assert_eq!(
            authorize_sync(None, Some("   ")),
            Err(SyncAuthError::Unconfigured)
        );
    }

    #[test]
    fn error_status_codes_match_contract() {
        assert_eq!(SyncAuthError::Unauthorized.status_code(), 401);
        assert_eq!(SyncAuthError::Unconfigured.status_code(), 503);
        assert_eq!(SyncAuthError::Unauthorized.code(), "unauthorized");
        assert_eq!(SyncAuthError::Unconfigured.code(), "service_unavailable");
    }
}
