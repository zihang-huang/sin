use byteorder::{ByteOrder, LittleEndian};
use time::{Duration, OffsetDateTime};

pub const PS2MC_DIRENT_LENGTH: usize = 512;
pub const PS2MC_CLUSTER_SIZE: usize = 1024;

pub const DF_READ: u16 = 0x0001;
pub const DF_WRITE: u16 = 0x0002;
pub const DF_EXECUTE: u16 = 0x0004;
pub const DF_RWX: u16 = DF_READ | DF_WRITE | DF_EXECUTE;
pub const DF_FILE: u16 = 0x0010;
pub const DF_DIR: u16 = 0x0020;
pub const DF_0400: u16 = 0x0400;
pub const DF_EXISTS: u16 = 0x8000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Tod {
    pub sec: u8,
    pub min: u8,
    pub hour: u8,
    pub day: u8,
    pub month: u8,
    pub year: u16,
}

impl Tod {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            sec: bytes.get(1).copied().unwrap_or_default(),
            min: bytes.get(2).copied().unwrap_or_default(),
            hour: bytes.get(3).copied().unwrap_or_default(),
            day: bytes.get(4).copied().unwrap_or_default(),
            month: bytes.get(5).copied().unwrap_or_default(),
            year: LittleEndian::read_u16(bytes.get(6..8).unwrap_or(&[0, 0])),
        }
    }

    pub fn to_bytes(self) -> [u8; 8] {
        let mut out = [0_u8; 8];
        out[1] = self.sec;
        out[2] = self.min;
        out[3] = self.hour;
        out[4] = self.day;
        out[5] = self.month;
        LittleEndian::write_u16(&mut out[6..8], self.year);
        out
    }

    pub fn now_jst() -> Self {
        let now = OffsetDateTime::now_utc() + Duration::hours(9);
        Self {
            sec: now.second(),
            min: now.minute(),
            hour: now.hour(),
            day: now.day(),
            month: now.month() as u8,
            year: now.year() as u16,
        }
    }

    pub fn display(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.min, self.sec
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DirEntry {
    pub mode: u16,
    pub unknown: u16,
    pub length: u32,
    pub created: Tod,
    pub fat_cluster: u32,
    pub parent_entry: u32,
    pub modified: Tod,
    pub attr: u32,
    pub name: String,
}

impl DirEntry {
    pub fn unpack(bytes: &[u8]) -> Self {
        let mut name = bytes
            .get(64..PS2MC_DIRENT_LENGTH)
            .unwrap_or_default()
            .to_vec();
        if let Some(pos) = name.iter().position(|&b| b == 0) {
            name.truncate(pos);
        }

        Self {
            mode: LittleEndian::read_u16(&bytes[0..2]),
            unknown: LittleEndian::read_u16(&bytes[2..4]),
            length: LittleEndian::read_u32(&bytes[4..8]),
            created: Tod::from_bytes(&bytes[8..16]),
            fat_cluster: LittleEndian::read_u32(&bytes[16..20]),
            parent_entry: LittleEndian::read_u32(&bytes[20..24]),
            modified: Tod::from_bytes(&bytes[24..32]),
            attr: LittleEndian::read_u32(&bytes[32..36]),
            name: String::from_utf8_lossy(&name).into_owned(),
        }
    }

    pub fn pack(&self) -> [u8; PS2MC_DIRENT_LENGTH] {
        let mut out = [0_u8; PS2MC_DIRENT_LENGTH];
        LittleEndian::write_u16(&mut out[0..2], self.mode);
        LittleEndian::write_u16(&mut out[2..4], self.unknown);
        LittleEndian::write_u32(&mut out[4..8], self.length);
        out[8..16].copy_from_slice(&self.created.to_bytes());
        LittleEndian::write_u32(&mut out[16..20], self.fat_cluster);
        LittleEndian::write_u32(&mut out[20..24], self.parent_entry);
        out[24..32].copy_from_slice(&self.modified.to_bytes());
        LittleEndian::write_u32(&mut out[32..36], self.attr);

        let name_bytes = self.name.as_bytes();
        let len = name_bytes.len().min(PS2MC_DIRENT_LENGTH - 64);
        out[64..64 + len].copy_from_slice(&name_bytes[..len]);
        out
    }

    pub fn exists(&self) -> bool {
        self.mode & DF_EXISTS == DF_EXISTS
    }

    pub fn is_file(&self) -> bool {
        (self.mode & (DF_FILE | DF_DIR | DF_EXISTS)) == (DF_FILE | DF_EXISTS)
    }

    pub fn is_dir(&self) -> bool {
        (self.mode & (DF_FILE | DF_DIR | DF_EXISTS)) == (DF_DIR | DF_EXISTS)
    }
}

pub fn round_up(value: usize, multiple: usize) -> usize {
    if multiple == 0 || value == 0 {
        return value;
    }
    value.div_ceil(multiple) * multiple
}

pub fn zero_terminated(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirent_round_trip() {
        let entry = DirEntry {
            mode: DF_RWX | DF_FILE | DF_EXISTS,
            unknown: 3,
            length: 1234,
            created: Tod {
                sec: 1,
                min: 2,
                hour: 3,
                day: 4,
                month: 5,
                year: 2006,
            },
            fat_cluster: 7,
            parent_entry: 8,
            modified: Tod {
                sec: 9,
                min: 10,
                hour: 11,
                day: 12,
                month: 1,
                year: 2007,
            },
            attr: 99,
            name: "BASLUS-20448-0000D".to_string(),
        };

        let packed = entry.pack();
        let unpacked = DirEntry::unpack(&packed);
        assert_eq!(entry, unpacked);
    }
}
