//! Runs the real client program against an in-process server.
#![cfg(unix)] // for signals

use std::{net::Ipv4Addr, process::Stdio, time::Duration};

use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::oneshot,
    time::timeout,
};
use yodel_server::Server;

/// Comfortably below the 15s idle timeout, so passing means a real goodbye.
const PROMPT: Duration = Duration::from_secs(4);

fn start_server() -> (String, oneshot::Sender<()>) {
    let data_dir = TempDir::new().unwrap();
    let server = Server::bind((Ipv4Addr::LOCALHOST, 0).into(), data_dir.path()).unwrap();
    let addr = server.local_addr().unwrap().to_string();
    let (stop, stopped) = oneshot::channel();
    tokio::spawn(async move {
        let _data_dir = data_dir; // deleted once the server stops
        let stopped = async {
            let _ = stopped.await;
        };
        server.run(stopped).await;
    });
    (addr, stop)
}

struct Cli {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Cli {
    /// Starts a client and waits until it has printed the roster.
    async fn join(nick: &str, addr: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_yodel-cli"))
            .args(["--no-audio", "--nick", nick, addr])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut cli = Self {
            stdin: child.stdin.take(),
            lines: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
        };
        assert_eq!(cli.line(PROMPT).await, format!("* connected as {nick}"));
        cli.line(PROMPT).await;
        cli
    }

    async fn line(&mut self, limit: Duration) -> String {
        timeout(limit, self.lines.next_line())
            .await
            .expect("no output in time")
            .unwrap()
            .expect("client exited")
    }

    fn signal(&self, signal: &str) {
        let pid = self.child.id().unwrap().to_string();
        let status = std::process::Command::new("kill")
            .args([signal, &pid])
            .status();
        assert!(status.unwrap().success());
    }

    /// Waits for the client to exit. Returns whether it succeeded, and stderr.
    async fn exit(&mut self) -> (bool, String) {
        let status = timeout(PROMPT, self.child.wait())
            .await
            .expect("client did not exit in time")
            .unwrap();
        let mut stderr = String::new();
        let mut pipe = self.child.stderr.take().unwrap();
        pipe.read_to_string(&mut stderr).await.unwrap();
        (status.success(), stderr)
    }
}

/// Tim and Nova, with Nova's join already printed for Tim.
async fn tim_and_nova(addr: &str) -> (Cli, Cli) {
    let mut tim = Cli::join("tim", addr).await;
    let nova = Cli::join("nova", addr).await;
    assert_eq!(tim.line(PROMPT).await, "* nova joined");
    (tim, nova)
}

#[tokio::test]
async fn end_of_input_delivers_everything_then_leaves() {
    let (addr, _stop) = start_server();
    let (mut tim, mut nova) = tim_and_nova(&addr).await;

    let mut stdin = nova.stdin.take().unwrap();
    for i in 0..100 {
        stdin.write_all(format!("m{i}\n").as_bytes()).await.unwrap();
    }
    drop(stdin);

    assert_eq!(nova.exit().await, (true, String::new()));
    for i in 0..100 {
        let line = tim.line(PROMPT).await;
        assert!(line.ends_with(&format!(" nova: m{i}")), "{line}");
    }
    assert_eq!(tim.line(PROMPT).await, "* nova left");
}

#[tokio::test]
async fn blank_lines_do_nothing_without_audio() {
    let (addr, _stop) = start_server();
    let (mut tim, mut nova) = tim_and_nova(&addr).await;

    let mut stdin = nova.stdin.take().unwrap();
    stdin.write_all(b"\n  \n\nhi\n").await.unwrap();
    for cli in [&mut tim, &mut nova] {
        let line = cli.line(PROMPT).await;
        assert!(line.ends_with(" nova: hi"), "{line}");
    }
}

/// An empty ALSA configuration has no devices, whatever this machine has.
#[tokio::test]
async fn without_a_sound_card_no_audio_is_suggested() {
    let (addr, _stop) = start_server();
    let mut tim = Cli::join("tim", &addr).await;

    let output = Command::new(env!("CARGO_BIN_EXE_yodel-cli"))
        .args(["--nick", "nova", &addr])
        .env("ALSA_CONFIG_PATH", "/dev/null")
        .stdin(Stdio::null())
        .output();
    let output = timeout(PROMPT, output).await.unwrap().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("--no-audio"), "{stderr}");

    // She says goodbye properly.
    assert_eq!(tim.line(PROMPT).await, "* nova joined");
    assert_eq!(tim.line(PROMPT).await, "* nova left");
}

/// Stdin stays open here, so this also checks that a pending read of it doesn't
/// hold up the exit.
#[tokio::test]
async fn ctrl_c_leaves_promptly() {
    let (addr, _stop) = start_server();
    let (mut tim, mut nova) = tim_and_nova(&addr).await;

    nova.signal("-INT");
    assert_eq!(nova.exit().await, (true, String::new()));
    assert_eq!(tim.line(PROMPT).await, "* nova left");
}

#[tokio::test]
async fn server_shutdown_is_reported() {
    let (addr, stop) = start_server();
    let mut tim = Cli::join("tim", &addr).await;

    stop.send(()).unwrap();
    let (success, stderr) = tim.exit().await;
    assert!(!success);
    assert_eq!(stderr, "Error: disconnected: server is shutting down\n");
}

/// Takes as long as the server's idle timeout (15s).
#[tokio::test]
async fn killed_client_is_removed_after_the_idle_timeout() {
    let (addr, _stop) = start_server();
    let (mut tim, nova) = tim_and_nova(&addr).await;

    nova.signal("-KILL");
    assert_eq!(tim.line(Duration::from_secs(20)).await, "* nova left");

    // The server is still fine.
    let _late = Cli::join("late", &addr).await;
    assert_eq!(tim.line(PROMPT).await, "* late joined");
}
