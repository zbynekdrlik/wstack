use serde::de::DeserializeOwned;
use std::io;
use std::time::Duration;

/// How long an answer is waited for.
const PATIENCE: Duration = Duration::from_secs(2);

/// What the application says at `url`, which is `http://`, as JSON.
///
/// # Errors
///
/// Fails when it does not answer within two seconds, or something else.
pub fn ask<T: DeserializeOwned>(url: &str) -> io::Result<T> {
    let config = ureq::Agent::config_builder().timeout_global(Some(PATIENCE));
    // A proxy of the system would not know this computer.
    let agent = ureq::Agent::new_with_config(config.proxy(None).build());
    let read = agent
        .get(url)
        .call()
        .and_then(|mut answer| answer.body_mut().read_json());
    read.map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// Answers once, or takes the question and says nothing.
    fn server(answer: Option<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut connection, _) = listener.accept().unwrap();
            let _ = connection.read(&mut [0; 1024]).unwrap();
            match answer {
                Some(answer) => connection.write_all(answer.as_bytes()).unwrap(),
                None => std::thread::sleep(PATIENCE * 5),
            }
        });
        format!("http://{address}/api/status")
    }

    #[test]
    fn an_answer_is_read_and_anything_else_is_an_error() {
        let good = "HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n[1,2]";
        assert_eq!(ask::<Vec<u8>>(&server(Some(good))).unwrap(), [1, 2]);
        let other = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}";
        ask::<Vec<u8>>(&server(Some(other))).unwrap_err();
        let gone = "HTTP/1.1 500 No\r\ncontent-length: 5\r\n\r\n[1,2]";
        ask::<Vec<u8>>(&server(Some(gone))).unwrap_err();
        let start = Instant::now();
        ask::<Vec<u8>>(&server(None)).unwrap_err();
        let waited = start.elapsed();
        assert!(waited >= PATIENCE && waited < PATIENCE * 3, "{waited:?}");
    }
}
