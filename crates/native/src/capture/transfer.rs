use devicesteer_core::Clipboard;
use std::hash::{DefaultHasher, Hash, Hasher};

// Limit clipboard allocations on both sides, including unexpected data from another app.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_TEXT: usize = 1024 * 1024;

pub fn shareable(value: &Clipboard) -> bool {
    match value {
        Clipboard::Text(t) => !t.is_empty() && t.len() <= MAX_TEXT && !t.contains('\0'),
        Clipboard::Image { bytes, .. } => !bytes.is_empty() && bytes.len() <= MAX_BYTES,
        Clipboard::Empty | Clipboard::Other => false,
    }
}

pub fn fingerprint(value: &Clipboard) -> u64 {
    let mut hash = DefaultHasher::new();
    value.kind().hash(&mut hash);
    match value {
        Clipboard::Text(t) => t.hash(&mut hash),
        Clipboard::Image { bytes, .. } => bytes.hash(&mut hash),
        _ => {}
    }
    hash.finish()
}

/// Only change counters and a fingerprint of the last device item live past a transfer.
/// The first observation when enabling sync is a baseline, never a copy.
#[derive(Default)]
pub struct State {
    pub pc: u32,
    count: Option<i64>,
    last: Option<u64>,
}

impl State {
    pub fn at(pc: u32) -> Self {
        Self {
            pc,
            ..Default::default()
        }
    }

    pub fn sent(&mut self, pc: u32, hash: u64) {
        self.pc = pc;
        self.last = Some(hash);
        // The device's counter can advance more than once. Match the echoed item
        // against what was sent before accepting the next counter.
        self.count = None;
    }

    pub fn unchanged(&mut self, count: i64) -> bool {
        if self.count.is_none() && self.last.is_none() {
            self.count = Some(count);
        }
        self.count == Some(count)
    }

    pub fn received(&mut self, count: Option<i64>, hash: u64) -> bool {
        let changed = self.last != Some(hash) && (self.count.is_some() || self.last.is_some());
        self.count = count;
        self.last = Some(hash);
        changed
    }
}

pub fn decode_text(bytes: &[u8]) -> Option<String> {
    // Never include padding after the NUL, nor read beyond a malformed handle.
    let words = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    let end = words.clone().position(|n| n == 0)?;
    String::from_utf16(&words.take(end).collect::<Vec<_>>()).ok()
}

pub fn encode_text(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Windows stores a packed DIB without the 14-byte BMP file header. Keep the
/// original row order and bit masks for Windows Imaging Component to interpret.
pub fn bitmap(dib: &[u8]) -> Option<Vec<u8>> {
    let field = |i| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let size = field(0)?;
    let depth = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let compression = field(16)?;
    if !matches!(size, 40 | 52 | 56 | 108 | 124)
        || !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32)
        || !matches!(compression, 0 | 3)
    {
        return None;
    }
    let colors = match field(32)? {
        0 if depth <= 8 => 1 << depth,
        n => n,
    };
    let masks = if size == 40 && compression == 3 {
        12
    } else {
        0
    };
    let offset = (14 + size + masks).checked_add(colors.checked_mul(4)?)?;
    let length = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    if offset >= length {
        return None;
    }
    let mut bmp = Vec::with_capacity(length as usize);
    bmp.extend(b"BM");
    bmp.extend(length.to_le_bytes());
    bmp.extend([0; 4]);
    bmp.extend(offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

pub fn dib_header(width: u32, height: u32) -> Vec<u8> {
    let mut header = vec![0; 40];
    header[0..4].copy_from_slice(&40u32.to_le_bytes());
    header[4..8].copy_from_slice(&width.to_le_bytes());
    header[8..12].copy_from_slice(&(-(height as i32)).to_le_bytes()); // top-down
    header[12] = 1;
    header[14] = 32;
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_unicode_has_one_terminator_and_never_returns_padding() {
        let original = "line\r\n\u{d55c}\u{1f34e}";
        let mut data = encode_text(original);
        assert_eq!(decode_text(&data[..data.len() - 1]), None);
        data.extend([1, 2, 3, 4]);
        assert_eq!(decode_text(&data).as_deref(), Some(original));
        assert_eq!(decode_text(&[0, 216, 0, 0]), None);
    }

    #[test]
    fn unsupported_or_partial_values_never_clear_the_destination() {
        assert!(!shareable(&Clipboard::Other));
        assert!(!shareable(&Clipboard::Empty));
        assert!(!shareable(&Clipboard::Text(String::new())));
        assert!(!shareable(&Clipboard::Text("truncated\0value".into())));
    }

    #[test]
    fn sync_never_sends_old_data_or_echoes_a_local_write() {
        let mut state = State::at(10);
        assert!(state.unchanged(9));
        assert!(!state.unchanged(10));
        let phone = fingerprint(&Clipboard::Text("phone".into()));
        assert!(state.received(Some(10), phone));
        assert!(state.unchanged(10));
        let pc = fingerprint(&Clipboard::Image {
            uti: "public.png".into(),
            bytes: vec![1, 2, 3],
        });
        state.sent(12, pc);
        assert_eq!(state.pc, 12);
        assert!(!state.unchanged(14));
        assert!(!state.received(Some(14), pc));
        assert!(state.received(Some(15), phone));
        let mut without_count = State::at(12);
        assert!(!without_count.received(None, pc));
        assert!(without_count.received(None, phone));
        assert!(!without_count.received(None, phone));
    }

    #[test]
    fn dib_roundtrip_preserves_top_down_order_and_rejects_invalid_offsets() {
        let mut dib = dib_header(1, 2);
        assert!(bitmap(&dib).is_none());
        dib.extend([1, 2, 3, 255, 4, 5, 6, 255]);
        let bmp = bitmap(&dib).unwrap();
        assert_eq!(bmp[10..14], 54u32.to_le_bytes());
        assert_eq!(bmp[22..26], (-2i32).to_le_bytes());
        assert_eq!(bmp[14..], dib);
        dib[32..36].fill(255);
        assert!(bitmap(&dib).is_none());
        assert!(bitmap(&[]).is_none());
    }
}
