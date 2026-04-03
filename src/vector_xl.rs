use anyhow::{anyhow, Result};
use libloading::Library;
use std::ffi::{c_char, c_uint, c_void, CStr, CString};
use std::sync::Arc;

// Vector XL API type aliases
pub type XLstatus = i32;
pub type XLportHandle = i64;
pub type XLaccess = u64;

pub const XL_SUCCESS: XLstatus = 0;
pub const XL_BUS_TYPE_CAN: c_uint = 0x00000001;
pub const XL_INTERFACE_VERSION_V3: c_uint = 3;
pub const XL_INTERFACE_VERSION_V4: c_uint = 4;
pub const XL_ACTIVATE_RESET_CLOCK: c_uint = 8;

// --- Classic CAN constants and structures ---

pub const XL_TRANSMIT_MSG: u8 = 0x0A;
pub const XL_MAX_MSG_LEN: usize = 8;

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct XLcanMsg {
    pub id: u32,
    pub flags: u16,
    pub dlc: u16,
    pub data: [u8; XL_MAX_MSG_LEN],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub union XLtagData {
    pub can_msg: XLcanMsg,
    pub raw: [u8; 32],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct XLevent {
    pub tag: u8,
    pub chan_index: u8,
    pub trans_id: u16,
    pub port_handle: u16,
    pub flags: u8,
    pub reserved: u8,
    pub time_stamp: u64,
    pub tag_data: XLtagData,
}

impl Default for XLevent {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

// --- CAN FD constants and structures ---

pub const XL_CAN_EV_TAG_TX_MSG: u16 = 0x0440;
pub const XL_CAN_MAX_DATA_LEN: usize = 64;
pub const XL_CAN_TXMSG_FLAG_EDL: u32 = 0x0001; // FD frame (Extended Data Length)
pub const XL_CAN_TXMSG_FLAG_BRS: u32 = 0x0002; // Bitrate Switch

/// CAN FD transmit message payload
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XLcanFdTxMsg {
    pub can_id: u32,
    pub msg_flags: u32,
    pub dlc: u8,
    pub reserved1: [u8; 7],
    pub data: [u8; XL_CAN_MAX_DATA_LEN],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union XLcanFdTagData {
    pub can_fd_tx_msg: XLcanFdTxMsg,
    pub raw: [u8; 80],
}

/// CAN FD event for xlCanFdTransmit
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XLcanFdEvent {
    pub tag: u16,
    pub trans_id: u16,
    pub channel_index: u8,
    pub reserved: [u8; 3],
    pub tag_data: XLcanFdTagData,
}

impl Default for XLcanFdEvent {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

/// CAN FD configuration for xlCanFdSetConfiguration
#[repr(C)]
#[derive(Clone, Copy)]
pub struct XLcanFdConf {
    pub arbitration_bitrate: u32,
    pub sjw_abr: u32,
    pub tseg1_abr: u32,
    pub tseg2_abr: u32,
    pub data_bitrate: u32,
    pub sjw_dbr: u32,
    pub tseg1_dbr: u32,
    pub tseg2_dbr: u32,
    pub reserved: u32,
}

impl Default for XLcanFdConf {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

/// FD-specific port configuration
pub struct FdConfig {
    pub data_bitrate: u32,
}

// --- XL driver config structures ---

pub const XL_CONFIG_MAX_CHANNELS: usize = 64;

#[repr(C)]
#[derive(Clone)]
pub struct XLchannelConfig {
    pub name: [u8; 32],
    pub hw_type: u32,
    pub hw_index: u32,
    pub hw_channel: u32,
    pub transceiverType: u16,
    pub transceiverState: u16,
    pub configError: u16,
    pub channelIndex: u8,
    pub channelBusCapabilities: u32,
    pub isOnBus: u32,
    pub connectedBusType: u32,
    pub busParams: [u8; 48],
    pub _doNotUse: u32,
    pub driverVersion: u32,
    pub interfaceVersion: u32,
    pub raw_data: [u32; 10],
    pub serialNumber: u32,
    pub articleNumber: u32,
    pub transceiverName: [u8; 32],
    pub specialCabFlags: u32,
    pub dominantTimeout: u32,
    pub dominantRecessiveDelay: u8,
    pub recessiveDominantDelay: u8,
    pub connectionInfo: u8,
    pub currentlyAvailableTimestamps: u8,
    pub minimalSupplyVoltage: u16,
    pub maximalSupplyVoltage: u16,
    pub maximalBaudrate: u32,
    pub fpgaCoreCapabilities: u8,
    pub specialDeviceStatus: u8,
    pub channelBusActiveCapabilities: u16,
    pub breakOffset: u16,
    pub delimiterOffset: u16,
    pub reserved: [u32; 3],
}

#[repr(C)]
pub struct XLdriverConfig {
    pub dll_version: u32,
    pub channel_count: u32,
    pub reserved: [u32; 10],
    pub channel: [XLchannelConfig; XL_CONFIG_MAX_CHANNELS],
}

// --- Function pointer types ---

type FnXlOpenDriver = unsafe extern "C" fn() -> XLstatus;
type FnXlCloseDriver = unsafe extern "C" fn() -> XLstatus;
type FnXlGetDriverConfig = unsafe extern "C" fn(config: *mut XLdriverConfig) -> XLstatus;
type FnXlOpenPort = unsafe extern "C" fn(
    port_handle: *mut XLportHandle,
    app_name: *const c_char,
    access_mask: XLaccess,
    permission_mask: *mut XLaccess,
    rx_queue_size: c_uint,
    xl_interface_version: c_uint,
    bus_type: c_uint,
) -> XLstatus;
type FnXlClosePort = unsafe extern "C" fn(port_handle: XLportHandle) -> XLstatus;
type FnXlActivateChannel =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess, bus_type: c_uint, flags: c_uint) -> XLstatus;
type FnXlDeactivateChannel =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess) -> XLstatus;
type FnXlCanSetChannelBitrate =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess, bitrate: c_uint) -> XLstatus;
type FnXlCanTransmit =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess, count: *mut c_uint, events: *mut c_void) -> XLstatus;
type FnXlGetErrorString = unsafe extern "C" fn(err: XLstatus) -> *const c_char;

// CAN FD function pointer types
type FnXlCanFdSetConfiguration =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess, conf: *mut XLcanFdConf) -> XLstatus;
type FnXlCanFdTransmit =
    unsafe extern "C" fn(port: XLportHandle, access: XLaccess, count: *mut c_uint, events: *mut c_void) -> XLstatus;

// --- VectorXlApi ---

pub struct VectorXlApi {
    _lib: Arc<Library>,
    xl_open_driver: FnXlOpenDriver,
    xl_close_driver: FnXlCloseDriver,
    xl_get_driver_config: FnXlGetDriverConfig,
    xl_open_port: FnXlOpenPort,
    xl_close_port: FnXlClosePort,
    xl_activate_channel: FnXlActivateChannel,
    xl_deactivate_channel: FnXlDeactivateChannel,
    xl_can_set_channel_bitrate: FnXlCanSetChannelBitrate,
    xl_can_transmit: FnXlCanTransmit,
    xl_get_error_string: FnXlGetErrorString,
    // Optional CAN FD functions (may not be available in older drivers)
    xl_can_fd_set_configuration: Option<FnXlCanFdSetConfiguration>,
    xl_can_fd_transmit: Option<FnXlCanFdTransmit>,
}

impl VectorXlApi {
    pub fn load() -> Result<Self> {
        let lib_name = if cfg!(windows) {
            "vxlapi64.dll"
        } else {
            "libvxlapi.so"
        };

        let lib = unsafe { Library::new(lib_name) }
            .map_err(|e| anyhow!("Failed to load Vector XL library '{}': {}", lib_name, e))?;

        // Load required function pointers
        let (f_open_driver, f_close_driver, f_get_driver_config, f_open_port, f_close_port,
             f_activate_channel, f_deactivate_channel, f_can_set_channel_bitrate,
             f_can_transmit, f_get_error_string) = unsafe {
            let f1: FnXlOpenDriver = *lib.get(b"xlOpenDriver\0")?;
            let f2: FnXlCloseDriver = *lib.get(b"xlCloseDriver\0")?;
            let f3: FnXlGetDriverConfig = *lib.get(b"xlGetDriverConfig\0")?;
            let f4: FnXlOpenPort = *lib.get(b"xlOpenPort\0")?;
            let f5: FnXlClosePort = *lib.get(b"xlClosePort\0")?;
            let f6: FnXlActivateChannel = *lib.get(b"xlActivateChannel\0")?;
            let f7: FnXlDeactivateChannel = *lib.get(b"xlDeactivateChannel\0")?;
            let f8: FnXlCanSetChannelBitrate = *lib.get(b"xlCanSetChannelBitrate\0")?;
            let f9: FnXlCanTransmit = *lib.get(b"xlCanTransmit\0")?;
            let f10: FnXlGetErrorString = *lib.get(b"xlGetErrorString\0")?;
            (f1, f2, f3, f4, f5, f6, f7, f8, f9, f10)
        };

        // Load optional CAN FD function pointers
        let (f_can_fd_set_conf, f_can_fd_transmit) = unsafe {
            let fd_conf: Option<FnXlCanFdSetConfiguration> =
                lib.get(b"xlCanFdSetConfiguration\0").ok().map(|s| *s);
            let fd_tx: Option<FnXlCanFdTransmit> =
                lib.get(b"xlCanFdTransmit\0").ok().map(|s| *s);
            (fd_conf, fd_tx)
        };

        unsafe {
            let api = VectorXlApi {
                _lib: Arc::new(lib),
                xl_open_driver: f_open_driver,
                xl_close_driver: f_close_driver,
                xl_get_driver_config: f_get_driver_config,
                xl_open_port: f_open_port,
                xl_close_port: f_close_port,
                xl_activate_channel: f_activate_channel,
                xl_deactivate_channel: f_deactivate_channel,
                xl_can_set_channel_bitrate: f_can_set_channel_bitrate,
                xl_can_transmit: f_can_transmit,
                xl_get_error_string: f_get_error_string,
                xl_can_fd_set_configuration: f_can_fd_set_conf,
                xl_can_fd_transmit: f_can_fd_transmit,
            };

            let status = (api.xl_open_driver)();
            if status != XL_SUCCESS {
                return Err(anyhow!("xlOpenDriver failed: {}", api.error_string(status)));
            }

            Ok(api)
        }
    }

    pub fn has_fd_support(&self) -> bool {
        self.xl_can_fd_set_configuration.is_some() && self.xl_can_fd_transmit.is_some()
    }

    pub fn error_string(&self, status: XLstatus) -> String {
        unsafe {
            let ptr = (self.xl_get_error_string)(status);
            if ptr.is_null() {
                format!("Unknown error ({})", status)
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    pub fn get_driver_config(&self) -> Result<XLdriverConfig> {
        unsafe {
            let mut config: XLdriverConfig = std::mem::zeroed();
            let status = (self.xl_get_driver_config)(&mut config);
            if status != XL_SUCCESS {
                return Err(anyhow!("xlGetDriverConfig failed: {}", self.error_string(status)));
            }
            Ok(config)
        }
    }

    pub fn get_available_channels(&self) -> Result<Vec<HwChannelInfo>> {
        let config = self.get_driver_config()?;
        let mut channels = Vec::new();
        for i in 0..config.channel_count as usize {
            if i >= XL_CONFIG_MAX_CHANNELS {
                break;
            }
            let ch = &config.channel[i];
            let name = String::from_utf8_lossy(&ch.name)
                .trim_end_matches('\0')
                .to_string();
            channels.push(HwChannelInfo {
                index: i as u32,
                name,
                hw_type: ch.hw_type,
                hw_index: ch.hw_index,
                hw_channel: ch.hw_channel,
                serial_number: ch.serialNumber,
            });
        }
        Ok(channels)
    }

    /// Open a CAN port. When `fd_config` is `Some(...)`, opens in CAN FD mode (V4).
    pub fn open_port(
        &self,
        app_name: &str,
        access_mask: XLaccess,
        bitrate: u32,
        fd_config: Option<&FdConfig>,
    ) -> Result<XlPort<'_>> {
        let app_name_c = CString::new(app_name)?;
        let mut port_handle: XLportHandle = -1;
        let mut permission_mask: XLaccess = access_mask;
        let use_fd = fd_config.is_some();

        let interface_version = if use_fd {
            XL_INTERFACE_VERSION_V4
        } else {
            XL_INTERFACE_VERSION_V3
        };

        unsafe {
            let status = (self.xl_open_port)(
                &mut port_handle,
                app_name_c.as_ptr(),
                access_mask,
                &mut permission_mask,
                256,
                interface_version,
                XL_BUS_TYPE_CAN,
            );
            if status != XL_SUCCESS {
                return Err(anyhow!("xlOpenPort failed: {}", self.error_string(status)));
            }

            if permission_mask != 0 {
                if let Some(fd_conf) = fd_config {
                    // CAN FD mode: configure FD parameters
                    let fd_set_conf = self.xl_can_fd_set_configuration.ok_or_else(|| {
                        let _ = (self.xl_close_port)(port_handle);
                        anyhow!("CAN FD not supported by this Vector XL driver version")
                    })?;

                    let mut conf = XLcanFdConf {
                        arbitration_bitrate: bitrate,
                        data_bitrate: fd_conf.data_bitrate,
                        ..Default::default()
                    };
                    let status = fd_set_conf(port_handle, access_mask, &mut conf);
                    if status != XL_SUCCESS {
                        let _ = (self.xl_close_port)(port_handle);
                        return Err(anyhow!(
                            "xlCanFdSetConfiguration failed: {}",
                            self.error_string(status)
                        ));
                    }
                } else {
                    // Classic CAN mode: set bitrate
                    let status = (self.xl_can_set_channel_bitrate)(
                        port_handle,
                        access_mask,
                        bitrate as c_uint,
                    );
                    if status != XL_SUCCESS {
                        let _ = (self.xl_close_port)(port_handle);
                        return Err(anyhow!(
                            "xlCanSetChannelBitrate failed: {}",
                            self.error_string(status)
                        ));
                    }
                }
            }

            // Activate channel
            let status = (self.xl_activate_channel)(
                port_handle,
                access_mask,
                XL_BUS_TYPE_CAN,
                XL_ACTIVATE_RESET_CLOCK,
            );
            if status != XL_SUCCESS {
                let _ = (self.xl_close_port)(port_handle);
                return Err(anyhow!(
                    "xlActivateChannel failed: {}",
                    self.error_string(status)
                ));
            }
        }

        Ok(XlPort {
            api: self,
            port_handle,
            access_mask,
            is_open: true,
            is_fd: use_fd,
        })
    }
}

impl Drop for VectorXlApi {
    fn drop(&mut self) {
        unsafe {
            (self.xl_close_driver)();
        }
    }
}

#[derive(Debug, Clone)]
pub struct HwChannelInfo {
    pub index: u32,
    pub name: String,
    pub hw_type: u32,
    pub hw_index: u32,
    pub hw_channel: u32,
    pub serial_number: u32,
}

impl std::fmt::Display for HwChannelInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Ch{} - {} (SN: {})",
            self.index, self.name, self.serial_number
        )
    }
}

// --- XlPort ---

pub struct XlPort<'a> {
    api: &'a VectorXlApi,
    port_handle: XLportHandle,
    access_mask: XLaccess,
    is_open: bool,
    is_fd: bool,
}

impl<'a> XlPort<'a> {
    /// Transmit a classic CAN frame via xlCanTransmit.
    pub fn transmit(&self, id: u32, data: &[u8], is_extended: bool) -> Result<()> {
        if !self.is_open {
            return Err(anyhow!("Port is not open"));
        }

        let mut event = XLevent::default();
        event.tag = XL_TRANSMIT_MSG;

        let can_id = if is_extended { id | 0x80000000 } else { id };

        unsafe {
            event.tag_data.can_msg = XLcanMsg {
                id: can_id,
                flags: 0,
                dlc: data.len().min(XL_MAX_MSG_LEN) as u16,
                data: {
                    let mut d = [0u8; XL_MAX_MSG_LEN];
                    let len = data.len().min(XL_MAX_MSG_LEN);
                    d[..len].copy_from_slice(&data[..len]);
                    d
                },
            };

            let mut msg_count: c_uint = 1;
            let status = (self.api.xl_can_transmit)(
                self.port_handle,
                self.access_mask,
                &mut msg_count,
                &mut event as *mut XLevent as *mut c_void,
            );

            if status != XL_SUCCESS {
                return Err(anyhow!(
                    "xlCanTransmit failed: {}",
                    self.api.error_string(status)
                ));
            }
        }

        Ok(())
    }

    /// Transmit a CAN FD frame via xlCanFdTransmit.
    pub fn transmit_fd(&self, id: u32, data: &[u8], is_extended: bool, is_brs: bool) -> Result<()> {
        if !self.is_open {
            return Err(anyhow!("Port is not open"));
        }
        if !self.is_fd {
            return Err(anyhow!("Port not opened in CAN FD mode"));
        }

        let fd_transmit = self.api.xl_can_fd_transmit.ok_or_else(|| {
            anyhow!("xlCanFdTransmit not available")
        })?;

        let mut event = XLcanFdEvent::default();
        event.tag = XL_CAN_EV_TAG_TX_MSG;

        let can_id = if is_extended { id | 0x80000000 } else { id };
        let mut msg_flags = XL_CAN_TXMSG_FLAG_EDL; // mark as FD frame
        if is_brs {
            msg_flags |= XL_CAN_TXMSG_FLAG_BRS;
        }

        let dlc = data_len_to_dlc(data.len());

        unsafe {
            event.tag_data.can_fd_tx_msg = XLcanFdTxMsg {
                can_id,
                msg_flags,
                dlc,
                reserved1: [0; 7],
                data: {
                    let mut d = [0u8; XL_CAN_MAX_DATA_LEN];
                    let len = data.len().min(XL_CAN_MAX_DATA_LEN);
                    d[..len].copy_from_slice(&data[..len]);
                    d
                },
            };

            let mut msg_count: c_uint = 1;
            let status = fd_transmit(
                self.port_handle,
                self.access_mask,
                &mut msg_count,
                &mut event as *mut XLcanFdEvent as *mut c_void,
            );

            if status != XL_SUCCESS {
                return Err(anyhow!(
                    "xlCanFdTransmit failed: {}",
                    self.api.error_string(status)
                ));
            }
        }

        Ok(())
    }

    pub fn close(&mut self) -> Result<()> {
        if self.is_open {
            unsafe {
                let _ = (self.api.xl_deactivate_channel)(self.port_handle, self.access_mask);
                let status = (self.api.xl_close_port)(self.port_handle);
                if status != XL_SUCCESS {
                    return Err(anyhow!(
                        "xlClosePort failed: {}",
                        self.api.error_string(status)
                    ));
                }
            }
            self.is_open = false;
        }
        Ok(())
    }
}

impl<'a> Drop for XlPort<'a> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

/// Convert data length to CAN FD DLC code.
fn data_len_to_dlc(len: usize) -> u8 {
    match len {
        0..=8 => len as u8,
        9..=12 => 9,
        13..=16 => 10,
        17..=20 => 11,
        21..=24 => 12,
        25..=32 => 13,
        33..=48 => 14,
        _ => 15,
    }
}
