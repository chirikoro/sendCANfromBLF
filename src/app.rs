use eframe::egui;
use std::collections::HashMap;

use crate::blf_reader::{self, BlfInfo};
use crate::can_interface::{InterfaceType, VectorXlCanInterface, VirtualCanInterface};
use crate::replay::{ReplayEngine, ReplayStatus};
use crate::vector_xl::{FdConfig, VectorXlApi};

const BITRATE_OPTIONS: &[u32] = &[125_000, 250_000, 500_000, 1_000_000];
const DATA_BITRATE_OPTIONS: &[u32] = &[1_000_000, 2_000_000, 4_000_000, 5_000_000, 8_000_000];

#[derive(Clone)]
struct ChannelConfig {
    blf_channel: u16,
    message_count: usize,
    enabled: bool,
    interface_type: InterfaceType,
    hw_channel_index: u32,
    bitrate_index: usize,       // index into BITRATE_OPTIONS
    use_fd: bool,               // CAN FD mode
    data_bitrate_index: usize,  // index into DATA_BITRATE_OPTIONS
}

enum AppState {
    Idle,
    Loading,
    Ready,
    Playing,
    Paused,
    Finished,
}

pub struct App {
    // File
    blf_path: String,
    blf_info: Option<BlfInfo>,
    load_error: Option<String>,

    // Channel config
    channel_configs: Vec<ChannelConfig>,
    vector_channels: Vec<String>, // display names for Vector HW channels
    vector_api: Option<VectorXlApi>,
    vector_api_error: Option<String>,

    // Replay
    replay_engine: Option<ReplayEngine>,
    state: AppState,
    progress_sent: usize,
    progress_total: usize,
    progress_elapsed: f64,

    // Log
    log_messages: Vec<String>,

    // Background loading
    load_thread: Option<std::thread::JoinHandle<Result<BlfInfo, String>>>,
}

impl App {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        // Try to load Vector XL API
        let (vector_api, vector_channels, vector_api_error) = match VectorXlApi::load() {
            Ok(api) => {
                let channels = match api.get_available_channels() {
                    Ok(chs) => chs.iter().map(|c| c.to_string()).collect(),
                    Err(_) => vec![],
                };
                (Some(api), channels, None)
            }
            Err(e) => (None, vec![], Some(format!("{}", e))),
        };

        App {
            blf_path: String::new(),
            blf_info: None,
            load_error: None,
            channel_configs: Vec::new(),
            vector_channels,
            vector_api,
            vector_api_error,
            replay_engine: None,
            state: AppState::Idle,
            progress_sent: 0,
            progress_total: 0,
            progress_elapsed: 0.0,
            log_messages: vec!["Application started.".to_string()],
            load_thread: None,
        }
    }

    fn add_log(&mut self, msg: &str) {
        let timestamp = chrono_like_now();
        self.log_messages.push(format!("[{}] {}", timestamp, msg));
    }

    fn browse_file(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("BLF files", &["blf", "BLF"])
            .pick_file()
        {
            let path_str = path.display().to_string();
            self.blf_path = path_str.clone();
            self.blf_info = None;
            self.channel_configs.clear();
            self.load_error = None;
            self.state = AppState::Loading;
            self.add_log(&format!("Loading: {}", path_str));

            // Load in background thread
            let filepath = path_str.clone();
            self.load_thread = Some(std::thread::spawn(move || {
                blf_reader::load_blf(&filepath).map_err(|e| format!("{}", e))
            }));
        }
    }

    fn on_blf_loaded(&mut self, info: BlfInfo) {
        self.add_log(&format!(
            "Loaded: {} channels, {} messages, {:.1}s",
            info.channels.len(),
            info.total_messages,
            info.duration_secs
        ));

        let has_fd = info.has_fd;

        // Create channel configs
        self.channel_configs = info
            .channels
            .iter()
            .enumerate()
            .map(|(i, (&ch_id, &count))| ChannelConfig {
                blf_channel: ch_id,
                message_count: count,
                enabled: i < 2, // Enable first 2 channels by default
                interface_type: if self.vector_api.is_some() {
                    InterfaceType::VectorXL
                } else {
                    InterfaceType::Virtual
                },
                hw_channel_index: i.min(1) as u32,
                bitrate_index: 2,           // 500000 default
                use_fd: has_fd,             // auto-enable FD if BLF contains FD messages
                data_bitrate_index: 1,      // 2000000 default
            })
            .collect();

        self.blf_info = Some(info);
        self.state = AppState::Ready;
    }

    fn enabled_count(&self) -> usize {
        self.channel_configs.iter().filter(|c| c.enabled).count()
    }

    fn start_replay(&mut self) {
        if self.blf_info.is_none() {
            return;
        }

        // Collect enabled configs (clone to avoid borrow issues)
        let enabled: Vec<ChannelConfig> = self
            .channel_configs
            .iter()
            .filter(|c| c.enabled)
            .cloned()
            .collect();

        if enabled.is_empty() {
            self.add_log("Error: No channels enabled");
            return;
        }

        // Create interfaces
        let mut interfaces: Vec<Box<dyn crate::can_interface::CanInterface>> = Vec::new();
        let mut channel_map: HashMap<u16, usize> = HashMap::new();
        let mut log_msgs: Vec<String> = Vec::new();

        for (iface_idx, config) in enabled.iter().enumerate() {
            match config.interface_type {
                InterfaceType::Virtual => {
                    interfaces.push(Box::new(VirtualCanInterface::new()));
                    channel_map.insert(config.blf_channel, iface_idx);
                    log_msgs.push(format!(
                        "Ch{} -> Virtual (bitrate: {})",
                        config.blf_channel,
                        BITRATE_OPTIONS[config.bitrate_index]
                    ));
                }
                InterfaceType::VectorXL => {
                    if let Some(ref api) = self.vector_api {
                        let bitrate = BITRATE_OPTIONS[config.bitrate_index];
                        let fd_config = if config.use_fd {
                            Some(FdConfig {
                                data_bitrate: DATA_BITRATE_OPTIONS[config.data_bitrate_index],
                            })
                        } else {
                            None
                        };
                        match unsafe {
                            VectorXlCanInterface::open(
                                api,
                                config.hw_channel_index,
                                bitrate,
                                fd_config.as_ref(),
                            )
                        } {
                            Ok(iface) => {
                                interfaces.push(Box::new(iface));
                                channel_map.insert(config.blf_channel, iface_idx);
                                let fd_label = if config.use_fd {
                                    format!(
                                        ", FD data: {}",
                                        DATA_BITRATE_OPTIONS[config.data_bitrate_index]
                                    )
                                } else {
                                    String::new()
                                };
                                log_msgs.push(format!(
                                    "Ch{} -> Vector XL Ch{} (bitrate: {}{})",
                                    config.blf_channel, config.hw_channel_index, bitrate, fd_label
                                ));
                            }
                            Err(e) => {
                                log_msgs.push(format!(
                                    "Error opening Vector Ch{}: {}",
                                    config.hw_channel_index, e
                                ));
                                for msg in &log_msgs {
                                    self.add_log(msg);
                                }
                                for mut iface in interfaces {
                                    let _ = iface.close();
                                }
                                return;
                            }
                        }
                    } else {
                        self.add_log("Error: Vector XL API not available");
                        return;
                    }
                }
            }
        }

        for msg in &log_msgs {
            self.add_log(msg);
        }

        let messages = self.blf_info.as_ref().unwrap().messages.clone();
        let engine = ReplayEngine::new(interfaces);
        engine.start(messages, channel_map);

        self.replay_engine = Some(engine);
        self.state = AppState::Playing;
        self.progress_sent = 0;
        self.progress_total = 0;
        self.progress_elapsed = 0.0;
        self.add_log("Playback started");
    }

    fn poll_replay_status(&mut self) {
        // Collect all pending statuses first to avoid borrow issues
        let statuses: Vec<ReplayStatus> = if let Some(ref engine) = self.replay_engine {
            let mut v = Vec::new();
            while let Ok(status) = engine.status_rx.try_recv() {
                v.push(status);
            }
            v
        } else {
            return;
        };

        for status in statuses {
            match status {
                ReplayStatus::Started { total } => {
                    self.progress_total = total;
                }
                ReplayStatus::Progress {
                    sent,
                    total,
                    elapsed_secs,
                } => {
                    self.progress_sent = sent;
                    self.progress_total = total;
                    self.progress_elapsed = elapsed_secs;
                }
                ReplayStatus::Finished {
                    sent,
                    total,
                    elapsed_secs,
                } => {
                    self.progress_sent = sent;
                    self.progress_total = total;
                    self.progress_elapsed = elapsed_secs;
                    self.state = AppState::Finished;
                    self.add_log(&format!(
                        "Completed: {}/{} messages in {:.1}s",
                        sent, total, elapsed_secs
                    ));
                }
                ReplayStatus::Stopped => {
                    self.state = AppState::Ready;
                    self.add_log("Playback stopped");
                }
                ReplayStatus::Error(msg) => {
                    self.state = AppState::Ready;
                    self.add_log(&format!("Error: {}", msg));
                }
            }
        }
    }

    fn check_load_thread(&mut self) {
        if let Some(handle) = self.load_thread.take() {
            if handle.is_finished() {
                match handle.join() {
                    Ok(Ok(info)) => self.on_blf_loaded(info),
                    Ok(Err(e)) => {
                        self.load_error = Some(e.clone());
                        self.state = AppState::Idle;
                        self.add_log(&format!("Load error: {}", e));
                    }
                    Err(_) => {
                        self.load_error = Some("Thread panicked".to_string());
                        self.state = AppState::Idle;
                        self.add_log("Load error: thread panicked");
                    }
                }
            } else {
                // Not finished yet, put it back
                self.load_thread = Some(handle);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll background tasks
        self.check_load_thread();
        self.poll_replay_status();

        // Request repaint during active states
        match self.state {
            AppState::Loading | AppState::Playing => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            _ => {}
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("BLF CAN Sender");
            ui.separator();

            // File selection
            ui.group(|ui| {
                ui.label("File");
                ui.horizontal(|ui| {
                    ui.label("BLF File:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.blf_path)
                            .desired_width(400.0)
                            .interactive(false),
                    );
                    let can_browse = matches!(
                        self.state,
                        AppState::Idle | AppState::Ready | AppState::Finished
                    );
                    if ui
                        .add_enabled(can_browse, egui::Button::new("Browse..."))
                        .clicked()
                    {
                        self.browse_file();
                    }
                });

                if matches!(self.state, AppState::Loading) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Loading BLF file...");
                    });
                }

                if let Some(ref info) = self.blf_info {
                    let fd_label = if info.has_fd { " (CAN FD)" } else { "" };
                    ui.label(format!(
                        "Info: {} channels, {} messages, {:.1}s{}",
                        info.channels.len(),
                        info.total_messages,
                        info.duration_secs,
                        fd_label,
                    ));
                    if info.has_fd {
                        let fd_support = self
                            .vector_api
                            .as_ref()
                            .map_or(false, |api| api.has_fd_support());
                        if fd_support {
                            ui.colored_label(
                                egui::Color32::GREEN,
                                "CAN FD supported by Vector XL driver",
                            );
                        } else if self.vector_api.is_some() {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                "CAN FD not supported by this Vector XL driver version",
                            );
                        }
                    }
                }

                if let Some(ref err) = self.load_error {
                    ui.colored_label(egui::Color32::RED, format!("Error: {}", err));
                }
            });

            ui.add_space(4.0);

            // Channel mapping
            if !self.channel_configs.is_empty() {
                ui.group(|ui| {
                    ui.label("Channel Mapping");

                    if let Some(ref err) = self.vector_api_error {
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            format!("Vector XL: {} (Virtual mode available)", err),
                        );
                    }

                    let is_playing =
                        matches!(self.state, AppState::Playing | AppState::Paused);
                    let enabled_count = self.enabled_count();

                    let configs_len = self.channel_configs.len();
                    for i in 0..configs_len {
                        ui.horizontal(|ui| {
                            let config = &self.channel_configs[i];
                            let label = format!(
                                "BLF Ch {} ({} msgs)",
                                config.blf_channel, config.message_count
                            );
                            ui.label(label);

                            let mut enabled = config.enabled;
                            let can_toggle = !is_playing
                                && (enabled || enabled_count < 2);
                            if ui
                                .add_enabled(can_toggle, egui::Checkbox::new(&mut enabled, "Enable"))
                                .changed()
                            {
                                self.channel_configs[i].enabled = enabled;
                            }
                        });

                        if self.channel_configs[i].enabled {
                            ui.indent(format!("ch_config_{}", i), |ui| {
                                let is_playing = matches!(
                                    self.state,
                                    AppState::Playing | AppState::Paused
                                );

                                ui.horizontal(|ui| {
                                    ui.label("Type:");
                                    let current_type = self.channel_configs[i].interface_type;
                                    egui::ComboBox::from_id_salt(format!("iface_type_{}", i))
                                        .selected_text(current_type.to_string())
                                        .show_ui(ui, |ui| {
                                            for &itype in InterfaceType::ALL {
                                                let selectable = if itype == InterfaceType::VectorXL {
                                                    self.vector_api.is_some()
                                                } else {
                                                    true
                                                };
                                                if selectable {
                                                    ui.add_enabled(!is_playing, egui::SelectableLabel::new(
                                                        current_type == itype,
                                                        itype.to_string(),
                                                    ))
                                                    .clicked()
                                                    .then(|| {
                                                        self.channel_configs[i].interface_type = itype;
                                                    });
                                                }
                                            }
                                        });
                                });

                                if self.channel_configs[i].interface_type == InterfaceType::VectorXL
                                {
                                    ui.horizontal(|ui| {
                                        ui.label("Channel:");
                                        let current_idx =
                                            self.channel_configs[i].hw_channel_index as usize;
                                        let display = if current_idx < self.vector_channels.len() {
                                            &self.vector_channels[current_idx]
                                        } else {
                                            "N/A"
                                        };
                                        egui::ComboBox::from_id_salt(format!("hw_ch_{}", i))
                                            .selected_text(display)
                                            .show_ui(ui, |ui| {
                                                for (idx, name) in
                                                    self.vector_channels.iter().enumerate()
                                                {
                                                    ui.add_enabled(!is_playing, egui::SelectableLabel::new(
                                                        current_idx == idx,
                                                        name,
                                                    ))
                                                    .clicked()
                                                    .then(|| {
                                                        self.channel_configs[i].hw_channel_index =
                                                            idx as u32;
                                                    });
                                                }
                                            });
                                    });
                                }

                                ui.horizontal(|ui| {
                                    ui.label("Bitrate:");
                                    let current_br_idx = self.channel_configs[i].bitrate_index;
                                    let display =
                                        format!("{}", BITRATE_OPTIONS[current_br_idx]);
                                    egui::ComboBox::from_id_salt(format!("bitrate_{}", i))
                                        .selected_text(&display)
                                        .show_ui(ui, |ui| {
                                            for (idx, &br) in
                                                BITRATE_OPTIONS.iter().enumerate()
                                            {
                                                ui.add_enabled(!is_playing, egui::SelectableLabel::new(
                                                    current_br_idx == idx,
                                                    format!("{}", br),
                                                ))
                                                .clicked()
                                                .then(|| {
                                                    self.channel_configs[i].bitrate_index = idx;
                                                });
                                            }
                                        });
                                });

                                // CAN FD settings
                                let blf_has_fd = self.blf_info.as_ref().map_or(false, |info| info.has_fd);
                                if blf_has_fd {
                                    ui.horizontal(|ui| {
                                        let mut use_fd = self.channel_configs[i].use_fd;
                                        if ui
                                            .add_enabled(
                                                !is_playing,
                                                egui::Checkbox::new(&mut use_fd, "CAN FD"),
                                            )
                                            .changed()
                                        {
                                            self.channel_configs[i].use_fd = use_fd;
                                        }

                                        if self.channel_configs[i].use_fd {
                                            ui.label("Data Bitrate:");
                                            let current_dbr_idx =
                                                self.channel_configs[i].data_bitrate_index;
                                            let display = format!(
                                                "{}",
                                                DATA_BITRATE_OPTIONS[current_dbr_idx]
                                            );
                                            egui::ComboBox::from_id_salt(format!(
                                                "data_bitrate_{}",
                                                i
                                            ))
                                            .selected_text(&display)
                                            .show_ui(ui, |ui| {
                                                for (idx, &br) in
                                                    DATA_BITRATE_OPTIONS.iter().enumerate()
                                                {
                                                    ui.add_enabled(
                                                        !is_playing,
                                                        egui::SelectableLabel::new(
                                                            current_dbr_idx == idx,
                                                            format!("{}", br),
                                                        ),
                                                    )
                                                    .clicked()
                                                    .then(|| {
                                                        self.channel_configs[i]
                                                            .data_bitrate_index = idx;
                                                    });
                                                }
                                            });
                                        }
                                    });
                                }
                            });
                        }
                    }

                    if enabled_count >= 2 {
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            "* Maximum 2 channels can be enabled",
                        );
                    }
                });
            }

            ui.add_space(4.0);

            // Playback controls
            if self.blf_info.is_some() {
                ui.group(|ui| {
                    ui.label("Playback");

                    ui.horizontal(|ui| {
                        match self.state {
                            AppState::Ready | AppState::Finished => {
                                if ui.button("Start").clicked() {
                                    self.start_replay();
                                }
                            }
                            AppState::Playing => {
                                if ui.button("Pause").clicked() {
                                    if let Some(ref engine) = self.replay_engine {
                                        engine.pause();
                                        self.state = AppState::Paused;
                                        self.add_log("Paused");
                                    }
                                }
                                if ui.button("Stop").clicked() {
                                    if let Some(ref engine) = self.replay_engine {
                                        engine.stop();
                                    }
                                }
                            }
                            AppState::Paused => {
                                if ui.button("Resume").clicked() {
                                    if let Some(ref engine) = self.replay_engine {
                                        engine.resume();
                                        self.state = AppState::Playing;
                                        self.add_log("Resumed");
                                    }
                                }
                                if ui.button("Stop").clicked() {
                                    if let Some(ref engine) = self.replay_engine {
                                        engine.stop();
                                    }
                                }
                            }
                            _ => {}
                        }
                    });

                    // Progress bar
                    if self.progress_total > 0 {
                        let fraction =
                            self.progress_sent as f32 / self.progress_total as f32;
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .text(format!(
                                    "{} / {} ({:.0}%)",
                                    self.progress_sent,
                                    self.progress_total,
                                    fraction * 100.0
                                ))
                                .animate(matches!(self.state, AppState::Playing)),
                        );
                        ui.label(format!("Elapsed: {:.1}s", self.progress_elapsed));
                    }

                    // Status text
                    let status_text = match self.state {
                        AppState::Idle => "No file loaded",
                        AppState::Loading => "Loading...",
                        AppState::Ready => "Ready",
                        AppState::Playing => "Sending...",
                        AppState::Paused => "Paused",
                        AppState::Finished => "Completed",
                    };
                    ui.label(format!("Status: {}", status_text));
                });
            }

            ui.add_space(4.0);

            // Log
            ui.group(|ui| {
                ui.label("Log");
                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for msg in &self.log_messages {
                            ui.label(msg);
                        }
                    });
            });
        });
    }
}

fn chrono_like_now() -> String {
    use std::time::SystemTime;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let hours = (secs / 3600) % 24;
    let minutes = (secs / 60) % 60;
    let seconds = secs % 60;
    format!("{:02}:{:02}:{:02}", hours, minutes, seconds)
}
