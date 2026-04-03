use anyhow::Result;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::vector_xl::{FdConfig, VectorXlApi, XlPort};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceType {
    VectorXL,
    Virtual,
}

impl InterfaceType {
    pub const ALL: &'static [InterfaceType] = &[InterfaceType::VectorXL, InterfaceType::Virtual];
}

impl fmt::Display for InterfaceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InterfaceType::VectorXL => write!(f, "Vector XL"),
            InterfaceType::Virtual => write!(f, "Virtual"),
        }
    }
}

pub trait CanInterface: Send {
    fn send(&self, id: u32, data: &[u8], is_extended: bool, is_fd: bool, is_brs: bool) -> Result<()>;
    fn close(&mut self) -> Result<()>;
}

// Virtual CAN interface (for testing without hardware)
pub struct VirtualCanInterface {
    sent_count: Arc<Mutex<usize>>,
}

impl VirtualCanInterface {
    pub fn new() -> Self {
        VirtualCanInterface {
            sent_count: Arc::new(Mutex::new(0)),
        }
    }
}

impl CanInterface for VirtualCanInterface {
    fn send(&self, _id: u32, _data: &[u8], _is_extended: bool, _is_fd: bool, _is_brs: bool) -> Result<()> {
        let mut count = self.sent_count.lock().unwrap();
        *count += 1;
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

// Vector XL CAN interface wrapper
pub struct VectorXlCanInterface {
    port: Option<XlPort<'static>>,
}

impl VectorXlCanInterface {
    /// Opens a Vector XL CAN port.
    /// When `fd_config` is `Some(...)`, opens in CAN FD mode.
    ///
    /// # Safety
    /// The caller must ensure that the `api` reference lives for the lifetime of this struct.
    pub unsafe fn open(
        api: &VectorXlApi,
        channel_index: u32,
        bitrate: u32,
        fd_config: Option<&FdConfig>,
    ) -> Result<Self> {
        let access_mask: u64 = 1u64 << channel_index;
        // Transmute to 'static lifetime - the caller must ensure api outlives this struct
        let api_static: &'static VectorXlApi = std::mem::transmute(api);
        let port = api_static.open_port("BlfCanSender", access_mask, bitrate, fd_config)?;
        Ok(VectorXlCanInterface { port: Some(port) })
    }
}

impl CanInterface for VectorXlCanInterface {
    fn send(&self, id: u32, data: &[u8], is_extended: bool, is_fd: bool, is_brs: bool) -> Result<()> {
        if let Some(ref port) = self.port {
            if is_fd {
                port.transmit_fd(id, data, is_extended, is_brs)
            } else {
                port.transmit(id, data, is_extended)
            }
        } else {
            Err(anyhow::anyhow!("Port is closed"))
        }
    }

    fn close(&mut self) -> Result<()> {
        if let Some(mut port) = self.port.take() {
            XlPort::close(&mut port)?;
        }
        Ok(())
    }
}
