use std::net::SocketAddr;
use std::time::Duration;

use crate::ClientError;
use anyhow::{Result, ensure};
use serde::de::DeserializeOwned;
use ureq::http::{HeaderValue, StatusCode};

const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;

pub(super) struct Transport {
    endpoint: SocketAddr,
    token: HeaderValue,
    agent: ureq::Agent,
}

impl Transport {
    pub(super) fn new(endpoint: SocketAddr, token: String) -> Result<Self> {
        ensure!(
            endpoint.ip().is_loopback() && endpoint.port() != 0,
            ClientError::InvalidRequest
        );
        ensure!(
            !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic()),
            ClientError::Authentication
        );
        let mut token = HeaderValue::try_from(token).map_err(|_| ClientError::Authentication)?;
        token.set_sensitive(true);
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Ok(Self {
            endpoint,
            token,
            agent,
        })
    }

    pub(super) fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        ensure!(valid_api_path(path), ClientError::InvalidRequest);
        // Error sources can include the query string or private message data.
        let mut response = self
            .agent
            .get(format!("http://{}{path}", self.endpoint))
            .header("X-Msgvault-Agent-Token", self.token.clone())
            .header("Accept", "application/json")
            .call()
            .map_err(transport_error)?;
        if response.status() != StatusCode::OK {
            let error = match response.status() {
                StatusCode::UNAUTHORIZED => ClientError::Authentication,
                // A hidden message and an absent message are indistinguishable.
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => ClientError::PermissionDenied,
                StatusCode::REQUEST_TIMEOUT => ClientError::Timeout,
                StatusCode::TOO_MANY_REQUESTS => ClientError::Unavailable,
                status if status.is_server_error() => ClientError::Unavailable,
                status if status.is_client_error() => ClientError::InvalidRequest,
                _ => ClientError::InvalidResponse,
            };
            return Err(error.into());
        }
        ensure!(
            response
                .body()
                .content_length()
                .is_none_or(|size| size <= MAX_BODY_BYTES),
            ClientError::ReplyTooLarge
        );
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES)
            .read_to_vec()
            .map_err(transport_error)?;
        serde_json::from_slice(&body).map_err(|_| ClientError::InvalidResponse.into())
    }
}

// Keep the SDK error as the only source, including for body read failures.
fn transport_error(error: ureq::Error) -> ClientError {
    use std::io::ErrorKind;
    use ureq::Error;

    match error {
        Error::Timeout(_) => ClientError::Timeout,
        Error::Io(e) => match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => ClientError::Timeout,
            ErrorKind::UnexpectedEof | ErrorKind::InvalidData => ClientError::InvalidResponse,
            _ => ClientError::Unavailable,
        },
        Error::HostNotFound | Error::ConnectionFailed => ClientError::Unavailable,
        Error::BodyExceedsLimit(_) | Error::LargeResponseHeader(..) => ClientError::ReplyTooLarge,
        Error::BadUri(_) => ClientError::InvalidRequest,
        _ => ClientError::InvalidResponse,
    }
}

fn valid_api_path(path: &str) -> bool {
    let route = path.split_once('?').map_or(path, |(route, _)| route);
    let Some(suffix) = route.strip_prefix("/api/v1/") else {
        return false;
    };
    !path.contains(['#', '\\'])
        && suffix.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Instant;

    use serde_json::{Value, json};

    use super::*;

    const TOKEN: &str = "test-delegated-token";
    const PATH: &str = "/api/v1/messages?source_ids=1%2C2&limit=4";

    fn assert_error<T>(result: Result<T>, expected: ClientError) {
        let Err(error) = result else {
            panic!("expected {expected:?}");
        };
        assert_eq!(error.downcast_ref::<ClientError>(), Some(&expected));
        assert_eq!(error.chain().count(), 1);
        for private in [TOKEN, "source_ids", "private-message"] {
            assert!(!format!("{error:#} {error:?}").contains(private));
        }
    }

    fn exchange(status: &str, headers: &str, body: &str) -> (Result<Value>, String) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let client = Transport::new(server.local_addr().unwrap(), TOKEN.to_owned()).unwrap();
        let response = format!("HTTP/1.1 {status}\r\nConnection: close\r\n{headers}\r\n{body}");
        let handler = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                match server.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("no request: {e}"),
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut request).unwrap() > 0);
            }
            // Limit and status checks can close the connection before the last byte.
            let _ = stream.write_all(response.as_bytes());
            request
        });
        let result = client.get(PATH);
        (result, handler.join().unwrap())
    }

    #[test]
    fn get_preserves_query_and_uses_only_the_agent_header() {
        let (response, request) = exchange("200 OK", "Content-Length: 11\r\n", r#"{"ok":true}"#);
        assert_eq!(response.unwrap(), json!({"ok": true}));
        assert_eq!(
            request.lines().next().unwrap(),
            format!("GET {PATH} HTTP/1.1")
        );
        assert!(
            request
                .lines()
                .any(|line| line
                    .eq_ignore_ascii_case("X-Msgvault-Agent-Token: test-delegated-token"))
        );
        assert_eq!(request.matches(TOKEN).count(), 1);
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
    }

    #[test]
    fn rejects_non_loopback_invalid_port_and_malformed_tokens() {
        for address in ["0.0.0.0:9000", "192.0.2.3:9000", "[::]:9000", "127.0.0.1:0"] {
            assert_error(
                Transport::new(address.parse().unwrap(), TOKEN.to_owned()),
                ClientError::InvalidRequest,
            );
        }
        let endpoint = "[::1]:9000".parse().unwrap();
        for token in ["", " ", "token\r\nOther: invalid", "token\t"] {
            assert_error(
                Transport::new(endpoint, token.to_owned()),
                ClientError::Authentication,
            );
        }
        assert!(Transport::new(endpoint, TOKEN.to_owned()).is_ok());
    }

    #[test]
    fn invalid_paths_never_reach_the_server() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let client = Transport::new(server.local_addr().unwrap(), TOKEN.to_owned()).unwrap();
        for path in [
            "/api/v1/../admin",
            "/api/v1/%2e%2e/admin",
            "/api/v1/messages#data",
            "//other",
            "/admin",
        ] {
            assert_error(client.get::<Value>(path), ClientError::InvalidRequest);
        }
        assert_eq!(server.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn redirect_does_not_contact_another_listener() {
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let location = format!(
            "Location: http://{}/api/v1/other\r\n",
            target.local_addr().unwrap()
        );
        assert_error(
            exchange("302 Found", &location, "{}").0,
            ClientError::InvalidResponse,
        );
        assert_eq!(target.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn status_codes_do_not_disclose_resource_existence_or_private_data() {
        use ClientError::*;
        for (status, expected) in [
            ("206 Partial Content", InvalidResponse),
            ("400 Bad Request", InvalidRequest),
            ("401 Unauthorized", Authentication),
            ("403 Forbidden", PermissionDenied),
            ("404 Not Found", PermissionDenied),
            ("408 Request Timeout", Timeout),
            ("429 Too Many Requests", Unavailable),
            ("500 Failure", Unavailable),
            ("503 Service Unavailable", Unavailable),
        ] {
            let body = r#"{"private-message":"test-delegated-token"}"#;
            assert_error(exchange(status, "", body).0, expected);
        }
    }

    #[test]
    fn waiting_for_an_unresponsive_service_times_out_without_the_query() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = Transport::new(server.local_addr().unwrap(), TOKEN.to_owned()).unwrap();
        client.agent = ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_millis(100)))
            .build()
            .into();
        assert_error(client.get::<Value>(PATH), ClientError::Timeout);
    }

    #[test]
    fn rejects_incomplete_trailing_and_oversized_json() {
        for (headers, body) in [
            ("", "{"),
            ("", "private-message"),
            ("", "{}{}"),
            ("Content-Length: 5\r\n", "{}"),
            ("Transfer-Encoding: chunked\r\n", "2\r\n{}\r\n"),
        ] {
            assert_error(
                exchange("200 OK", headers, body).0,
                ClientError::InvalidResponse,
            );
        }
        let oversized = format!("{}{{}}", " ".repeat(8 * 1024 * 1024));
        assert_error(
            exchange("200 OK", "", &oversized).0,
            ClientError::ReplyTooLarge,
        );
        assert_error(
            exchange("200 OK", "Content-Length: 8388609\r\n", "").0,
            ClientError::ReplyTooLarge,
        );
    }
}
