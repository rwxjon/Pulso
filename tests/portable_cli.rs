use std::process::Command;

#[test]
fn cli_documents_the_platforms_soloist_executable() {
    let output = Command::new(env!("CARGO_BIN_EXE_pulso"))
        .arg("--help")
        .env_remove("PULSO_SOLOIST_BIN")
        .env_remove("PULSO_SPOTIFY_ENGINE")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    let program = if cfg!(windows) {
        "soloist.exe"
    } else {
        "soloist"
    };
    assert!(help.contains(&format!("[default: {program}]")));
    assert_eq!(
        help.contains("soloist, librespot"),
        cfg!(target_os = "linux")
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn local_playback_options_are_rejected_before_starting_the_terminal() {
    let folder = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pulso"))
        .arg("--music-dir")
        .arg(folder.path())
        .env("PULSO_DATA_DIR", folder.path().join("data"))
        .env("PULSO_CACHE_DIR", folder.path().join("cache"))
        .env_remove("PULSO_SPOTIFY_ENGINE")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("Local file playback is available on Linux")
    );
}
