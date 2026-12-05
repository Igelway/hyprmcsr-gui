use std::time::Duration;

use crate::error::{Error, Result};

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub rate_limit_remaining: Option<u32>,
}

pub trait Http {
    fn get(&self, url: &str) -> Result<HttpResponse>;
}

pub struct ReqwestHttp {
    client: reqwest::blocking::Client,
    token: Option<String>,
}

impl ReqwestHttp {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(format!("hyprmcsr/{}", env!("HYPRMCSR_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|err| Error::Update(format!("cannot create HTTP client: {err}")))?;
        Ok(Self {
            client,
            token: std::env::var("HYPRMCSR_GITHUB_TOKEN")
                .ok()
                .or_else(|| std::env::var("GITHUB_TOKEN").ok())
                .filter(|token| !token.trim().is_empty()),
        })
    }
}

impl Http for ReqwestHttp {
    fn get(&self, url: &str) -> Result<HttpResponse> {
        require_https(url)?;
        let mut request = self
            .client
            .get(url)
            .header("Accept", "application/vnd.github+json");
        // Never send a token to asset hosts, only to the GitHub API.
        if url.starts_with("https://api.github.com/") {
            if let Some(token) = &self.token {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
        }
        let response = request
            .send()
            .map_err(|err| Error::Update(format!("cannot fetch {url}: {err}")))?;
        let status = response.status().as_u16();
        let rate_limit_remaining = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok());
        let body = response
            .bytes()
            .map_err(|err| Error::Update(format!("cannot read {url}: {err}")))?
            .to_vec();
        Ok(HttpResponse {
            status,
            body,
            rate_limit_remaining,
        })
    }
}

pub fn require_https(url: &str) -> Result<()> {
    let secure = url
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"));
    if secure {
        return Ok(());
    }
    Err(Error::Update(format!(
        "refusing non-HTTPS download URL: {url}"
    )))
}

pub fn ensure_success(url: &str, response: HttpResponse) -> Result<Vec<u8>> {
    if (200..300).contains(&response.status) {
        return Ok(response.body);
    }
    if matches!(response.status, 403 | 429) && response.rate_limit_remaining == Some(0) {
        return Err(Error::Update(format!(
            "GitHub API rate limit exceeded while fetching {url}; try again later"
        )));
    }
    Err(Error::Update(format!(
        "HTTP {} while fetching {url}",
        response.status
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_urls_are_accepted() {
        assert!(require_https("https://example.com/file").is_ok());
        assert!(require_https("HTTPS://example.com/file").is_ok());
        assert!(require_https("http://example.com/file").is_err());
        assert!(require_https("file:///tmp/file").is_err());
    }

    #[test]
    fn rate_limit_errors_are_explicit() {
        let error = ensure_success(
            "https://api.github.com/repos/x/y/releases",
            HttpResponse {
                status: 403,
                body: Vec::new(),
                rate_limit_remaining: Some(0),
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("rate limit"), "{error}");
    }
}
