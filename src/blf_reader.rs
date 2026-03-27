use ablf::{BlfFile, ObjectTypes};
use anyhow::{anyhow, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufReader;

#[derive(Debug, Clone)]
pub struct CanMessage {
    pub timestamp_ns: u64,
    pub channel: u16,
    pub arbitration_id: u32,
    pub data: Vec<u8>,
    pub is_extended: bool,
}

#[derive(Debug, Clone)]
pub struct BlfInfo {
    pub filepath: String,
    pub channels: BTreeMap<u16, usize>, // channel_id -> message_count
    pub total_messages: usize,
    pub duration_secs: f64,
    pub messages: Vec<CanMessage>,
}

pub fn load_blf(filepath: &str) -> Result<BlfInfo> {
    let file = File::open(filepath)
        .map_err(|e| anyhow!("Failed to open BLF file '{}': {}", filepath, e))?;
    let reader = BufReader::new(file);

    let blf = BlfFile::from_reader(reader)
        .map_err(|e| anyhow!("Failed to parse BLF file: {}", e.0))?;

    if !blf.is_valid() {
        return Err(anyhow!("Invalid BLF file: {}", filepath));
    }

    let mut messages = Vec::new();
    let mut channels: BTreeMap<u16, usize> = BTreeMap::new();

    for obj in blf {
        match obj.data {
            ObjectTypes::CanMessage86(msg) => {
                let is_extended = (msg.id & 0x80000000) != 0;
                let arb_id = msg.id & 0x1FFFFFFF;

                messages.push(CanMessage {
                    timestamp_ns: msg.header.timestamp_ns,
                    channel: msg.channel,
                    arbitration_id: arb_id,
                    data: msg.data,
                    is_extended,
                });

                *channels.entry(msg.channel).or_insert(0) += 1;
            }
            _ => {}
        }
    }

    // Sort by timestamp
    messages.sort_by_key(|m| m.timestamp_ns);

    let duration_secs = if messages.len() >= 2 {
        let first = messages.first().unwrap().timestamp_ns;
        let last = messages.last().unwrap().timestamp_ns;
        (last - first) as f64 / 1_000_000_000.0
    } else {
        0.0
    };

    let total_messages = messages.len();

    Ok(BlfInfo {
        filepath: filepath.to_string(),
        channels,
        total_messages,
        duration_secs,
        messages,
    })
}
