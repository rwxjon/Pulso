use std::{env, process::Command};

use anyhow::{Result, bail};

use crate::providers::spotify::SpotifyProvider;

pub fn run(provider: &SpotifyProvider) -> Result<()> {
    println!("Pulso diagnostics\n");
    println!("State: {}", provider.config.data_dir.display());
    println!("Cache: {}", provider.config.cache_dir.display());
    println!("Soloist: {}\n", provider.config.soloist_bin.display());

    let mut engine_ready = false;
    match provider.version_command().output() {
        Ok(output) if output.status.success() => {
            engine_ready = true;
            println!("[ok] {}", String::from_utf8_lossy(&output.stdout).trim());
        }
        Ok(_) => println!("[missing] Soloist could not report its version."),
        Err(_) => {
            println!(
                "[missing] Spotify Soloist. Run scripts/install again, or see docs/INSTALL.md."
            )
        }
    }

    let audio_ready = if cfg!(target_os = "linux") {
        let pipewire = probe("pw-cli", &["info", "0"]);
        let pulse = !pipewire && probe("pactl", &["info"]);
        if pipewire {
            println!("[ok] PipeWire session is reachable.");
        } else if pulse {
            println!("[ok] PulseAudio session is reachable (fallback).");
        } else {
            println!(
                "[check] Could not reach PipeWire/PulseAudio, or their diagnostic tools are absent."
            );
        }
        pipewire || pulse
    } else {
        let output = if cfg!(target_os = "macos") {
            "Core Audio"
        } else {
            "WASAPI"
        };
        println!("[check] Soloist uses {output}. Verify the output by playing a track.");
        true
    };

    if engine_ready {
        let args = vec!["status".to_owned()];
        match provider.control_command(&args).output() {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                println!("\nEngine status:\n{}", stdout.trim());
                if !stderr.trim().is_empty() {
                    println!("{}", stderr.trim());
                }
            }
            Err(_) => println!("[check] Could not query the daemon."),
        }
    }
    if env::var_os("PULSO_SOLOIST_BIN").is_some() {
        println!("\nUsing PULSO_SOLOIST_BIN override.");
    }
    println!(
        "\nAudio quality: unverified. Engine support does not prove the delivered stream or output quality."
    );
    println!(
        "First use: pulso spotify setup, then pulso spotify start. Pair through Spotify Connect."
    );
    if !engine_ready || !audio_ready {
        bail!("Some prerequisites could not be verified; see the checks above");
    }
    Ok(())
}

fn probe(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}
