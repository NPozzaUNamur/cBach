//! End-to-end test of the `cbach-cli` binary against a real `cbach-service`.
//!
//! `#[ignore]`d: it needs both binaries built. Run with:
//!
//! ```sh
//! cargo build -p cbach-service -p cbach-cli
//! cargo test -p cbach-cli -- --ignored
//! ```

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

// Path to a workspace binary: target/<profile>/<name>, relative to this test exe.
fn bin(name: &str) -> PathBuf {
    let mut path = std::env::current_exe().expect("locate test executable");
    path.pop(); // drop the test binary name
    if path.ends_with("deps") {
        path.pop();
    }
    path.push(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path
}

// A running cbach-service subprocess; killed on drop.
struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

// Start the service on `port` and wait until it accepts connections.
fn start_service(port: u16) -> Service {
    let child = Command::new(bin("cbach-service"))
        .env("CBACH_BIND", format!("127.0.0.1:{port}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn cbach-service (build it with `cargo build -p cbach-service`)");

    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(addr).is_err() {
        if Instant::now() >= deadline {
            panic!("cbach-service at {addr} never became reachable");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Service(child)
}

#[test]
#[ignore = "needs the cbach-service and cbach-cli binaries built"]
fn cli_should_drive_the_service() {
    let port = free_port();
    let _service = start_service(port);

    // Feed the CLI its address, then a scripted session.
    let script = format!(
        "127.0.0.1\n{port}\n\
         tell(hello)\n\
         tell(person(alice, 30))\n\
         ask(person(?n, 30))\n\
         nope@@@\n\
         :quit\n"
    );

    let mut child = Command::new(bin("cbach-cli"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn cbach-cli (build it with `cargo build -p cbach-cli`)");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();

    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();

    // tell binds nothing → the empty resolving.
    assert!(stdout.contains("{}"), "stdout:\n{stdout}");
    // the structured ask matches the stored term, binding ?n to alice.
    assert!(stdout.contains("n -> alice"), "stdout:\n{stdout}");
    // The malformed line is reported but does not stop the session.
    assert!(stdout.contains("not a valid cBach agent"), "stdout:\n{stdout}");
    assert!(stdout.contains("bye"), "stdout:\n{stdout}");
}
