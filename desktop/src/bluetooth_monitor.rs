//! Optional macOS log reader; Bluetooth diagnostics never touch the audio thread.
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Instant,
};

use eframe::egui;

use crate::config::MAX_BLUETOOTH_LINKS;
const PREDICATE: &str = "process == \"bluetoothd\" AND (eventMessage CONTAINS \"A2DP LinkQualityReport\" OR eventMessage CONTAINS \"A2DP packet flushed\")";

#[derive(Clone, Debug)]
struct Link {
    handle: u16,
    retransmissions: f32,
    rssi: i16,
    updated: Instant,
}

#[derive(Clone, Default)]
struct Stats {
    queue_drops: u64,
    other_flushes: u64,
    last_drop: Option<Instant>,
    links: Vec<Link>,
    error: Option<String>,
    omitted_links: u64,
    malformed_reports: u64,
}

fn field<T: std::str::FromStr>(line: &str, marker: &str) -> Option<T> {
    line.split_once(marker)?
        .1
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == ',' || c == '%')
        .next()?
        .parse()
        .ok()
}

impl Stats {
    fn ingest(&mut self, line: &str) {
        if line.contains("A2DP packet flushed:") {
            if line.contains("Audio Queue full") {
                self.queue_drops = self.queue_drops.saturating_add(1);
            } else {
                self.other_flushes = self.other_flushes.saturating_add(1);
            }
            self.last_drop = Some(Instant::now());
        } else if line.contains("A2DP LinkQualityReport:") {
            let (Some(handle), Some(retransmissions), Some(rssi)) = (
                field(line, "Handle ="),
                field::<f32>(line, "ReTx ="),
                field(line, "RSSI ="),
            ) else {
                self.malformed_reports = self.malformed_reports.saturating_add(1);
                return;
            };
            if !retransmissions.is_finite() || !(0.0..=100.0).contains(&retransmissions) {
                self.malformed_reports = self.malformed_reports.saturating_add(1);
                return;
            }
            let link = Link {
                handle,
                retransmissions,
                rssi,
                updated: Instant::now(),
            };
            if let Some(previous) = self.links.iter_mut().find(|l| l.handle == handle) {
                *previous = link;
            } else if self.links.len() < MAX_BLUETOOTH_LINKS {
                self.links.push(link);
            } else {
                self.omitted_links = self.omitted_links.saturating_add(1);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct BluetoothMonitor {
    child: Option<Child>,
    reader: Option<JoinHandle<()>>,
    stats: Arc<Mutex<Stats>>,
    message: Option<String>,
}

impl BluetoothMonitor {
    fn start(&mut self) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Err("Bluetooth log monitoring is available on macOS only.".into());
        }
        self.stop();
        self.stats = Arc::new(Mutex::new(Stats::default()));
        let mut child = Command::new("/usr/bin/log")
            .args([
                "stream",
                "--style",
                "compact",
                "--level",
                "info",
                "--predicate",
                PREDICATE,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start Bluetooth log reader: {e}"))?;
        let stdout = child.stdout.take().expect("piped log output");
        let stats = Arc::clone(&self.stats);
        let reader = std::thread::Builder::new()
            .name("bluetooth-logs".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let mut stats = stats.lock().unwrap_or_else(|e| e.into_inner());
                    match line {
                        Ok(line) => stats.ingest(&line),
                        Err(error) => {
                            stats.error = Some(format!("Bluetooth log read failed: {error}"));
                            break;
                        }
                    }
                }
            });
        match reader {
            Ok(reader) => self.reader = Some(reader),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Could not start Bluetooth log worker: {error}"));
            }
        }
        self.child = Some(child);
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    pub(crate) fn poll(&mut self) {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.message = Some(format!(
                        "Bluetooth log reader exited ({status}). macOS may restrict log access."
                    ));
                    self.stop();
                }
                Err(error) => self.message = Some(format!("Cannot check log reader: {error}")),
                Ok(None) => {}
            }
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.strong("macOS Bluetooth diagnostics");
        ui.small("System-wide logs, separate from synth buffer counters. No administrator commands or logging profiles are enabled.");
        self.poll();
        ui.horizontal(|ui| {
            if self.child.is_some() {
                if ui.button("Stop Bluetooth monitor").clicked() {
                    self.stop();
                }
            } else if ui
                .add_enabled(
                    cfg!(target_os = "macos"),
                    egui::Button::new("Start Bluetooth monitor"),
                )
                .clicked()
            {
                self.message = self.start().err();
            }
            if ui.button("Clear Bluetooth counters").clicked() {
                *self.stats.lock().unwrap_or_else(|e| e.into_inner()) = Stats::default();
            }
            ui.weak(if self.child.is_some() {
                "Listening · counts since start/clear"
            } else {
                "Stopped"
            });
        });
        if let Some(message) = &self.message {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
        let stats = self.stats.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(error) = &stats.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let color = if stats.last_drop.is_some() {
            ui.visuals().error_fg_color
        } else {
            ui.visuals().text_color()
        };
        ui.colored_label(
            color,
            format!(
                "Queue-full drops: {} · Other packet flushes: {}",
                stats.queue_drops, stats.other_flushes
            ),
        );
        if stats.malformed_reports > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "Malformed Bluetooth reports ignored: {}",
                    stats.malformed_reports
                ),
            );
        }
        if let Some(time) = stats.last_drop {
            ui.small(format!(
                "Last observed drop: {:.0}s ago",
                time.elapsed().as_secs_f32()
            ));
        }
        if stats.links.is_empty() {
            ui.weak(
                "No link reports received. Missing logs do not mean the connection is healthy.",
            );
        }
        for link in &stats.links {
            ui.label(format!(
                "Handle {} · ReTx {:.1}% · RSSI {} dBm · updated {:.0}s ago",
                link.handle,
                link.retransmissions,
                link.rssi,
                link.updated.elapsed().as_secs_f32()
            ));
        }
        if stats.omitted_links > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Connection display limit reached; clear counters to refresh handles.",
            );
        }
        ui.small("macOS may hide device names; handles can change on reconnect. Drops are global log events, not attributed to a speaker or counted as lost PCM frames. ReTx is the latest reported retransmission percentage.");
    }
}

impl Drop for BluetoothMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires access to macOS unified logs"]
    fn system_log_reader_starts_and_is_reaped_on_stop() {
        let mut monitor = BluetoothMonitor::default();
        monitor.start().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(
            monitor
                .child
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_none()
        );
        assert!(monitor.stats.lock().unwrap().error.is_none());
        monitor.stop();
        assert!(monitor.child.is_none());
        assert!(monitor.reader.is_none());
    }

    #[test]
    fn parses_system_drops_and_updates_links_without_guessing_device_names() {
        let mut stats = Stats::default();
        stats.ingest("A2DP packet flushed: Audio Queue full, remove oldest");
        stats.ingest("A2DP packet flushed: L2CAP (chip) flush occured");
        stats
            .ingest("A2DP LinkQualityReport: Handle = 3 ReTx = 33.6% (43 / 128), RSSI = -53, rest");
        stats.ingest("A2DP LinkQualityReport: Handle = 3 ReTx = 0.0% (0 / 128), RSSI = -51, rest");
        stats.ingest("unrelated Audio Queue full");
        assert_eq!((stats.queue_drops, stats.other_flushes), (1, 1));
        assert_eq!(stats.links.len(), 1);
        assert_eq!(stats.links[0].handle, 3);
        assert_eq!(stats.links[0].retransmissions, 0.0);
        assert_eq!(stats.links[0].rssi, -51);
    }

    #[test]
    fn ignores_malformed_reports_and_bounds_connection_storage() {
        let mut stats = Stats::default();
        for line in [
            "A2DP LinkQualityReport: Handle = 1",
            "A2DP LinkQualityReport: Handle = 1 ReTx = NaN RSSI = -50",
        ] {
            stats.ingest(line);
        }
        assert!(stats.links.is_empty());
        for handle in 0..MAX_BLUETOOTH_LINKS + 2 {
            stats.ingest(&format!(
                "A2DP LinkQualityReport: Handle = {handle} ReTx = 5.0% RSSI = -50"
            ));
        }
        assert_eq!(stats.links.len(), MAX_BLUETOOTH_LINKS);
        assert_eq!(stats.omitted_links, 2);
    }
}
