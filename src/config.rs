use anyhow::{Context, Result};

pub struct Config {
    pub server_url: String,
    pub device_id: String,
    pub cert_path: String,
    pub key_path: String,
    pub ca_cert_path: String,
    pub check_interval: u64,
    pub hardware: String,
    pub app_version: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Config {
            server_url: std::env::var("OTA_SERVER").context("OTA_SERVER not set")?,

            device_id: std::env::var("OTA_DEVICE_ID").context("OTA_DEVICE_ID not set")?,

            cert_path: std::env::var("OTA_CERT_PATH").context("OTA_CERT_PATH not set")?,

            key_path: std::env::var("OTA_KEY_PATH").context("OTA_KEY_PATH not set")?,

            ca_cert_path: std::env::var("OTA_CA_CERT_PATH").context("OTA_CA_CERT_PATH not set")?,

            check_interval: std::env::var("OTA_CHECK_INTERVAL")
                .unwrap_or_else(|_| "3600".to_string())
                .parse::<u64>()
                .context("OTA_CHECK_INTERVAL must be a number")?,

            hardware: std::env::var("OTA_HARDWARE").unwrap_or_else(|_| "rpi4".to_string()),

            app_version: std::env::var("OTA_APP_VERSION")
                .unwrap_or_else(|_| "1.0.0".to_string()),
        })
    }
}
