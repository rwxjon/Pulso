#![cfg(unix)]

use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    process::{Command, Output, Stdio},
};

use tempfile::TempDir;

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("fake soloist");
        fs::write(
            &engine,
            r#"#!/bin/sh
printf '%s\n' "$@" > "$PULSO_TEST_ARGS"
if [ "$1" = setup-api-key ]; then
    cat > "$PULSO_TEST_KEY"
    exit 0
fi
if [ -n "$PULSO_TEST_FAIL" ]; then
    printf 'engine rejected command\n' >&2
    exit "$PULSO_TEST_FAIL"
fi
if [ "$1" = ctl ] && [ "$2" = now ]; then
    printf '{"type":"playback_state","status":"paused"}\n'
fi
"#,
        )
        .unwrap();
        fs::set_permissions(&engine, fs::Permissions::from_mode(0o700)).unwrap();
        Self { dir }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pulso"));
        command
            .args(args)
            .env("PULSO_SOLOIST_BIN", self.dir.path().join("fake soloist"))
            .env("PULSO_DATA_DIR", self.dir.path().join("state"))
            .env("PULSO_CACHE_DIR", self.dir.path().join("cache"))
            .env("PULSO_TEST_ARGS", self.dir.path().join("args"))
            .env("PULSO_TEST_KEY", self.dir.path().join("key"))
            .env_remove("PULSO_TEST_FAIL");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn args(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("args"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn assert_ok(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn converts_spotify_links_without_shell_interpretation() {
    let sandbox = Sandbox::new();
    let output = sandbox.run(&[
        "play",
        "https://open.spotify.com/intl-es/track/4uLU6hMCjMI75M1A2tKUQC?si=example#fragment",
    ]);
    assert_ok(&output);
    assert_eq!(
        &sandbox.args()[..3],
        &["ctl", "play", "spotify:track:4uLU6hMCjMI75M1A2tKUQC"]
    );
}

#[test]
fn rejects_malformed_and_non_spotify_references_before_calling_engine() {
    for reference in [
        "https://example.com/track/4uLU6hMCjMI75M1A2tKUQC",
        "spotify:track:$(touch nope)",
        "spotify:track:short",
        "spotify:track:4uLU6hMCjMI75M1A2tKUQC:extra",
        "spotify:artist:4uLU6hMCjMI75M1A2tKUQC",
    ] {
        let sandbox = Sandbox::new();
        assert!(!sandbox.run(&["play", reference]).status.success());
        assert!(!sandbox.dir.path().join("args").exists());
    }
}

#[test]
fn queue_accepts_tracks_but_rejects_albums() {
    let sandbox = Sandbox::new();
    assert_ok(&sandbox.run(&["enqueue", "spotify:track:4uLU6hMCjMI75M1A2tKUQC"]));
    assert_eq!(sandbox.args()[1], "add-to-queue");
    let output = sandbox.run(&["enqueue", "spotify:album:4uLU6hMCjMI75M1A2tKUQC"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Only tracks"));
}

#[test]
fn translates_seconds_and_repeat_modes() {
    let sandbox = Sandbox::new();
    assert_ok(&sandbox.run(&["seek", "61"]));
    assert_eq!(&sandbox.args()[..3], &["ctl", "seek", "61000"]);
    for (input, expected) in [("all", "context"), ("one", "track"), ("off", "off")] {
        assert_ok(&sandbox.run(&["repeat", input]));
        assert_eq!(&sandbox.args()[..3], &["ctl", "repeat", expected]);
    }
}

#[test]
fn validates_ranges_and_unsupported_providers_before_engine_access() {
    for args in [
        vec!["volume", "101"],
        vec!["volume", "-1"],
        vec!["queue", "0"],
        vec!["seek", "18446744073709551615"],
        vec!["spotify", "start", "--cache-size-mb", "0"],
        vec!["--provider", "tidal", "play"],
    ] {
        let sandbox = Sandbox::new();
        assert_eq!(sandbox.run(&args).status.code(), Some(2));
        assert!(!sandbox.dir.path().join("args").exists());
    }
}

#[test]
fn preserves_original_playback_json() {
    let sandbox = Sandbox::new();
    let output = sandbox.run(&["now", "--json"]);
    assert_ok(&output);
    assert_eq!(
        output.stdout,
        b"{\"type\":\"playback_state\",\"status\":\"paused\"}\n"
    );
    assert_eq!(&sandbox.args()[..3], &["ctl", "now", "--json"]);
}

#[test]
fn reports_engine_failures_and_build_expiration() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command(&["pause"])
        .env("PULSO_TEST_FAIL", "3")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("engine rejected command"));
    let output = sandbox
        .command(&["pause"])
        .env("PULSO_TEST_FAIL", "10")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("build has expired"));
}

#[test]
fn missing_engine_has_an_actionable_error() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command(&["pause"])
        .env("PULSO_SOLOIST_BIN", sandbox.dir.path().join("absent"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("install it separately"));
}

#[test]
fn foreground_start_uses_loopback_discovery_and_bounded_cache() {
    let sandbox = Sandbox::new();
    // --audio-device selects a PipeWire node, so only Linux accepts it.
    let mut start = vec!["spotify", "start", "--device-name", "Pulso test"];
    if cfg!(target_os = "linux") {
        start.extend(["--audio-device", "test output"]);
    }
    assert_ok(&sandbox.run(&start));
    let args = sandbox.args();
    assert!(
        args.windows(2)
            .any(|p| p == ["--device-name", "Pulso test"])
    );
    assert!(args.windows(2).any(|p| p == ["--ws", "127.0.0.1:0"]));
    assert!(args.windows(2).any(|p| p == ["--cache-size", "256"]));
    assert_eq!(
        args.windows(2)
            .any(|p| p == ["--audio-device", "test output"]),
        cfg!(target_os = "linux")
    );
    assert!(!args.iter().any(|a| a == "--api-key"));
    assert_eq!(
        fs::metadata(sandbox.dir.path().join("state"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
}

#[test]
fn setup_sends_key_only_on_stdin() {
    let sandbox = Sandbox::new();
    let mut child = sandbox
        .command(&["spotify", "setup", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"test-only-not-a-real-key\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_ok(&output);
    assert_eq!(
        fs::read_to_string(sandbox.dir.path().join("key")).unwrap(),
        "test-only-not-a-real-key\n"
    );
    assert!(!sandbox.args().iter().any(|a| a.contains("test-only")));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("test-only"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("test-only"));
}

#[test]
fn setup_rejects_empty_keys() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command(&["spotify", "setup", "--stdin"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!sandbox.dir.path().join("args").exists());
}

#[test]
fn rejects_relative_state_paths() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command(&["status"])
        .env("PULSO_DATA_DIR", "relative/state")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("absolute path"));
}

#[test]
fn capabilities_do_not_advertise_unimplemented_features() {
    let sandbox = Sandbox::new();
    let output = sandbox.run(&["providers"]);
    assert_ok(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("spotify"));
    assert!(stdout.contains("unverified"));
    assert!(!stdout.contains("tidal"));
    assert!(!sandbox.dir.path().join("args").exists());
}
