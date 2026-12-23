//! One request for one map picture.
//!
//! No text of an error and no address leaves this module: an error of `ureq`
//! can hold the whole address, and [`Answer`] has no text to carry it.

use std::sync::Arc;
use std::time::Duration;

/// Longest time to open a connection.
const CONNECT_TIME_LIMIT: Duration = Duration::from_secs(10);
/// Longest time of one request, from the start to the last byte of the body.
const REQUEST_TIME_LIMIT: Duration = Duration::from_secs(20);
/// Open connections that are kept for the next request, in total and per host.
const IDLE_CONNECTIONS: usize = 6;
/// Name and version of the program, all that it says about itself.
const USER_AGENT: &str = concat!("rtklib2-gui/", env!("CARGO_PKG_VERSION"));

/// What a request for one map picture gave.
#[derive(Debug, PartialEq)]
#[expect(
    clippy::enum_variant_names,
    reason = "\"no answer\" is one of the outcomes"
)]
pub(crate) enum Answer {
    /// The service has no picture for this tile.
    Missing,
    /// The service does not serve this program.
    Refused,
    /// The service asks for a pause, with its length when it names one.
    Busy(Option<Duration>),
    /// No answer came.
    NoAnswer,
}

/// The client for requests to a map service. It takes a proxy from the usual
/// environment variables, as `ureq` does by default.
pub(crate) fn client() -> ureq::Agent {
    build_client(true, ureq::Proxy::try_from_env(), REQUEST_TIME_LIMIT)
}

// "ring" is marked deprecated because it has no post-quantum key exchange. The
// other provider needs a cmake build, and map pictures are public data.
#[expect(deprecated, reason = "the provider that needs no cmake build")]
fn build_client(https_only: bool, proxy: Option<ureq::Proxy>, time_limit: Duration) -> ureq::Agent {
    // The client has no TLS provider of its own: without this line it panics
    // at the first HTTPS request.
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .https_only(https_only)
        // A redirect is not followed: another host never gets the request.
        .max_redirects(0)
        // The status says what to do next, so it is not an error.
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_connect(Some(CONNECT_TIME_LIMIT))
        .timeout_global(Some(time_limit))
        .max_idle_connections(IDLE_CONNECTIONS)
        .max_idle_connections_per_host(IDLE_CONNECTIONS)
        .proxy(proxy)
        .tls_config(tls)
        .build()
        .new_agent()
}

/// Asks for the picture at `address` and waits for the answer.
pub(crate) fn fetch(client: &ureq::Agent, address: &str) -> Answer {
    // No test may reach a real service, also not by mistake.
    #[cfg(test)]
    assert!(
        address.starts_with("http://127.0.0.1:") || address.starts_with("https://127.0.0.1:"),
        "a test asked for an address outside this computer"
    );
    let Ok(response) = client.get(address).call() else {
        return Answer::NoAnswer;
    };
    match response.status().as_u16() {
        404 | 410 => Answer::Missing,
        429 | 500..=599 => Answer::Busy(pause(response.headers())),
        _ => Answer::Refused,
    }
}

/// The pause that `Retry-After` names in seconds. Its date form gives none.
fn pause(headers: &ureq::http::HeaderMap) -> Option<Duration> {
    let seconds = headers.get("retry-after")?.to_str().ok()?.parse().ok()?;
    Some(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::{Answer, client, fetch};

    #[test]
    fn the_client_of_the_program_sends_nothing_over_plain_http() {
        let address = "http://127.0.0.1:9/tile";
        assert_eq!(fetch(&client(), address), Answer::NoAnswer);
    }
}
