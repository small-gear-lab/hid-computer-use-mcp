//! One resident server for several clients (issue #80).
//!
//! An MCP server started by a client (stdio) is one process per client, and the USB device's serial port can be
//! opened by one process only. Here the server runs once (`hid-computer-use-mcp --serve`), owns the device and the
//! helpers, and listens on a **Unix domain socket** (a **named pipe** on Windows). A client does not start the whole
//! server: it starts `hid-computer-use-mcp --connect`, a relay that copies what the client writes on stdin to the
//! server and what the server answers to stdout. The wire is what stdio already is, one JSON-RPC message per line,
//! so the relay needs no knowledge of MCP and every client works unchanged.
//!
//! Every connection is a session of its own (`ComputerUse::session`): the backends and the safeguards are shared,
//! the latest screenshot and the UI snapshot are not. An action holds the input gate while it runs, so one client at
//! a time drives the pointer and keyboard.
//!
//! The socket (or pipe) is the only way in, and only the user who started the server may use it: the socket file is
//! mode 0600 and a peer of another user is refused; the pipe rejects remote clients and can only be created once.

use rmcp::ServiceExt;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use crate::ComputerUse;

/// Where the resident server listens when `--endpoint` is not given: `$XDG_RUNTIME_DIR/hid-computer-use-mcp.sock`
/// (or under `$TMPDIR`, which is private to the user on macOS), and `\\.\pipe\hid-computer-use-mcp-<user>` on Windows.
pub fn default_endpoint(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    #[cfg(windows)]
    {
        let user = env("USERNAME")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "user".to_string());
        Some(format!(r"\\.\pipe\hid-computer-use-mcp-{user}"))
    }
    #[cfg(not(windows))]
    {
        let dir = env("XDG_RUNTIME_DIR")
            .filter(|s| !s.is_empty())
            .or_else(|| env("TMPDIR").filter(|s| !s.is_empty()))?;
        Some(format!(
            "{}/hid-computer-use-mcp.sock",
            dir.trim_end_matches('/')
        ))
    }
}

/// Serves one client for as long as it stays connected.
async fn run_session<S>(server: ComputerUse, stream: S)
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    match server.serve(stream).await {
        Ok(running) => {
            if let Err(e) = running.waiting().await {
                eprintln!("hid-computer-use-mcp: a client's session ended with an error: {e}");
            }
        }
        Err(e) => eprintln!("hid-computer-use-mcp: cannot start a client's session: {e}"),
    }
}

/// Copies stdin to the server and the server's answers to stdout, until either side ends. When the client closes
/// stdin there is nothing more to say, and when the server goes away there is nobody to say it to.
async fn pump<S>(stream: S) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut from_server, mut to_server) = tokio::io::split(stream);
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let up = async {
        tokio::io::copy(&mut stdin, &mut to_server).await?;
        to_server.shutdown().await
    };
    let down = async {
        tokio::io::copy(&mut from_server, &mut stdout).await?;
        stdout.flush().await
    };
    tokio::select! {
        done = up => done.map_err(|e| format!("lost the connection to the server: {e}")),
        done = down => done.map_err(|e| format!("lost the connection to the server: {e}")),
    }
}

#[cfg(unix)]
pub use unix::{relay, serve};

#[cfg(windows)]
pub use windows::{relay, serve};

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
    use std::path::Path;

    use tokio::net::{UnixListener, UnixStream};

    use super::*;

    /// The most a Unix socket path can have (`sun_path` is 108 bytes on Linux and 104 on macOS, with the NUL).
    const MAX_PATH_BYTES: usize = 103;

    /// A path that is too long fails deep in the system with a message that does not say what to do.
    pub(crate) fn check_length(endpoint: &str) -> Result<(), String> {
        if endpoint.len() > MAX_PATH_BYTES {
            return Err(format!(
                "{endpoint} is {} bytes, more than a Unix socket path can be ({MAX_PATH_BYTES}); give a shorter --endpoint",
                endpoint.len()
            ));
        }
        Ok(())
    }

    /// Listens on the socket until the process is asked to stop, and serves every client that connects.
    pub async fn serve(endpoint: &str, server: ComputerUse) -> Result<(), String> {
        check_length(endpoint)?;
        let path = Path::new(endpoint);
        if UnixStream::connect(path).await.is_ok() {
            return Err(format!("another server is already listening on {endpoint}"));
        }
        // What is left of an earlier server that did not get to clean up is a socket nobody listens on. Anything
        // else at that path is not ours to remove.
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_socket() => {
                let _ = std::fs::remove_file(path);
            }
            Ok(_) => return Err(format!("{endpoint} exists and is not a socket")),
            Err(_) => {}
        }
        let listener =
            UnixListener::bind(path).map_err(|e| format!("cannot listen on {endpoint}: {e}"))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("cannot restrict {endpoint} to its owner: {e}"))?;
        let owner = std::fs::metadata(path)
            .map_err(|e| format!("cannot read {endpoint}: {e}"))?
            .uid();
        eprintln!("hid-computer-use-mcp: serving clients on {endpoint}");

        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|e| format!("cannot watch for SIGTERM: {e}"))?;
        let outcome = tokio::select! {
            outcome = serve_listener(listener, server, owner) => outcome,
            _ = tokio::signal::ctrl_c() => Ok(()),
            _ = terminate.recv() => Ok(()),
        };
        let _ = std::fs::remove_file(path);
        outcome
    }

    /// The accept loop: a client of another user is refused, every other one gets a session of its own.
    pub(crate) async fn serve_listener(
        listener: UnixListener,
        server: ComputerUse,
        owner: u32,
    ) -> Result<(), String> {
        loop {
            let (stream, _) = listener
                .accept()
                .await
                .map_err(|e| format!("cannot accept a client: {e}"))?;
            match stream.peer_cred() {
                Ok(peer) if peer.uid() == owner => {
                    tokio::spawn(run_session(server.session(), stream));
                }
                Ok(peer) => eprintln!(
                    "hid-computer-use-mcp: refused a client of user {}, the server belongs to user {owner}",
                    peer.uid()
                ),
                Err(e) => eprintln!("hid-computer-use-mcp: refused a client whose user is not known: {e}"),
            }
        }
    }

    /// What a client starts instead of the whole server.
    pub async fn relay(endpoint: &str) -> Result<(), String> {
        check_length(endpoint)?;
        let stream = UnixStream::connect(endpoint).await.map_err(|e| {
            format!(
                "cannot reach the server at {endpoint}: {e} (start it with `hid-computer-use-mcp --serve`)"
            )
        })?;
        pump(stream).await
    }
}

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};

    use super::*;

    /// `ERROR_PIPE_BUSY`: every instance of the pipe is taken for the moment; the next one is on its way.
    const ERROR_PIPE_BUSY: i32 = 231;

    fn new_instance(endpoint: &str, first: bool) -> Result<NamedPipeServer, String> {
        // `first_pipe_instance` makes creation fail when something else already made this pipe (another server, or
        // a program squatting on the name); `reject_remote_clients` keeps the pipe to this machine.
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create(endpoint)
            .map_err(|e| {
                format!("cannot create the pipe {endpoint}: {e} (is another server running?)")
            })
    }

    async fn accept_pipes(endpoint: &str, server: ComputerUse) -> Result<(), String> {
        let mut pipe = new_instance(endpoint, true)?;
        eprintln!("hid-computer-use-mcp: serving clients on {endpoint}");
        loop {
            pipe.connect()
                .await
                .map_err(|e| format!("cannot accept a client: {e}"))?;
            let connected = std::mem::replace(&mut pipe, new_instance(endpoint, false)?);
            tokio::spawn(run_session(server.session(), connected));
        }
    }

    /// Listens on the named pipe until the process is asked to stop, and serves every client that connects.
    pub async fn serve(endpoint: &str, server: ComputerUse) -> Result<(), String> {
        tokio::select! {
            outcome = accept_pipes(endpoint, server) => outcome,
            _ = tokio::signal::ctrl_c() => Ok(()),
        }
    }

    /// What a client starts instead of the whole server.
    pub async fn relay(endpoint: &str) -> Result<(), String> {
        let pipe = loop {
            match ClientOptions::new().open(endpoint) {
                Ok(pipe) => break pipe,
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(e) => {
                    return Err(format!(
                        "cannot reach the server at {endpoint}: {e} (start it with `hid-computer-use-mcp --serve`)"
                    ))
                }
            }
        };
        pump(pipe).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use computer_use_core::mock::{sample_monitors, MockCapture, MockInput};

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    fn shared_server() -> ComputerUse {
        ComputerUse::new(
            Arc::new(MockCapture::new(sample_monitors())),
            Arc::new(MockInput::reaching_all()),
        )
    }

    #[cfg(not(windows))]
    #[test]
    fn the_default_endpoint_is_in_the_users_runtime_directory() {
        assert_eq!(
            default_endpoint(env(&[
                ("XDG_RUNTIME_DIR", "/run/user/1000"),
                ("TMPDIR", "/t")
            ]))
            .as_deref(),
            Some("/run/user/1000/hid-computer-use-mcp.sock")
        );
        assert_eq!(
            default_endpoint(env(&[("TMPDIR", "/var/folders/x/T/")])).as_deref(),
            Some("/var/folders/x/T/hid-computer-use-mcp.sock")
        );
        assert_eq!(default_endpoint(env(&[])), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_default_endpoint_is_a_pipe_of_the_user() {
        assert_eq!(
            default_endpoint(env(&[("USERNAME", "ishii")])).as_deref(),
            Some(r"\\.\pipe\hid-computer-use-mcp-ishii")
        );
    }

    #[tokio::test]
    async fn a_client_that_waits_for_the_input_is_told_when_it_cannot_have_it() {
        let server = shared_server().with_lease_wait(Duration::from_millis(50));
        let (a, b) = (server.session(), server.session());
        let held = a.lease().await.unwrap();
        let refused = b.lease().await.unwrap_err().to_string();
        assert!(
            refused.contains("another client is using the input"),
            "{refused}"
        );
        drop(held);
        assert!(b.lease().await.is_ok(), "the input is free again");
    }

    #[tokio::test]
    async fn a_client_does_not_see_the_screenshot_of_another() {
        let server = shared_server();
        let (a, b) = (server.session(), server.session());
        a.exec_screenshot(crate::ScreenshotParams { monitor: None })
            .unwrap();
        assert!(a.last_screenshot().is_some());
        assert!(
            b.last_screenshot().is_none(),
            "the second client has taken no screenshot, so its coordinates refer to nothing yet"
        );
    }

    #[cfg(unix)]
    mod over_a_socket {
        use std::os::unix::fs::MetadataExt;

        use rmcp::model::{CallToolRequestParams, CallToolResult};
        use rmcp::{RoleClient, ServiceExt};
        use serde_json::{json, Value};
        use tokio::net::{UnixListener, UnixStream};

        use super::*;

        async fn call(
            client: &rmcp::service::RunningService<RoleClient, ()>,
            tool: &'static str,
            args: Value,
        ) -> CallToolResult {
            client
                .call_tool(
                    CallToolRequestParams::new(tool)
                        .with_arguments(args.as_object().unwrap().clone()),
                )
                .await
                .unwrap()
        }

        fn text(result: &CallToolResult) -> String {
            serde_json::to_value(&result.content).unwrap().to_string()
        }

        async fn wait_until_listening(path: &std::path::Path) {
            for _ in 0..100 {
                if UnixStream::connect(path).await.is_ok() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("nothing listens on {}", path.display());
        }

        #[tokio::test]
        async fn two_clients_share_the_server_and_keep_their_own_screenshots() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("server.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let owner = std::fs::metadata(&path).unwrap().uid();
            tokio::spawn(unix::serve_listener(listener, shared_server(), owner));

            let a = ().serve(UnixStream::connect(&path).await.unwrap()).await.unwrap();
            let b = ().serve(UnixStream::connect(&path).await.unwrap()).await.unwrap();

            let monitors = call(&a, "list_monitors", json!({})).await;
            assert_ne!(monitors.is_error, Some(true), "{}", text(&monitors));

            // only the first client has a screenshot, so only its coordinates mean anything
            let shot = call(&a, "screenshot", json!({})).await;
            assert_ne!(shot.is_error, Some(true), "{}", text(&shot));
            let refused = call(&b, "click", json!({"x": 10, "y": 10})).await;
            assert_eq!(refused.is_error, Some(true));
            assert!(
                text(&refused).contains("take a screenshot first"),
                "{}",
                text(&refused)
            );
            let clicked = call(&a, "click", json!({"x": 10, "y": 10})).await;
            assert_ne!(clicked.is_error, Some(true), "{}", text(&clicked));

            // and the second one can take its own and then click, while the first is still connected
            let shot = call(&b, "screenshot", json!({})).await;
            assert_ne!(shot.is_error, Some(true), "{}", text(&shot));
            let clicked = call(&b, "click", json!({"x": 20, "y": 20})).await;
            assert_ne!(clicked.is_error, Some(true), "{}", text(&clicked));
        }

        #[tokio::test]
        async fn a_stale_socket_file_is_replaced_and_a_live_server_is_not() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("server.sock");
            // what a server that was killed leaves behind: the file, with nobody listening
            drop(UnixListener::bind(&path).unwrap());
            assert!(path.exists());

            let endpoint = path.to_str().unwrap().to_string();
            let running = tokio::spawn({
                let endpoint = endpoint.clone();
                async move { unix::serve(&endpoint, shared_server()).await }
            });
            wait_until_listening(&path).await;

            let second = unix::serve(&endpoint, shared_server()).await.unwrap_err();
            assert!(second.contains("already listening"), "{second}");
            assert!(!running.is_finished(), "the first server keeps serving");
            running.abort();
        }

        #[test]
        fn a_path_that_is_too_long_for_a_socket_says_so() {
            let long = format!("/tmp/{}/server.sock", "d".repeat(120));
            let said = unix::check_length(&long).unwrap_err();
            assert!(said.contains("give a shorter --endpoint"), "{said}");
            assert!(unix::check_length("/run/user/1000/hid-computer-use-mcp.sock").is_ok());
        }

        #[tokio::test]
        async fn something_that_is_not_a_socket_is_not_removed() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("not-a-socket");
            std::fs::write(&path, "precious").unwrap();
            let refused = unix::serve(path.to_str().unwrap(), shared_server())
                .await
                .unwrap_err();
            assert!(refused.contains("not a socket"), "{refused}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "precious");
        }
    }
}
