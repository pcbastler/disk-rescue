//! Power controller implementation

use anyhow::Result;
use std::process::Command;
use std::time::{Duration, Instant};

/// Result of a power cycle operation
#[derive(Debug)]
pub struct PowerCycleResult {
    pub duration: Duration,
    pub device_returned: bool,
}

/// USB power controller
pub struct PowerController {
    hub: String,
    port: u8,
    power_off_duration: Duration,
    device_timeout: Duration,
    last_cycle: Option<Instant>,
}

impl PowerController {
    /// Create a new power controller
    pub fn new(hub: &str, port: u8, power_off_duration: Duration, device_timeout: Duration) -> Self {
        Self {
            hub: hub.to_string(),
            port,
            power_off_duration,
            device_timeout,
            last_cycle: None,
        }
    }

    /// Power off the USB port
    pub fn power_off(&self) -> Result<()> {
        let output = Command::new("uhubctl")
            .args(["-l", &self.hub, "-p", &self.port.to_string(), "-a", "off"])
            .output()?;

        if !output.status.success() {
            anyhow::bail!(
                "uhubctl power off failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        Ok(())
    }

    /// Power on the USB port
    pub fn power_on(&self) -> Result<()> {
        let output = Command::new("uhubctl")
            .args(["-l", &self.hub, "-p", &self.port.to_string(), "-a", "on"])
            .output()?;

        if !output.status.success() {
            anyhow::bail!(
                "uhubctl power on failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        Ok(())
    }

    /// Perform a complete power cycle
    pub async fn cycle(&mut self) -> Result<PowerCycleResult> {
        let start = Instant::now();

        // Power off
        self.power_off()?;

        // Wait for discharge
        tokio::time::sleep(self.power_off_duration).await;

        // Power on
        self.power_on()?;

        // Wait for device (TODO: implement device detection)
        tokio::time::sleep(Duration::from_secs(2)).await;

        self.last_cycle = Some(Instant::now());

        Ok(PowerCycleResult {
            duration: start.elapsed(),
            device_returned: true, // TODO: actually check
        })
    }
}
