//! Runs the real `counterfoil-demo` binary, which starts four real
//! `counterfoil-validator` processes, and checks that it succeeds and leaves
//! nothing behind. Then runs one validator on its own to check the two ways
//! of stopping it.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn demo() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_counterfoil-demo"))
}

#[cfg(unix)]
fn is_running(pid: &str) -> bool {
    Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Start one validator from a demo directory and wait for its first line.
fn start_validator(binary: &Path, dir: &Path) -> (std::process::Child, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(binary)
        .arg("--config")
        .arg(dir.join("validator-0").join("validator.conf"))
        .arg("--exit-on-stdin-eof")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut first = String::new();
    out.read_line(&mut first).unwrap();
    assert!(first.starts_with("ready id=0 "), "{first}");
    (child, out)
}

/// The validator must exit with status 0 and print its `final` line.
#[cfg(unix)]
fn expect_clean_exit(mut child: std::process::Child, out: BufReader<std::process::ChildStdout>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the validator did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    let lines: Vec<String> = out.lines().map_while(Result::ok).collect();
    assert!(lines.last().is_some_and(|l| l.starts_with("final id=0 links=")), "{:?}", lines.last());
}

#[test]
fn the_demo_runs_and_the_validator_stops_cleanly() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let output = Command::new(demo()).arg("--dir").arg(&dir).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "the demo failed:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
    for expected in [
        "DEMO ONLY",
        "n = 4, tolerates f = 1, authorizes with q = 3, final at f + 1 = 2",
        "Step 1. alice pays bob 250",
        "alice 1000 -> 742, bob 500 -> 750",
        "Step 2. custodian posts a bond",
        "refused: Rejected(NotExpired)",
        "EscrowClosed 400 / 600 by court",
        "Step 3. validator-3 crashes",
        "bob 1150 -> 1042, alice 742 -> 842",
        "Step 4. validator-3 restarts from disk and catches up via checkpoints",
        "all four validators agree on balances and supply",
        "all four stopped when asked, each with exit status 0",
        "consumed bytes are zero in the pad files of 44 links",
        "alice 842, bob 1042, custodian 4584, court 92",
        "6600 at genesis = 6560 in accounts + 40 in fees + 0 in escrow, on all four ledgers",
        "All checks passed.",
    ] {
        assert!(stdout.contains(expected), "missing `{expected}` in:\n{stdout}");
    }

    // No validator process outlives the demo.
    #[cfg(unix)]
    {
        let pids: Vec<&str> = stdout
            .lines()
            .filter(|l| l.trim_start().starts_with("validator-") && l.contains("process "))
            .filter_map(|l| l.split("process ").nth(1)?.split(' ').next())
            .collect();
        assert_eq!(pids.len(), 6, "four started, one reported killed, one restarted:\n{stdout}");
        for pid in pids {
            assert!(!is_running(pid), "validator process {pid} is still running");
        }
    }

    // `--dir` keeps the directory, with each validator's configuration.
    let config = std::fs::read_to_string(dir.join("validator-0").join("validator.conf")).unwrap();
    assert!(config.contains("id = 0") && config.contains("tolerated_faults = 1") && config.contains("account = 100 1000"));
    // A second run refuses to reuse it.
    let again = Command::new(demo()).arg("--dir").arg(&dir).output().unwrap();
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stdout).contains("exists and is not empty"));

    // One validator on its own, from the pads and persisted state the demo
    // left: it resumes from disk with its persisted balances intact, and stops
    // cleanly when its standard input closes...
    let validator = demo().with_file_name(format!("counterfoil-validator{}", std::env::consts::EXE_SUFFIX));
    let (mut child, out) = start_validator(&validator, &dir);
    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the validator did not stop");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
    let lines: Vec<String> = out.lines().map_while(Result::ok).collect();
    assert!(lines.last().is_some_and(|l| l.starts_with("final id=0 links=")), "{:?}", lines.last());
    assert!(
        lines.iter().any(|l| l.starts_with("status ") && l.contains("100:842") && l.contains("101:1042")),
        "restarted validator did not preserve its persisted balances:\n{lines:?}"
    );

    // ...and on SIGTERM and SIGINT.
    #[cfg(unix)]
    for signal in ["-TERM", "-INT"] {
        let (child, out) = start_validator(&validator, &dir);
        assert!(Command::new("kill").args([signal, &child.id().to_string()]).status().unwrap().success());
        expect_clean_exit(child, out);
    }

    // Bad input is an error, not a crash.
    let bad = Command::new(&validator).args(["--config", "/nonexistent/validator.conf"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("cannot read"));
    std::fs::remove_dir_all(&dir).unwrap();
}
