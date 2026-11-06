//! The blocking HTTP client behind the Reddit import.

use std::time::Duration;

/// Every request gives up after this long, so a dead connection can never
/// wedge the worker thread.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// Response bodies are read up to this many bytes and no further.
pub const MAX_BODY: usize = 5 * 1024 * 1024;

/// One HTTP response, decoded enough for the importer's purposes.
#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub location: Option<String>,
    /// The URL this body actually came from, after any followed redirect.
    pub url: String,
}

/// The network seam: production uses [`UreqClient`], tests use a fake.
pub trait HttpClient: Send {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, String>;
    fn post_form(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        form: &[(&str, &str)],
    ) -> Result<Response, String>;
}

/// The real client: rustls, gzip, no cookies, no automatic redirects.
///
/// Redirects are followed by the caller, which is what lets the importer stay
/// inside the reddit.com host allowlist and count hops.
pub struct UreqClient {
    agent: ureq::Agent,
}

impl UreqClient {
    pub fn new() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            // Non-2xx answers are data here, not errors: the import needs the
            // exact status to explain what Reddit refused.
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into();
        Self { agent }
    }

    fn decode(
        status: u16,
        mut response: ureq::http::Response<ureq::Body>,
    ) -> Result<Response, String> {
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string());
        let body = response
            .body_mut()
            .with_config()
            // One byte over the cap is enough to notice it was exceeded.
            .limit(crate::net::http::MAX_BODY as u64 + 1)
            .read_to_vec()
            .map_err(|e| format!("The response could not be read: {e}"))?;
        Ok(Response {
            status,
            body,
            location,
            url: String::new(),
        })
    }
}

impl Default for UreqClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpClient for UreqClient {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response, String> {
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request
            .call()
            .map_err(|e| format!("Could not reach Reddit: {e}"))?;
        let status = response.status().as_u16();
        Self::decode(status, response)
    }

    fn post_form(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        form: &[(&str, &str)],
    ) -> Result<Response, String> {
        let mut request = self.agent.post(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request
            .send_form(form.iter().copied())
            .map_err(|e| format!("Could not reach Reddit: {e}"))?;
        let status = response.status().as_u16();
        Self::decode(status, response)
    }
}
