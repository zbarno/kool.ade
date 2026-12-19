use super::*;
use std::{io::BufRead, os::unix::net::UnixListener};

// Production boundary: the MCP client sends a bounded command to the session
// bridge and waits for its response. This proves a real Unix socket read
// timeout is tagged as a response timeout; a unit test of the classifier alone
// cannot prove the socket read path applies that tag. It needs no Docker or
// SSH, only a temporary socket and a local thread, so setup cost is low.
#[test]
fn delayed_bridge_response_uses_the_injected_socket_read_timeout() {
    let directory = tempfile::tempdir().unwrap();
    let socket_path = directory.path().join("e.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        std::io::BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut request)
            .unwrap();
        let request: ToolRequest = serde_json::from_str(&request).unwrap();
        assert_eq!(request.timeout_seconds, 1);
        std::thread::sleep(Duration::from_millis(150));
        drop(stream);
    });
    let binding = SessionBinding {
        session_id: "session".into(),
        capability_id: "capability".into(),
        task_id: "task".into(),
        workspace_id: "workspace".into(),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: None,
    };

    let error = match super::client::call_with_read_timeout(
        &directory.path().join("server.json"),
        &binding,
        "true",
        1,
        None,
        Duration::from_millis(25),
    ) {
        Ok(_) => panic!("delayed response unexpectedly arrived before the injected timeout"),
        Err(error) => error,
    };

    assert!(
        error
            .downcast_ref::<super::super::SessionResponseReadTimeout>()
            .is_some()
    );
    server.join().unwrap();
}
