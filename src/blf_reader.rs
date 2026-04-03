use std::io::{Read, Seek, SeekFrom};
use anyhow::{anyhow, Result};
use std::collections::BTreeMap;

// BLF object type IDs
const OBJ_CAN_MESSAGE: u32 = 1;
const OBJ_LOG_CONTAINER: u32 = 10;
const OBJ_CAN_MESSAGE2: u32 = 86;
const OBJ_CAN_FD_MESSAGE: u32 = 100;
const OBJ_CAN_FD_MESSAGE_64: u32 = 101;

// Bit 31 of arbitration_id indicates extended (29-bit) ID
const CAN_ID_EXT_FLAG: u32 = 0x80000000;

#[derive(Debug, Clone)]
pub struct CanMessage {
    pub timestamp_ns: u64,
    pub channel: u16,
    pub arbitration_id: u32,
    pub data: Vec<u8>,
    pub dlc: u8,
    pub is_extended: bool,
    pub is_fd: bool,
    pub is_brs: bool,
}

#[derive(Debug, Clone)]
pub struct BlfInfo {
    pub filepath: String,
    pub channels: BTreeMap<u16, usize>, // channel_id -> message_count
    pub total_messages: usize,
    pub duration_secs: f64,
    pub messages: Vec<CanMessage>,
    pub has_fd: bool,
}

// ---------------------------------------------------------------------------
// Low-level read helpers
// ---------------------------------------------------------------------------

fn rd_u16(d: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([d[off], d[off + 1]])
}

fn rd_u32(d: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]])
}

fn rd_u64(d: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(d[off..off + 8].try_into().unwrap())
}

fn read_u16_le(r: &mut impl Read) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_u32_le(r: &mut impl Read) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_bytes(r: &mut impl Read, n: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

// ---------------------------------------------------------------------------
// Object base header: LOBJ(4) + header_size(2) + header_version(2) +
//                     object_size(4) + object_type(4) = 16 bytes
// ---------------------------------------------------------------------------

struct ObjBase {
    object_size: u32,
    object_type: u32,
}

/// Scan for the next LOBJ magic and read the base header fields.
fn read_obj_base(r: &mut impl Read) -> Result<ObjBase> {
    let mut w = [0u8; 4];
    r.read_exact(&mut w)?;

    let mut scanned = 0u32;
    while &w != b"LOBJ" {
        w[0] = w[1];
        w[1] = w[2];
        w[2] = w[3];
        let mut b = [0u8; 1];
        r.read_exact(&mut b)?;
        w[3] = b[0];
        scanned += 1;
        if scanned > 4096 {
            return Err(anyhow!("LOBJ magic not found after scanning {} bytes", scanned));
        }
    }

    let _header_size = read_u16_le(r)?;
    let _header_version = read_u16_le(r)?;
    let object_size = read_u32_le(r)?;
    let object_type = read_u32_le(r)?;

    Ok(ObjBase {
        object_size,
        object_type,
    })
}

// ---------------------------------------------------------------------------
// CAN message parsers
//
// The data slice starts right after the 16-byte object base header and
// contains: ObjectHeader V1 (16 bytes) followed by type-specific fields.
//
// ObjectHeader V1: flags(4) + client_index(2) + version(2) + timestamp_ns(8)
// ---------------------------------------------------------------------------

fn timestamp_from_header(data: &[u8]) -> u64 {
    if data.len() >= 16 {
        rd_u64(data, 8)
    } else {
        0
    }
}

/// CAN_MESSAGE (type 1) / CAN_MESSAGE2 (type 86)
/// After ObjectHeader(16): channel(2) + flags(1) + dlc(1) + id(4) + data(8)
fn parse_classic_can(data: &[u8]) -> Option<CanMessage> {
    if data.len() < 32 {
        return None;
    }
    let ts = timestamp_from_header(data);
    let p = &data[16..];
    let channel = rd_u16(p, 0);
    let dlc = p[3];
    let raw_id = rd_u32(p, 4);
    let is_ext = (raw_id & CAN_ID_EXT_FLAG) != 0;
    let arb_id = raw_id & 0x1FFFFFFF;
    let len = (dlc as usize).min(8).min(p.len().saturating_sub(8));

    Some(CanMessage {
        timestamp_ns: ts,
        channel,
        arbitration_id: arb_id,
        data: p[8..8 + len].to_vec(),
        dlc,
        is_extended: is_ext,
        is_fd: false,
        is_brs: false,
    })
}

/// CAN_FD_MESSAGE (type 100)
/// After ObjectHeader(16): channel(2) + flags(1) + dlc(1) + id(4) +
///   frame_length(4) + bit_count(1) + fd_flags(1) + valid_bytes(1) + pad(5) + data(≤64)
fn parse_can_fd(data: &[u8]) -> Option<CanMessage> {
    // 16 (ObjectHeader) + 20 (fixed fields before data) = 36 minimum
    if data.len() < 36 {
        return None;
    }
    let ts = timestamp_from_header(data);
    let p = &data[16..];
    let channel = rd_u16(p, 0);
    let dlc = p[3];
    let raw_id = rd_u32(p, 4);
    let fd_flags = p[13]; // bit 0: EDL, bit 1: BRS, bit 2: ESI
    let valid_bytes = p[14] as usize;
    let is_ext = (raw_id & CAN_ID_EXT_FLAG) != 0;
    let is_brs = (fd_flags & 0x02) != 0;
    let arb_id = raw_id & 0x1FFFFFFF;
    let data_start = 20; // 2+1+1+4+4+1+1+1+5
    let data_end = (data_start + valid_bytes).min(p.len());

    Some(CanMessage {
        timestamp_ns: ts,
        channel,
        arbitration_id: arb_id,
        data: if data_end > data_start {
            p[data_start..data_end].to_vec()
        } else {
            vec![]
        },
        dlc,
        is_extended: is_ext,
        is_fd: true,
        is_brs,
    })
}

/// CAN_FD_MESSAGE_64 (type 101)
/// After ObjectHeader(16): channel(1) + dlc(1) + valid_len(1) + tx_count(1) +
///   id(4) + frame_length(4) + flags(4) + arb_bitrate(4) + data_bitrate(4) +
///   time_offset_brs(4) + time_offset_crc_del(4) + bit_count(2) + direction(1) +
///   ext_data_offset(1) + crc(4) = 40 bytes, then data
fn parse_can_fd_64(data: &[u8]) -> Option<CanMessage> {
    // 16 + 40 = 56 minimum
    if data.len() < 56 {
        return None;
    }
    let ts = timestamp_from_header(data);
    let p = &data[16..];
    let channel = p[0] as u16;
    let dlc = p[1];
    let valid_len = p[2] as usize;
    let raw_id = rd_u32(p, 4);
    let flags = rd_u32(p, 12); // bit 12: FD, bit 13: BRS, bit 14: ESI
    let is_ext = (raw_id & CAN_ID_EXT_FLAG) != 0;
    let is_brs = (flags & 0x2000) != 0;
    let arb_id = raw_id & 0x1FFFFFFF;
    let data_start = 40;
    let data_end = (data_start + valid_len).min(p.len());

    Some(CanMessage {
        timestamp_ns: ts,
        channel,
        arbitration_id: arb_id,
        data: if data_end > data_start {
            p[data_start..data_end].to_vec()
        } else {
            vec![]
        },
        dlc,
        is_extended: is_ext,
        is_fd: true,
        is_brs,
    })
}

/// Dispatch to the right parser based on object type.
fn try_parse_message(obj_type: u32, data: &[u8]) -> Option<CanMessage> {
    match obj_type {
        OBJ_CAN_MESSAGE | OBJ_CAN_MESSAGE2 => parse_classic_can(data),
        OBJ_CAN_FD_MESSAGE => parse_can_fd(data),
        OBJ_CAN_FD_MESSAGE_64 => parse_can_fd_64(data),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// LogContainer decompression
//
// Layout (after object base header): the remaining bytes in the object are
// NOT a standard ObjectHeader – they use a container-specific layout:
//   compression_method(2) + reserved(6) + uncompressed_size(4) + reserved(4)
//   = 16 bytes, followed by compressed (or raw) payload.
// ---------------------------------------------------------------------------

fn decompress_log_container(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 16 {
        return Err(anyhow!("LogContainer too short"));
    }
    let compression = rd_u16(data, 0);
    let uncompressed_size = rd_u32(data, 8) as usize;
    let payload = &data[16..];

    match compression {
        0 => Ok(payload.to_vec()),
        2 => {
            let mut decoder = flate2::read::ZlibDecoder::new(payload);
            let mut out = Vec::with_capacity(uncompressed_size);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
        _ => Err(anyhow!("Unknown compression method: {}", compression)),
    }
}

/// Parse inner objects from a decompressed LogContainer buffer.
/// Returns the remaining unparsed bytes (may span into the next container).
fn parse_inner_objects(buf: &[u8], messages: &mut Vec<CanMessage>) -> Vec<u8> {
    let mut pos = 0;

    while pos + 16 <= buf.len() {
        // Scan for LOBJ magic
        if buf[pos..pos + 4] != *b"LOBJ" {
            pos += 1;
            continue;
        }

        let object_size = rd_u32(buf, pos + 8) as usize;
        let object_type = rd_u32(buf, pos + 12);

        if object_size < 16 {
            pos += 4; // skip malformed marker
            continue;
        }

        if pos + object_size > buf.len() {
            // Incomplete object – return remaining bytes for next container
            break;
        }

        let obj_data = &buf[pos + 16..pos + object_size];
        if let Some(msg) = try_parse_message(object_type, obj_data) {
            messages.push(msg);
        }

        pos += object_size;
    }

    buf[pos..].to_vec()
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

pub fn load_blf(filepath: &str) -> Result<BlfInfo> {
    let file = std::fs::File::open(filepath)
        .map_err(|e| anyhow!("Failed to open '{}': {}", filepath, e))?;
    let mut reader = std::io::BufReader::new(file);

    // Validate LOGG file header
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|_| anyhow!("File too short to be a BLF file"))?;
    if &magic != b"LOGG" {
        return Err(anyhow!("Not a valid BLF file (expected LOGG header)"));
    }
    let stats_size = read_u32_le(&mut reader)?;
    reader.seek(SeekFrom::Start(stats_size as u64))?;

    let mut messages = Vec::new();
    let mut prev_container_data: Vec<u8> = Vec::new();

    loop {
        let base = match read_obj_base(&mut reader) {
            Ok(b) => b,
            Err(_) => break, // EOF or scan failure
        };

        let remaining = (base.object_size as usize).saturating_sub(16);
        if remaining == 0 {
            continue;
        }

        let data = match read_bytes(&mut reader, remaining) {
            Ok(d) => d,
            Err(_) => break, // EOF mid-object
        };

        if base.object_type == OBJ_LOG_CONTAINER {
            if let Ok(decompressed) = decompress_log_container(&data) {
                let combined = if prev_container_data.is_empty() {
                    decompressed
                } else {
                    let mut c = std::mem::take(&mut prev_container_data);
                    c.extend(decompressed);
                    c
                };
                prev_container_data = parse_inner_objects(&combined, &mut messages);
            }
        } else if let Some(msg) = try_parse_message(base.object_type, &data) {
            messages.push(msg);
        }
    }

    // Sort by timestamp
    messages.sort_by_key(|m| m.timestamp_ns);

    // Collect stats
    let has_fd = messages.iter().any(|m| m.is_fd);
    let mut channels = BTreeMap::new();
    for msg in &messages {
        *channels.entry(msg.channel).or_insert(0) += 1;
    }
    let duration_secs = if messages.len() >= 2 {
        (messages.last().unwrap().timestamp_ns - messages.first().unwrap().timestamp_ns) as f64
            / 1_000_000_000.0
    } else {
        0.0
    };

    Ok(BlfInfo {
        filepath: filepath.to_string(),
        channels,
        total_messages: messages.len(),
        duration_secs,
        messages,
        has_fd,
    })
}
