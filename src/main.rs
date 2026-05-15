mod client;
mod config;
mod updater;

use anyhow::Result;
use client::OtaClient;
use config::Config;
use tokio::time::{Duration, sleep};

#[tokio::main]
async fn main() -> Result<()> {
    let config = Config::from_env().unwrap_or_else(|e| {
        eprintln!("Configuration error: {}", e);
        std::process::exit(1);
    });

    println!("Pi daemon starting...");
    println!("  Device ID:  {}", config.device_id);
    println!("  Server:     {}", config.server_url);
    println!("  Hardware:   {}", config.hardware);
    println!("  Version:    {}", config.app_version);
    println!("  Check every {} seconds", config.check_interval);

    let ota_client = OtaClient::new(&config).unwrap_or_else(|e| {
        eprintln!("Failed to build OTA client: {}", e);
        std::process::exit(1);
    });

    loop {
        println!("Checking for update...");

        match ota_client
            .check_update(&config.app_version, &config.hardware)
            .await
        {
            Ok(resp) => {
                if resp.update_available {
                    println!("Update available — fetching TUF metadata...");

                    match updater::fetch_and_verify_metadata(
                        &ota_client,
                        "test-device/tuf_root.json",
                    )
                    .await
                    {
                        Ok(targets) => match updater::find_artifact(&targets, &config.hardware) {
                            Ok(info) => {
                                match updater::download_artifact(&ota_client, &info).await {
                                    Ok(bytes) => {
                                        match updater::verify_artifact_hash(&bytes, &info) {
                                            Ok(_) => println!("Artifact verified — ready to install."),
                                            Err(e) => eprintln!("Hash verification failed: {:?}", e),
                                        }
                                    }
                                    Err(e) => eprintln!("Download failed: {:?}", e),
                                }
                            }
                            Err(e) => eprintln!("Could not find artifact: {:?}", e),
                        },
                        Err(e) => eprintln!("Verification failed: {:?}", e),
                    }
                } else {
                    println!("Already up to date.");
                }
            }
            Err(e) => eprintln!("Update check failed: {:?}", e),
        }

        sleep(Duration::from_secs(config.check_interval)).await;
    }
}
