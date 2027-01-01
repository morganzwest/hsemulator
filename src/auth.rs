use anyhow::{bail, Result};
use axum::{
    body::Body,
    extract::State,
    http::{header::AUTHORIZATION, HeaderMap, Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use std::{env, sync::Arc};
use subtle::ConstantTimeEq;

const API_KEY_VAR: &str = "HSEMULATE_API_KEY";

/// The key clients must send. Never blank.
#[derive(Clone)]
pub struct ApiKey(Arc<str>);

impl ApiKey {
    pub fn from_env() -> Result<Self> {
        Self::new(&env::var(API_KEY_VAR).unwrap_or_default())
    }

    fn new(key: &str) -> Result<Self> {
        if key.trim().is_empty() {
            bail!(
                "{API_KEY_VAR} is missing or empty. Set it to a long random value, \
                 as an environment variable or in a .env file, then start the server again."
            );
        }
        Ok(Self(key.into()))
    }

    fn matches(&self, headers: &HeaderMap) -> bool {
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
            .is_some_and(|sent| !sent.is_empty() && bool::from(sent.ct_eq(self.0.as_bytes())))
    }
}

pub async fn api_key_auth(State(key): State<ApiKey>, req: Request<Body>, next: Next) -> Response {
    tracing::info!("api_key_auth called");

    if key.matches(req.headers()) {
        // ✅ body is preserved as long as you DO NOT read it
        return next.run(req).await;
    }

    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "ok": false,
            "error": "Unauthorized"
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn blank_keys_are_refused() {
        for key in ["", " ", " \t\r\n"] {
            let error = ApiKey::new(key).err().expect("blank key is refused");
            assert!(error.to_string().contains(API_KEY_VAR), "{error}");
        }
    }

    #[test]
    fn only_the_exact_key_matches() {
        let key = ApiKey::new("secret").unwrap();
        let matches = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, HeaderValue::from_static(value));
            key.matches(&headers)
        };

        assert!(matches("Bearer secret"));
        for value in [
            "",
            "Bearer",
            "Bearer ",
            "Bearer  ",
            "Bearer wrong!",
            "Bearer secre",
            "Bearer secrets",
            "Basic secret",
            "secret",
        ] {
            assert!(!matches(value), "{value:?}");
        }
        assert!(!key.matches(&HeaderMap::new()));
    }
}
