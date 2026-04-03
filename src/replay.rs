use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::blf_reader::CanMessage;
use crate::can_interface::CanInterface;

pub enum ReplayCommand {
    Start {
        messages: Vec<CanMessage>,
        channel_map: HashMap<u16, usize>, // blf_channel -> interface index
    },
    Pause,
    Resume,
    Stop,
}

#[derive(Debug, Clone)]
pub enum ReplayStatus {
    Started {
        total: usize,
    },
    Progress {
        sent: usize,
        total: usize,
        elapsed_secs: f64,
    },
    Finished {
        sent: usize,
        total: usize,
        elapsed_secs: f64,
    },
    Stopped,
    Error(String),
}

struct ReplayState {
    is_paused: AtomicBool,
    is_stopped: AtomicBool,
}

pub struct ReplayEngine {
    cmd_tx: Sender<ReplayCommand>,
    pub status_rx: Receiver<ReplayStatus>,
    state: Arc<ReplayState>,
}

impl ReplayEngine {
    pub fn new(mut interfaces: Vec<Box<dyn CanInterface>>) -> Self {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let (status_tx, status_rx) = std::sync::mpsc::channel();

        let state = Arc::new(ReplayState {
            is_paused: AtomicBool::new(false),
            is_stopped: AtomicBool::new(false),
        });

        let state_clone = Arc::clone(&state);

        std::thread::spawn(move || {
            replay_worker(cmd_rx, status_tx, &mut interfaces, state_clone);
            // Close all interfaces on exit
            for iface in interfaces.iter_mut() {
                let _ = iface.close();
            }
        });

        ReplayEngine {
            cmd_tx,
            status_rx,
            state,
        }
    }

    pub fn start(&self, messages: Vec<CanMessage>, channel_map: HashMap<u16, usize>) {
        self.state.is_stopped.store(false, Ordering::SeqCst);
        self.state.is_paused.store(false, Ordering::SeqCst);
        let _ = self.cmd_tx.send(ReplayCommand::Start {
            messages,
            channel_map,
        });
    }

    pub fn pause(&self) {
        self.state.is_paused.store(true, Ordering::SeqCst);
    }

    pub fn resume(&self) {
        self.state.is_paused.store(false, Ordering::SeqCst);
    }

    pub fn stop(&self) {
        self.state.is_stopped.store(true, Ordering::SeqCst);
        self.state.is_paused.store(false, Ordering::SeqCst);
    }

    pub fn is_paused(&self) -> bool {
        self.state.is_paused.load(Ordering::SeqCst)
    }
}

fn replay_worker(
    cmd_rx: Receiver<ReplayCommand>,
    status_tx: Sender<ReplayStatus>,
    interfaces: &mut [Box<dyn CanInterface>],
    state: Arc<ReplayState>,
) {
    loop {
        // Wait for a Start command
        let (messages, channel_map) = match cmd_rx.recv() {
            Ok(ReplayCommand::Start {
                messages,
                channel_map,
            }) => (messages, channel_map),
            Ok(ReplayCommand::Stop) | Err(_) => return,
            _ => continue,
        };

        if messages.is_empty() {
            let _ = status_tx.send(ReplayStatus::Finished {
                sent: 0,
                total: 0,
                elapsed_secs: 0.0,
            });
            continue;
        }

        // Filter messages to only include selected channels
        let filtered: Vec<&CanMessage> = messages
            .iter()
            .filter(|m| channel_map.contains_key(&m.channel))
            .collect();

        let total = filtered.len();
        let _ = status_tx.send(ReplayStatus::Started { total });

        if filtered.is_empty() {
            let _ = status_tx.send(ReplayStatus::Finished {
                sent: 0,
                total: 0,
                elapsed_secs: 0.0,
            });
            continue;
        }

        let playback_start = Instant::now();
        let recorded_start_ns = filtered[0].timestamp_ns;
        let mut skipped_duration = Duration::ZERO;
        let mut sent_count: usize = 0;
        let mut had_error = false;

        for msg in &filtered {
            // Check for stop
            if state.is_stopped.load(Ordering::SeqCst) {
                let _ = status_tx.send(ReplayStatus::Stopped);
                break;
            }

            // Check for incoming commands
            if let Ok(cmd) = cmd_rx.try_recv() {
                match cmd {
                    ReplayCommand::Stop => {
                        state.is_stopped.store(true, Ordering::SeqCst);
                        let _ = status_tx.send(ReplayStatus::Stopped);
                        break;
                    }
                    ReplayCommand::Pause => {
                        state.is_paused.store(true, Ordering::SeqCst);
                    }
                    ReplayCommand::Resume => {
                        state.is_paused.store(false, Ordering::SeqCst);
                    }
                    _ => {}
                }
            }

            // Handle pause
            if state.is_paused.load(Ordering::SeqCst) {
                let pause_start = Instant::now();
                while state.is_paused.load(Ordering::SeqCst)
                    && !state.is_stopped.load(Ordering::SeqCst)
                {
                    // Also check for commands during pause
                    if let Ok(cmd) = cmd_rx.try_recv() {
                        match cmd {
                            ReplayCommand::Resume => {
                                state.is_paused.store(false, Ordering::SeqCst);
                            }
                            ReplayCommand::Stop => {
                                state.is_stopped.store(true, Ordering::SeqCst);
                            }
                            _ => {}
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                skipped_duration += pause_start.elapsed();

                if state.is_stopped.load(Ordering::SeqCst) {
                    let _ = status_tx.send(ReplayStatus::Stopped);
                    break;
                }
            }

            // Timing: compute target time relative to playback start
            let msg_offset_ns = msg.timestamp_ns.saturating_sub(recorded_start_ns);
            let target_duration = Duration::from_nanos(msg_offset_ns) + skipped_duration;
            let elapsed = playback_start.elapsed();

            if target_duration > elapsed {
                let sleep_time = target_duration - elapsed;
                if sleep_time > Duration::from_micros(100) {
                    std::thread::sleep(sleep_time);
                }
            }

            // Send the CAN message
            if let Some(&iface_idx) = channel_map.get(&msg.channel) {
                if iface_idx < interfaces.len() {
                    if let Err(e) =
                        interfaces[iface_idx].send(msg.arbitration_id, &msg.data, msg.is_extended, msg.is_fd, msg.is_brs)
                    {
                        let _ = status_tx.send(ReplayStatus::Error(format!(
                            "Send error on ch{}: {}",
                            msg.channel, e
                        )));
                        had_error = true;
                        break;
                    }
                }
            }

            sent_count += 1;

            // Send progress update every 100 messages
            if sent_count % 100 == 0 {
                let actual_elapsed = playback_start.elapsed() - skipped_duration;
                let _ = status_tx.send(ReplayStatus::Progress {
                    sent: sent_count,
                    total,
                    elapsed_secs: actual_elapsed.as_secs_f64(),
                });
            }
        }

        // Final status
        if !state.is_stopped.load(Ordering::SeqCst) && !had_error {
            let actual_elapsed = playback_start.elapsed() - skipped_duration;
            let _ = status_tx.send(ReplayStatus::Finished {
                sent: sent_count,
                total,
                elapsed_secs: actual_elapsed.as_secs_f64(),
            });

            // Desktop notification
            let _ = notify_rust::Notification::new()
                .summary("BLF CAN Sender")
                .body(&format!(
                    "送信完了: {} / {} メッセージ ({:.1}秒)",
                    sent_count,
                    total,
                    actual_elapsed.as_secs_f64()
                ))
                .show();
        }
    }
}
