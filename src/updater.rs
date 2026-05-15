use crate::client::OtaClient;
use anyhow::{Context, Result};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_canonical_json::CanonicalFormatter;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Deserialize, Debug)]
struct SignedMetadata {
    signed: Value,
    signatures: Vec<SignatureEntry>,
}

#[derive(Deserialize, Debug)]
struct SignatureEntry {
    keyid: String,
    sig: String,
}

pub struct ArtifactInfo {
    pub filename: String,
    pub expected_hash: String,
    pub size: u64,
    pub version: String,
}

fn get_public_key(root_json: &Value, keyid: &str) -> Result<[u8; 32]> {
    let keys = root_json["signed"]["keys"]
        .as_object()
        .context("root.json missing keys")?;

    let key_entry = keys
        .get(keyid)
        .with_context(|| format!("keyid {} not found in root", keyid))?;

    let public_hex = key_entry["keyval"]["public"]
        .as_str()
        .context("public key not a string")?;

    let bytes = hex::decode(public_hex).context("public key not valid hex")?;

    let arr: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("public key wrong length"))?;

    Ok(arr)
}

pub fn verify_artifact_hash(bytes: &[u8], info: &ArtifactInfo) -> Result<()> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let computed = hasher.finalize();
    let computed_hex = hex::encode(computed);

    if computed_hex != info.expected_hash {
        anyhow::bail!(
            "Hash mismatch: expected {}, got {}",
            info.expected_hash,
            computed_hex
        );
    }

    println!("  SHA-256 verified");
    Ok(())
}

pub async fn download_artifact(client: &OtaClient, info: &ArtifactInfo) -> Result<Vec<u8>> {
    println!("  Downloading {}...", info.filename);

    let bytes = client.download_artifact(&info.filename).await?;

    if bytes.len() as u64 != info.size {
        anyhow::bail!(
            "Size mismatch: expected {} bytes, got {}",
            info.size,
            bytes.len()
        );
    }

    println!("    Downloaded {} bytes", bytes.len());
    Ok(bytes)
}

pub fn verify_metadata(metadata_json: &str, root_json: &Value, role: &str) -> Result<Value> {
    let metadata: SignedMetadata = serde_json::from_str(metadata_json)
        .with_context(|| format!("Could not parse {} metadata", role))?;

    let mut canonical = Vec::new();
    let mut serializer =
        serde_json::Serializer::with_formatter(&mut canonical, CanonicalFormatter::new());
    metadata
        .signed
        .serialize(&mut serializer)
        .context("Could not canonicalize signed data")?;

    let authorized_keyids = root_json["signed"]["roles"][role]["keyids"]
        .as_array()
        .with_context(|| format!("role {} not in root", role))?;

    for sig_entry in &metadata.signatures {
        let is_authorized = authorized_keyids
            .iter()
            .any(|k| k.as_str() == Some(&sig_entry.keyid));

        if !is_authorized {
            continue;
        }

        let public_bytes = get_public_key(root_json, &sig_entry.keyid)?;
        let verifying_key =
            VerifyingKey::from_bytes(&public_bytes).context("Invalid public key")?;

        let sig_bytes = hex::decode(&sig_entry.sig).context("signature not valid hex")?;
        let sig_arr: [u8; 64] = sig_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("signature wrong length"))?;
        let signature = Signature::from_bytes(&sig_arr);

        if verifying_key.verify(&canonical, &signature).is_ok() {
            println!("    {} signature verified", role);
            return Ok(metadata.signed);
        }
    }

    anyhow::bail!("No valid signature for role {}", role)
}

pub fn find_artifact(targets_signed: &Value, hardware: &str) -> Result<ArtifactInfo> {
    let targets = targets_signed["targets"]
        .as_object()
        .context("targets.json missing 'targets' object")?;

    for (filename, target) in targets {
        let custom = &target["custom"];
        let target_hardware = custom["hardware"].as_str().unwrap_or("");

        if target_hardware != hardware {
            continue;
        }

        let expected_hash = target["hashes"]["sha256"]
            .as_str()
            .context("artifact missing sha256 hash")?
            .to_string();

        let size = target["length"]
            .as_u64()
            .context("artifact missing length")?;

        let version = custom["version"]
            .as_str()
            .context("artifact missing version")?
            .to_string();

        println!(
            "  Found artifact: {} version={} size={}B",
            filename, version, size
        );

        return Ok(ArtifactInfo {
            filename: filename.clone(),
            expected_hash,
            size,
            version,
        });
    }

    anyhow::bail!("No artifact found for hardware {}", hardware)
}

pub async fn fetch_and_verify_metadata(
    client: &OtaClient,
    trusted_root_path: &str,
) -> Result<Value> {
    println!("  Fetching TUF metadata...");

    let trusted_root_text =
        std::fs::read_to_string(trusted_root_path).context("Could not read trusted root.json")?;
    let trusted_root: Value =
        serde_json::from_str(&trusted_root_text).context("Could not parse trusted root.json")?;

    let timestamp_text = client.fetch_metadata("timestamp.json").await?;
    verify_metadata(&timestamp_text, &trusted_root, "timestamp")?;

    let snapshot_text = client.fetch_metadata("snapshot.json").await?;
    verify_metadata(&snapshot_text, &trusted_root, "snapshot")?;

    let targets_text = client.fetch_metadata("targets.json").await?;
    let targets = verify_metadata(&targets_text, &trusted_root, "targets")?;

    println!("  All metadata verified.");
    Ok(targets)
}
