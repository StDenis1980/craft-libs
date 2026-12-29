//! The real [`Transport`]: blocking HTTPS through ureq, with finite timeouts and bounded reads.

use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use serde_json::Value;

use super::{Header, HttpError, Transport, TransportError};

/// Longest line of a streamed answer we accept.
const MAX_LINE: u64 = 1 << 20;
/// Most bytes of one answer, streamed or not.
const MAX_BODY: u64 = 32 << 20;
/// Most bytes of an error body kept for its message.
const MAX_ERROR_BODY: u64 = 16 << 10;

/// HTTPS through ureq.
#[derive(Clone, Debug)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    /// A transport with the assistant's timeouts: a long answer may stream for many minutes, but
    /// a server that accepts the connection and never answers does not hang the run forever.
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A redirect would resend the document text and the key to wherever it points.
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_send_request(Some(Duration::from_secs(30)))
            .timeout_send_body(Some(Duration::from_secs(60)))
            .timeout_recv_response(Some(Duration::from_secs(300)))
            .timeout_recv_body(Some(Duration::from_secs(900)))
            .build()
            .into();
        Self { agent }
    }

    fn post(&self, url: &str, headers: &[Header], body: &Value) -> Result<ureq::http::Response<ureq::Body>, TransportError> {
        let mut req = self.agent.post(url).header("Content-Type", "application/json");
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let resp = req.send_json(body).map_err(network)?;
        check_status(resp)
    }
}

fn network(e: ureq::Error) -> TransportError {
    TransportError::Network(e.to_string())
}

fn check_status(resp: ureq::http::Response<ureq::Body>) -> Result<ureq::http::Response<ureq::Body>, TransportError> {
    let status = resp.status().as_u16();
    if status < 300 {
        return Ok(resp);
    }
    let body = resp.into_body().into_with_config().limit(MAX_ERROR_BODY).read_to_string().unwrap_or_default();
    Err(TransportError::Status(HttpError { status, body }))
}

fn read_json(resp: ureq::http::Response<ureq::Body>) -> Result<Value, TransportError> {
    resp.into_body().into_with_config().limit(MAX_BODY).read_json::<Value>().map_err(|e| TransportError::Body(e.to_string()))
}

impl Transport for UreqTransport {
    fn post_json(&self, url: &str, headers: &[Header], body: &Value) -> Result<Value, TransportError> {
        read_json(self.post(url, headers, body)?)
    }

    fn post_lines(&self, url: &str, headers: &[Header], body: &Value, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), TransportError> {
        let resp = self.post(url, headers, body)?;
        let reader = resp.into_body().into_with_config().limit(MAX_BODY).reader();
        read_lines(BufReader::new(reader), on_line)
    }

    fn get_json(&self, url: &str, headers: &[Header]) -> Result<Value, TransportError> {
        let mut req = self.agent.get(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        read_json(check_status(req.call().map_err(network)?)?)
    }
}

/// Feeds `reader`'s lines to `on_line` until it returns false or the input ends. A line longer
/// than [`MAX_LINE`] fails the call instead of growing without bound.
pub(crate) fn read_lines(mut reader: impl BufRead, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), TransportError> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader.by_ref().take(MAX_LINE + 1).read_until(b'\n', &mut buf).map_err(|e| TransportError::Network(e.to_string()))?;
        if n == 0 {
            return Ok(());
        }
        if n as u64 > MAX_LINE {
            return Err(TransportError::Body("a line of the answer is too long".into()));
        }
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        if !on_line(&String::from_utf8_lossy(&buf)) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_when_asked_and_strips_line_endings() {
        let input = b"data: a\r\n\r\ndata: b\nlast".as_slice();
        let mut seen = Vec::new();
        read_lines(input, &mut |l| {
            seen.push(l.to_string());
            seen.len() < 3
        })
        .unwrap();
        assert_eq!(seen, ["data: a", "", "data: b"]);
    }

    #[test]
    fn a_redirect_is_an_error_and_is_not_followed() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
        let elsewhere_addr = elsewhere.local_addr().unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/chat/completions", server.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut conn, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = conn.read(&mut buf);
            let reply = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{elsewhere_addr}/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            conn.write_all(reply.as_bytes()).unwrap();
        });
        let result = UreqTransport::new().post_json(&url, &[("x-api-key".into(), "secret".into())], &serde_json::json!({"text": "document"}));
        handle.join().unwrap();
        let reached = elsewhere.accept().is_ok();
        assert!(matches!(result, Err(TransportError::Status(HttpError { status: 307, .. }))), "{result:?}");
        assert!(!reached, "the redirect target was never contacted");
    }

    #[test]
    fn refuses_an_endless_line() {
        let long = vec![b'x'; (MAX_LINE as usize) + 10];
        assert!(read_lines(long.as_slice(), &mut |_| true).is_err());
    }
}
