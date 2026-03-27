use anyhow::Result;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::vector_xl::{VectorXlApi, XlPort};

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
    fn send(&self, id: u32, data: &[u8], is_extended: bool) -> Result<()>;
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

    pub fn sent_count(&self) -> usize {
        *self.sent_count.lock().unwrap()
    }
}

impl CanInterface for VirtualCanInterface {
    fn send(&self, _id: u32, _data: &[u8], _is_extended: bool) -> Result<()> {
        let mut count = self.sent_count.lock().unwrap();
        *count += 1;
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        Ok(())
    }
}

// Vector XL CAN interface wrapper
// This owns the XlPort for sending CAN messages.
// The VectorXlApi must outlive this struct.
pub struct VectorXlCanInterface {
    port: Option<XlPort<'static>>,
}

impl VectorXlCanInterface {
    /// Opens a Vector XL CAN port.
    ///
    /// # Safety
    /// The caller must ensure that the `api` reference lives for the lifetime of this struct.
    pub unsafe fn open(api: &VectorXlApi, channel_index: u32, bitrate: u32) -> Result<Self> {
        let access_mask: u64 = 1u64 << channel_index;
        // Transmute to 'static lifetime - the caller must ensure api outlives this struct
        let api_static: &'static VectorXlApi = std::mem::transmute(api);
        let port = api_static.open_port("BlfCanSender", access_mask, bitrate)?;
        Ok(VectorXlCanInterface { port: Some(port) })
    }
}

impl CanInterface for VectorXlCanInterface {
    fn send(&self, id: u32, data: &[u8], is_extended: bool) -> Result<()> {
        if let Some(ref port) = self.port {
            port.transmit(id, data, is_extended)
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
