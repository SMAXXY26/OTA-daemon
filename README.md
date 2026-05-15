# pi-daemon

Lightweight Rust edge agent for the [Update Facility Manager](https://github.com/SMAXXY26/Encrypt) OTA system. Runs on a Raspberry Pi, authenticates to the server using mutual TLS, and cryptographically verifies every update before installing it.

This is the **daemon repository**. For the full project context, threat model, and server-side code, see the [server repository](https://github.com/SMAXXY26/Encrypt).

Built by [@SMAXXY26](https://github.com/SMAXXY26).

---

## What this does

The daemon is the edge half of the OTA system. It runs as a long-lived process on each Raspberry Pi in the fleet and handles three jobs:

1. **Authenticate** to the server using a device certificate over mutual TLS
2. **Check for updates** by polling the server with current version and hardware type
3. **Verify and install** new firmware by walking the full TUF trust chain — signature verification on every metadata file, hash verification on the downloaded artifact

If any check fails, the daemon aborts and keeps the current version running. Nothing unverified is ever executed on the Pi.

---

## Architecture

```mermaid
flowchart TB
    subgraph Daemon["pi-daemon (Rust)"]
        MAIN[main.rs<br/>polling loop]
        CFG[config.rs<br/>env vars]
        CLIENT[client.rs<br/>mTLS HTTP client]
        UPD[updater.rs<br/>TUF verifier]
    end

    subgraph Storage["/etc/ota"]
        KEY[device.key]
        CERT[device.crt]
        CA[ca.crt]
        ROOT[tuf_root.json]
    end

    subgraph Server["Update Facility Manager"]
        REG[/v1/register/]
        CHK[/v1/check-update/]
        META[/metadata/]
        ART[/artifacts/]
    end

    MAIN --> CFG
    MAIN --> CLIENT
    MAIN --> UPD
    CLIENT --> KEY
    CLIENT --> CERT
    CLIENT --> CA
    UPD --> ROOT
    CLIENT -->|mTLS poll| CHK
    CLIENT -->|mTLS fetch| META
    CLIENT -->|mTLS fetch| ART
```

### Verification flow

When the server says an update is available, the daemon runs the following chain. Each step must succeed or the entire update is aborted.

1. Fetch `timestamp.json` → verify Ed25519 signature against the timestamp key in `tuf_root.json` → check it is not expired → read the snapshot version it pins
2. Fetch `snapshot.json` → verify signature against the snapshot key → check version matches what timestamp pinned → read the targets version it pins
3. Fetch `targets.json` → verify signature against the targets key → check version matches what snapshot pinned → find the artifact entry for this hardware
4. Download the artifact over mTLS
5. Compute SHA-256 of the downloaded bytes → compare against the hash pinned in the verified targets metadata
6. Only now hand the artifact to the installer

This implements the TUF specification's verification flow manually in Rust — no `tough`, no other TUF library. Canonical JSON serialisation, Ed25519 signature verification, and SHA-256 hashing are written explicitly.

---

## Tech stack

- **tokio** — async runtime driving the polling loop
- **reqwest** with `rustls-tls` — pure-Rust mutual TLS client (no OpenSSL dependency)
- **ed25519-dalek** — TUF signature verification
- **sha2** — artifact hash verification
- **serde_canonical_json** — deterministic JSON serialisation required by TUF
- **serde** / **serde_json** — request and metadata parsing
- **anyhow** — explicit error handling
- **tracing** — structured logging

The compiled binary is a single static file with no runtime dependencies — exactly what an edge agent should be.

---

## Setup on a Raspberry Pi

This walks through deploying the daemon to a Raspberry Pi 4B running Raspberry Pi OS. The Pi must be able to reach the server over the network.

### Prerequisites

- Raspberry Pi 4B with Raspberry Pi OS installed
- Network connectivity to the server machine
- The server is running and reachable at a known IP or hostname
- SSH access to the Pi

### Step 1: Build the daemon binary

There are two ways to get the binary on the Pi — cross-compile on your laptop, or build directly on the Pi. Both work; pick based on whether you want a faster build (cross-compile) or simpler setup (on-device).

#### Option A: Build on the Pi

```bash
# SSH into the Pi
ssh pi@raspberrypi.local

# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env

# Clone and build
git clone https://github.com/SMAXXY26/pi-daemon.git
cd pi-daemon
cargo build --release
```

The binary will be at `target/release/pi-daemon`.

#### Option B: Cross-compile from your laptop

```bash
# On your laptop — install cross-compilation target
rustup target add aarch64-unknown-linux-gnu

# Install the linker (Ubuntu/Debian)
sudo apt install gcc-aarch64-linux-gnu

# Configure cargo to use it
mkdir -p ~/.cargo
cat >> ~/.cargo/config.toml << EOF
[target.aarch64-unknown-linux-gnu]
linker = "aarch64-linux-gnu-gcc"
EOF

# Build for the Pi's architecture
cargo build --release --target aarch64-unknown-linux-gnu

# Copy binary to Pi
scp target/aarch64-unknown-linux-gnu/release/pi-daemon pi@raspberrypi.local:/home/pi/
```

### Step 2: Generate a provisioning token on the server

On the server machine, generate a one-time token for this specific Pi:

```bash
cd Encrypt
python main.py new-token pi-fleet-001
```

This prints something like:

```
PROVISION_TOKEN=eFDkS5eSImWGy-orbweYCnfyKm0xLbSjczRVZIh0tD0
DEVICE_ID=pi-fleet-001
```

The token is single-use and expires after 24 hours.

### Step 3: Provision the Pi

The Pi runs the provisioning script once to register itself and receive its certificate. SSH into the Pi:

```bash
ssh pi@raspberrypi.local

# Create the OTA directory
sudo mkdir -p /etc/ota
sudo chown pi:pi /etc/ota

# Get the provisioning script
git clone https://github.com/SMAXXY26/pi-daemon.git
cd pi-daemon

# Run provisioning
PROVISION_TOKEN=eFDkS5eSImWGy-orbweYCnfyKm0xLbSjczRVZIh0tD0 \
DEVICE_ID=pi-fleet-001 \
OTA_SERVER=https://your-server-ip:8443 \
OTA_DIR=/etc/ota \
python3 pi/provision.py
```

After successful provisioning, `/etc/ota/` contains:

```
device.key       # device private key (chmod 400)
device.crt       # device certificate signed by the server's CA
ca.crt           # server's CA certificate (for verifying server identity)
tuf_root.json    # TUF trust anchor (for verifying signed metadata)
.provisioned     # marker file — provisioning will not run again
```

### Step 4: Configure the daemon

Create the daemon's environment file:

```bash
sudo tee /etc/ota/daemon.env << EOF
OTA_SERVER=https://your-server-ip:8443
OTA_DEVICE_ID=pi-fleet-001
OTA_CERT_PATH=/etc/ota/device.crt
OTA_KEY_PATH=/etc/ota/device.key
OTA_CA_CERT_PATH=/etc/ota/ca.crt
OTA_HARDWARE=rpi4
OTA_APP_VERSION=1.0.0
OTA_CHECK_INTERVAL=3600
EOF
```

### Step 5: Install the daemon as a systemd service

This is what makes the daemon run automatically on boot and restart if it crashes.

```bash
# Copy binary to a system location
sudo cp ~/pi-daemon /usr/local/bin/
sudo chmod +x /usr/local/bin/pi-daemon

# Create the systemd unit
sudo tee /etc/systemd/system/pi-daemon.service << 'EOF'
[Unit]
Description=OTA Update Daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
EnvironmentFile=/etc/ota/daemon.env
ExecStart=/usr/local/bin/pi-daemon
Restart=on-failure
RestartSec=10
User=pi
Group=pi

[Install]
WantedBy=multi-user.target
EOF

# Enable and start
sudo systemctl daemon-reload
sudo systemctl enable pi-daemon.service
sudo systemctl start pi-daemon.service
```

### Step 6: Verify everything works

```bash
# Check the service is running
sudo systemctl status pi-daemon.service

# Watch the logs in real time
journalctl -u pi-daemon.service -f
```

You should see the daemon logging successful update checks every hour. Force an update by releasing a new version on the server.

---

## Environment variables

| Variable | Description | Example |
|---|---|---|
| `OTA_SERVER` | URL of the update server | `https://192.168.1.10:8443` |
| `OTA_DEVICE_ID` | This Pi's device identifier | `pi-fleet-001` |
| `OTA_CERT_PATH` | Path to device certificate | `/etc/ota/device.crt` |
| `OTA_KEY_PATH` | Path to device private key | `/etc/ota/device.key` |
| `OTA_CA_CERT_PATH` | Path to server's CA certificate | `/etc/ota/ca.crt` |
| `OTA_HARDWARE` | Hardware type for artifact matching | `rpi4` |
| `OTA_APP_VERSION` | Current running app version | `1.0.0` |
| `OTA_CHECK_INTERVAL` | Seconds between update checks | `3600` |

---

## Local testing (without a real Pi)

The daemon can be tested on the same machine as the server using a mocked device directory:

```bash
# Run provisioning into a local directory
PROVISION_TOKEN=<from server> \
DEVICE_ID=pi-fleet-001 \
OTA_SERVER=https://localhost:8443 \
OTA_DIR=test-device \
python pi/provision.py

# Run the daemon pointing at the same directory
export OTA_SERVER=https://localhost:8443
export OTA_DEVICE_ID=pi-fleet-001
export OTA_CERT_PATH=test-device/device.crt
export OTA_KEY_PATH=test-device/device.key
export OTA_CA_CERT_PATH=test-device/ca.crt
export OTA_HARDWARE=rpi4
export OTA_APP_VERSION=1.0.0
export OTA_CHECK_INTERVAL=10

cargo run
```

This is the recommended development workflow — fast feedback loop without flashing or SSHing into a real Pi.

---

## Repository structure

```
pi-daemon/
├── Cargo.toml              # Rust dependencies
├── Cargo.lock
├── src/
│   ├── main.rs             # Entry point and polling loop
│   ├── config.rs           # Environment variable loading
│   ├── client.rs           # mTLS HTTP client
│   └── updater.rs          # TUF verification + artifact download
└── pi/
    └── provision.py        # First-boot registration script
```

---

## Related repositories

- [SMAXXY26/Encrypt](https://github.com/SMAXXY26/Encrypt) — the server side of this system, including the CA, key distribution centre, TUF metadata signing, and FastAPI endpoints

---

## Acknowledgements

- [The Update Framework](https://theupdateframework.io/) — protocol specification this daemon implements client-side
- [Uptane](https://uptane.github.io/) — automotive OTA standard built on TUF that informed the verification approach
