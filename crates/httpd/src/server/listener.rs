//! The gateway's listening socket: bound here, or inherited on stdin (Vesta fork).

use std::net::SocketAddr;

use tokio::net::TcpListener;

/// `1`: stdin is the listening socket, bound by the parent process, so a sandboxed
/// gateway needs no right to bind.
const LISTEN_STDIN_ENV: &str = "MOLTIS_LISTEN_STDIN";

/// The socket to serve on. Never binds when the inherited socket is asked for.
pub(super) async fn listener(addr: SocketAddr) -> crate::error::Result<TcpListener> {
    match std::env::var_os(LISTEN_STDIN_ENV) {
        None => Ok(TcpListener::bind(addr).await?),
        Some(value) if value == "1" => from_stdin(addr),
        Some(_) => Err(crate::Error::Config(format!(
            "{LISTEN_STDIN_ENV} must be 1 or unset"
        ))),
    }
}

#[cfg(unix)]
fn from_stdin(addr: SocketAddr) -> crate::error::Result<TcpListener> {
    use std::os::fd::AsFd;

    let listener = std::net::TcpListener::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    let local = listener.local_addr().map_err(|e| {
        crate::Error::Config(format!(
            "{LISTEN_STDIN_ENV}: stdin is not a TCP socket: {e}"
        ))
    })?;
    if local != addr {
        return Err(crate::Error::Config(format!(
            "{LISTEN_STDIN_ENV}: stdin listens on {local}, not on {addr}"
        )));
    }
    // Child processes inherit stdin: they must not get the socket.
    rustix::stdio::dup2_stdin(std::fs::File::open("/dev/null")?).map_err(std::io::Error::from)?;
    listener.set_nonblocking(true)?;
    Ok(TcpListener::from_std(listener)?)
}

#[cfg(not(unix))]
fn from_stdin(_addr: SocketAddr) -> crate::error::Result<TcpListener> {
    Err(crate::Error::Config(format!(
        "{LISTEN_STDIN_ENV} is not supported on this platform"
    )))
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(all(test, unix))]
mod tests {
    use std::{
        io::Read,
        net::{Ipv4Addr, TcpStream},
        os::fd::OwnedFd,
        process::{Command, Output, Stdio},
        time::Duration,
    };

    use super::*;

    const ADDR_ENV: &str = "MOLTIS_TEST_LISTEN_ADDR";

    /// Runs in the processes started by [`child`], where stdin is what the test chose.
    #[tokio::test]
    async fn serve_one_connection() {
        let Ok(addr) = std::env::var(ADDR_ENV) else {
            return;
        };
        let listener = listener(addr.parse().unwrap()).await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        stream.writable().await.unwrap();
        stream.try_write(b"hello").unwrap();
        // stdin is /dev/null by now.
        assert_eq!(std::io::stdin().read(&mut [0; 1]).unwrap(), 0);
    }

    fn child(stdin: Stdio, asked: Option<&str>, addr: SocketAddr) -> std::process::Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "server::listener::tests::serve_one_connection"])
            .arg("--nocapture")
            .env(ADDR_ENV, addr.to_string())
            .env_remove(LISTEN_STDIN_ENV)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(asked) = asked {
            command.env(LISTEN_STDIN_ENV, asked);
        }
        command.spawn().unwrap()
    }

    fn bound() -> (std::net::TcpListener, SocketAddr) {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        (listener, addr)
    }

    fn greeting(addr: SocketAddr) -> String {
        let mut stream = (0..200)
            .find_map(|_| {
                TcpStream::connect(addr)
                    .inspect_err(|_| std::thread::sleep(Duration::from_millis(50)))
                    .ok()
            })
            .expect("no listener");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        text
    }

    fn refusal(output: Output) -> String {
        assert!(!output.status.success());
        String::from_utf8_lossy(&output.stdout).into_owned()
            + &*String::from_utf8_lossy(&output.stderr)
    }

    #[test]
    fn serves_on_the_inherited_socket() {
        let (listener, addr) = bound();
        let child = child(OwnedFd::from(listener).into(), Some("1"), addr);
        assert_eq!(greeting(addr), "hello");
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn binds_when_not_asked() {
        let (listener, addr) = bound();
        drop(listener);
        let child = child(Stdio::null(), None, addr);
        assert_eq!(greeting(addr), "hello");
        assert!(child.wait_with_output().unwrap().status.success());
    }

    #[test]
    fn refuses_a_wrong_stdin_instead_of_binding() {
        let (listener, addr) = bound();
        drop(listener);
        let output = child(Stdio::null(), Some("1"), addr).wait_with_output();
        assert!(refusal(output.unwrap()).contains("not a TCP socket"));

        let everywhere = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let port = everywhere.local_addr().unwrap().port();
        let loopback = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let output =
            child(OwnedFd::from(everywhere).into(), Some("1"), loopback).wait_with_output();
        assert!(refusal(output.unwrap()).contains("stdin listens on 0.0.0.0"));

        let output = child(Stdio::null(), Some("yes"), addr).wait_with_output();
        assert!(refusal(output.unwrap()).contains("must be 1 or unset"));
    }
}
