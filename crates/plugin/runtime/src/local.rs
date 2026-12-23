//! This PC's system use for the `local` interface, sampled by a background
//! thread only while a plugin that may read it is running.

use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use sysinfo::{Disks, Networks, System};

/// How often the background thread samples.
const SAMPLE_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub total: u64,
}

/// The Rust side of the WIT `local.usage` record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalStats {
    /// Over the last second.
    pub cpu_percent: f32,
    pub cores: u32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// Bytes since boot over every interface but loopback.
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    pub disks: Vec<Disk>,
    pub uptime_secs: u64,
}

/// Where `local.stats()` reads from: the real PC in Hexa, a fake in the
/// test harness.
pub trait LocalSource: Send + Sync {
    fn stats(&self) -> Result<LocalStats, String>;
}

/// This PC, sampled every second by a thread that runs while any handle
/// from [`SystemSource::shared`] is alive.
pub struct SystemSource {
    latest: Mutex<Result<LocalStats, String>>,
}

impl SystemSource {
    /// The one sampler, started on first use and stopped when the last
    /// handle is dropped.
    pub fn shared() -> Arc<SystemSource> {
        static CURRENT: Mutex<Weak<SystemSource>> = Mutex::new(Weak::new());
        let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(source) = current.upgrade() {
            return source;
        }
        let source = Arc::new(SystemSource {
            latest: Mutex::new(Err("not sampled yet".into())),
        });
        *current = Arc::downgrade(&source);
        let weak = Arc::downgrade(&source);
        let spawned = std::thread::Builder::new()
            .name("plugin-local-stats".into())
            .spawn(move || sample_while_alive(weak));
        if let Err(err) = spawned {
            source.store(Err(format!("starting the sampler: {err}")));
        }
        source
    }

    fn store(&self, stats: Result<LocalStats, String>) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = stats;
    }
}

impl LocalSource for SystemSource {
    fn stats(&self) -> Result<LocalStats, String> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

fn sample_while_alive(source: Weak<SystemSource>) {
    let opened = System::new().map_err(|e| e.to_string()).and_then(|sys| {
        let networks = Networks::new_with_refreshed_list().map_err(|e| e.to_string())?;
        let disks = Disks::new_with_refreshed_list().map_err(|e| e.to_string())?;
        Ok((sys, networks, disks))
    });
    let (mut sys, mut networks, mut disks) = match opened {
        Ok(parts) => parts,
        Err(err) => {
            if let Some(source) = source.upgrade() {
                source.store(Err(err));
            }
            return;
        }
    };
    while let Some(source) = source.upgrade() {
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        networks.refresh(true);
        disks.refresh(true);
        let (rx, tx) = networks
            .iter()
            .filter(|(name, _)| !is_loopback(&name.to_string_lossy()))
            .fold((0, 0), |(rx, tx), (_, data)| {
                (rx + data.total_received(), tx + data.total_transmitted())
            });
        source.store(Ok(LocalStats {
            cpu_percent: sys.global_cpu_usage().clamp(0.0, 100.0),
            cores: u32::try_from(sys.cpus().len()).unwrap_or(u32::MAX),
            mem_used: sys.used_memory(),
            mem_total: sys.total_memory(),
            swap_used: sys.used_swap(),
            swap_total: sys.total_swap(),
            net_rx_total: rx,
            net_tx_total: tx,
            disks: disks
                .iter()
                .map(|d| Disk {
                    mount: d.mount_point().to_string_lossy().into_owned(),
                    used: d.total_space().saturating_sub(d.available_space()),
                    total: d.total_space(),
                })
                .collect(),
            uptime_secs: System::uptime().unwrap_or(0),
        }));
        drop(source);
        std::thread::sleep(SAMPLE_EVERY);
    }
}

fn is_loopback(name: &str) -> bool {
    name == "lo" || name.to_ascii_lowercase().contains("loopback")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn system_source_reports_this_machine() {
        let source = SystemSource::shared();
        // The first sample lists disks and networks, which can take a while
        // on a busy machine.
        let deadline = Instant::now() + Duration::from_secs(30);
        while source.stats().is_err() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let stats = source.stats().unwrap();
        assert!(stats.cores > 0);
        assert!(stats.mem_total > 0);
        assert!(stats.mem_used <= stats.mem_total);
        assert!(stats.uptime_secs > 0);
        assert!((0.0..=100.0).contains(&stats.cpu_percent));
    }
}
