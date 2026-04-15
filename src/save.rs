use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use byteorder::{LittleEndian, ReadBytesExt};
use crc32fast::Hasher;
use encoding_rs::SHIFT_JIS;
use flate2::read::ZlibDecoder;

use crate::lzari;
use crate::ps2::{
    round_up, zero_terminated, DirEntry, Tod, DF_0400, DF_DIR, DF_EXISTS, DF_FILE, DF_RWX,
    PS2MC_CLUSTER_SIZE, PS2MC_DIRENT_LENGTH,
};

const PS2SAVE_MAX_MAGIC: &[u8] = b"Ps2PowerSave";
const PS2SAVE_SPS_MAGIC: &[u8] = b"\x0d\0\0\0SharkPortSave";
const PS2SAVE_CBS_MAGIC: &[u8] = b"CFU\0";
const PS2SAVE_NPO_MAGIC: &[u8] = b"nPort";

const PS2SAVE_CBS_RC4S: [u8; 256] = [
    0x5f, 0x1f, 0x85, 0x6f, 0x31, 0xaa, 0x3b, 0x18, 0x21, 0xb9, 0xce, 0x1c, 0x07, 0x4c, 0x9c, 0xb4,
    0x81, 0xb8, 0xef, 0x98, 0x59, 0xae, 0xf9, 0x26, 0xe3, 0x80, 0xa3, 0x29, 0x2d, 0x73, 0x51, 0x62,
    0x7c, 0x64, 0x46, 0xf4, 0x34, 0x1a, 0xf6, 0xe1, 0xba, 0x3a, 0x0d, 0x82, 0x79, 0x0a, 0x5c, 0x16,
    0x71, 0x49, 0x8e, 0xac, 0x8c, 0x9f, 0x35, 0x19, 0x45, 0x94, 0x3f, 0x56, 0x0c, 0x91, 0x00, 0x0b,
    0xd7, 0xb0, 0xdd, 0x39, 0x66, 0xa1, 0x76, 0x52, 0x13, 0x57, 0xf3, 0xbb, 0x4e, 0xe5, 0xdc, 0xf0,
    0x65, 0x84, 0xb2, 0xd6, 0xdf, 0x15, 0x3c, 0x63, 0x1d, 0x89, 0x14, 0xbd, 0xd2, 0x36, 0xfe, 0xb1,
    0xca, 0x8b, 0xa4, 0xc6, 0x9e, 0x67, 0x47, 0x37, 0x42, 0x6d, 0x6a, 0x03, 0x92, 0x70, 0x05, 0x7d,
    0x96, 0x2f, 0x40, 0x90, 0xc4, 0xf1, 0x3e, 0x3d, 0x01, 0xf7, 0x68, 0x1e, 0xc3, 0xfc, 0x72, 0xb5,
    0x54, 0xcf, 0xe7, 0x41, 0xe4, 0x4d, 0x83, 0x55, 0x12, 0x22, 0x09, 0x78, 0xfa, 0xde, 0xa7, 0x06,
    0x08, 0x23, 0xbf, 0x0f, 0xcc, 0xc1, 0x97, 0x61, 0xc5, 0x4a, 0xe6, 0xa0, 0x11, 0xc2, 0xea, 0x74,
    0x02, 0x87, 0xd5, 0xd1, 0x9d, 0xb7, 0x7e, 0x38, 0x60, 0x53, 0x95, 0x8d, 0x25, 0x77, 0x10, 0x5e,
    0x9b, 0x7f, 0xd8, 0x6e, 0xda, 0xa2, 0x2e, 0x20, 0x4f, 0xcd, 0x8f, 0xcb, 0xbe, 0x5a, 0xe0, 0xed,
    0x2c, 0x9a, 0xd4, 0xe2, 0xaf, 0xd0, 0xa9, 0xe8, 0xad, 0x7a, 0xbc, 0xa8, 0xf2, 0xee, 0xeb, 0xf5,
    0xa6, 0x99, 0x28, 0x24, 0x6c, 0x2b, 0x75, 0x5d, 0xf8, 0xd3, 0x86, 0x17, 0xfb, 0xc0, 0x7b, 0xb3,
    0x58, 0xdb, 0xc7, 0x4b, 0xff, 0x04, 0x50, 0xe9, 0x88, 0x69, 0xc9, 0x2a, 0xab, 0xfd, 0x5b, 0x1b,
    0x8a, 0xd9, 0xec, 0x27, 0x44, 0x0e, 0x33, 0xc8, 0x6b, 0x93, 0x32, 0x48, 0xb6, 0x30, 0x43, 0xa5,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveFileType {
    Psu,
    Max,
    Cbs,
    Sps,
    Npo,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct SaveFile {
    pub dirent: DirEntry,
    pub files: Vec<(DirEntry, Vec<u8>)>,
}

impl SaveFile {
    pub fn from_path(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
        let kind = detect_file_type(&data);
        if kind == SaveFileType::Unknown {
            bail!(
                "unsupported save container; supported import formats are PSU, MAX, CBS, and SPS/XPS. Raw save member files like `{}` cannot be imported by themselves; you need the full save directory or a packaged save export",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("save file")
            );
        }
        Self::from_detected_bytes(&data, kind)
            .with_context(|| format!("failed to import {}", path.display()))
    }

    #[cfg(test)]
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        Self::from_detected_bytes(data, detect_file_type(data))
    }

    fn from_detected_bytes(data: &[u8], kind: SaveFileType) -> Result<Self> {
        match kind {
            SaveFileType::Psu => Self::load_psu(data),
            SaveFileType::Cbs => Self::load_cbs(data),
            SaveFileType::Sps => Self::load_sps(data),
            SaveFileType::Max => Self::load_max(data),
            SaveFileType::Npo => bail!("nPort save files are not supported"),
            SaveFileType::Unknown => bail!("unsupported or corrupt save file"),
        }
    }

    pub fn save_max(&self) -> Result<Vec<u8>> {
        let icon_title = self
            .title()
            .chars()
            .map(|ch| if ch.is_ascii() { ch } else { '_' })
            .collect::<String>();

        let mut body = Vec::new();
        for (entry, data) in &self.files {
            if !entry.is_file() {
                bail!("save contains a non-file entry: {}", entry.name);
            }

            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(&fixed_bytes::<32>(entry.name.as_bytes()));
            body.extend_from_slice(data);

            let target = round_up(body.len() + 8, 16) - 8;
            body.resize(target, 0);
        }

        let uncompressed_len = body.len() as u32;
        let compressed = lzari::encode(&body);
        let dirname = fixed_bytes::<32>(self.dirent.name.as_bytes());
        let icon_name = fixed_bytes::<32>(icon_title.as_bytes());

        let mut header = Vec::with_capacity(0x5c);
        header.extend_from_slice(PS2SAVE_MAX_MAGIC);
        header.extend_from_slice(&0_u32.to_le_bytes());
        header.extend_from_slice(&dirname);
        header.extend_from_slice(&icon_name);
        header.extend_from_slice(&((compressed.len() as u32) + 4).to_le_bytes());
        header.extend_from_slice(&(self.files.len() as u32).to_le_bytes());
        header.extend_from_slice(&uncompressed_len.to_le_bytes());

        let mut hasher = Hasher::new();
        hasher.update(&header);
        hasher.update(&compressed);
        let crc = hasher.finalize();
        header[12..16].copy_from_slice(&crc.to_le_bytes());

        header.extend_from_slice(&compressed);
        Ok(header)
    }

    pub fn save_psu(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut dirent = self.dirent.clone();
        dirent.length = self.files.len() as u32 + 2;
        out.extend_from_slice(&dirent.pack());

        out.extend_from_slice(
            &DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                created: dirent.created,
                modified: dirent.created,
                name: ".".to_string(),
                ..Default::default()
            }
            .pack(),
        );

        out.extend_from_slice(
            &DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                created: dirent.created,
                modified: dirent.created,
                name: "..".to_string(),
                ..Default::default()
            }
            .pack(),
        );

        for (entry, bytes) in &self.files {
            if !entry.is_file() {
                bail!("save contains a non-file entry: {}", entry.name);
            }

            out.extend_from_slice(&entry.pack());
            out.extend_from_slice(bytes);
            let padded = round_up(bytes.len(), PS2MC_CLUSTER_SIZE);
            out.resize(out.len() + padded.saturating_sub(bytes.len()), 0);
        }

        Ok(out)
    }

    pub fn title_lines(&self) -> Option<(String, String)> {
        self.icon_sys().and_then(|icon| icon_sys_title(icon))
    }

    pub fn title(&self) -> String {
        self.title_lines()
            .map(|(a, b)| format!("{} {}", a, b))
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn export_basename(&self) -> String {
        let mut hasher = Hasher::new();
        for (_, data) in &self.files {
            hasher.update(data);
        }

        let title = self.title();
        let dirname = self.dirent.name.clone();
        sanitize_filename(&format!(
            "{} {} ({:08X})",
            dirname,
            title,
            hasher.finalize()
        ))
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    fn icon_sys(&self) -> Option<&[u8]> {
        self.files.iter().find_map(|(entry, data)| {
            (entry.name == "icon.sys" && data.len() >= 964 && data.starts_with(b"PS2D"))
                .then_some(data.as_slice())
        })
    }

    fn load_psu(data: &[u8]) -> Result<Self> {
        if data.len() < PS2MC_DIRENT_LENGTH * 3 {
            bail!("save file is truncated");
        }

        let dirent = DirEntry::unpack(&data[0..PS2MC_DIRENT_LENGTH]);
        let dot = DirEntry::unpack(&data[PS2MC_DIRENT_LENGTH..PS2MC_DIRENT_LENGTH * 2]);
        let dotdot = DirEntry::unpack(&data[PS2MC_DIRENT_LENGTH * 2..PS2MC_DIRENT_LENGTH * 3]);
        if !dirent.is_dir() || !dot.is_dir() || !dotdot.is_dir() || dirent.length < 2 {
            bail!("not a valid EMS/PSU save file");
        }

        let mut cursor = PS2MC_DIRENT_LENGTH * 3;
        let mut files = Vec::new();
        for _ in 0..(dirent.length - 2) {
            let next = cursor + PS2MC_DIRENT_LENGTH;
            let entry = DirEntry::unpack(
                data.get(cursor..next)
                    .ok_or_else(|| anyhow!("save file is truncated"))?,
            );
            cursor = next;

            if !entry.is_file() {
                bail!("save file contains a subdirectory");
            }

            let end = cursor + entry.length as usize;
            let file_bytes = data
                .get(cursor..end)
                .ok_or_else(|| anyhow!("save file is truncated"))?
                .to_vec();
            cursor = end;
            cursor += round_up(entry.length as usize, PS2MC_CLUSTER_SIZE) - entry.length as usize;
            files.push((entry, file_bytes));
        }

        let mut dir = dirent;
        dir.length -= 2;
        Ok(Self { dirent: dir, files })
    }

    fn load_max(data: &[u8]) -> Result<Self> {
        if data.len() < 0x5c {
            bail!("MAX Drive save file is truncated");
        }

        let mut reader = Cursor::new(data);
        let mut magic = [0_u8; 12];
        reader.read_exact(&mut magic)?;
        if magic != PS2SAVE_MAX_MAGIC {
            bail!("not a MAX Drive save file");
        }

        let _crc = reader.read_u32::<LittleEndian>()?;
        let mut dirname = [0_u8; 32];
        let mut iconsysname = [0_u8; 32];
        reader.read_exact(&mut dirname)?;
        reader.read_exact(&mut iconsysname)?;
        let compressed_len = reader.read_u32::<LittleEndian>()? as usize;
        let dir_len = reader.read_u32::<LittleEndian>()? as usize;
        let uncompressed_len = reader.read_u32::<LittleEndian>()? as usize;

        let compressed = if compressed_len == uncompressed_len {
            data[0x5c..].to_vec()
        } else {
            let body_len = compressed_len
                .checked_sub(4)
                .ok_or_else(|| anyhow!("MAX Drive compressed length is invalid"))?;
            data.get(0x5c..0x5c + body_len)
                .ok_or_else(|| anyhow!("MAX Drive body is truncated"))?
                .to_vec()
        };
        let body = lzari::decode(&compressed, uncompressed_len)?;

        let timestamp = Tod::now_jst();
        let mut files = Vec::with_capacity(dir_len);
        let mut offset = 0_usize;
        for _ in 0..dir_len {
            let header = body
                .get(offset..offset + 36)
                .ok_or_else(|| anyhow!("MAX Drive entry header is truncated"))?;
            let length = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
            let name = String::from_utf8_lossy(zero_terminated(&header[4..36])).into_owned();
            offset += 36;
            let file_bytes = body
                .get(offset..offset + length)
                .ok_or_else(|| anyhow!("MAX Drive file body is truncated"))?
                .to_vec();
            offset += length;
            offset = round_up(offset + 8, 16) - 8;

            files.push((
                DirEntry {
                    mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                    length: length as u32,
                    created: timestamp,
                    modified: timestamp,
                    name,
                    ..Default::default()
                },
                file_bytes,
            ));
        }

        let _ = iconsysname;
        Ok(Self {
            dirent: DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                length: dir_len as u32,
                created: timestamp,
                modified: timestamp,
                name: String::from_utf8_lossy(zero_terminated(&dirname)).into_owned(),
                ..Default::default()
            },
            files,
        })
    }

    fn load_cbs(data: &[u8]) -> Result<Self> {
        let mut reader = Cursor::new(data);
        let mut magic = [0_u8; 4];
        reader.read_exact(&mut magic)?;
        if magic != PS2SAVE_CBS_MAGIC {
            bail!("not a CodeBreaker save file");
        }

        let _unknown = reader.read_u32::<LittleEndian>()?;
        let header_len = reader.read_u32::<LittleEndian>()? as usize;
        if header_len < 124 || data.len() < header_len {
            bail!("CodeBreaker header is truncated");
        }

        let mut header = Cursor::new(&data[12..header_len]);
        let decompressed_len = header.read_u32::<LittleEndian>()? as usize;
        let stored_len = header.read_u32::<LittleEndian>()? as usize;
        let mut dirname = [0_u8; 32];
        let mut created = [0_u8; 8];
        let mut modified = [0_u8; 8];
        header.read_exact(&mut dirname)?;
        header.read_exact(&mut created)?;
        header.read_exact(&mut modified)?;
        let _d44 = header.read_u32::<LittleEndian>()?;
        let _d48 = header.read_u32::<LittleEndian>()?;
        let mut dir_mode = header.read_u32::<LittleEndian>()? as u16;
        let _d50 = header.read_u32::<LittleEndian>()?;
        let _d54 = header.read_u32::<LittleEndian>()?;
        let _d58 = header.read_u32::<LittleEndian>()?;
        let _title = &data[(12 + 80)..header_len];

        if dir_mode & DF_DIR == 0 {
            dir_mode = DF_RWX | DF_DIR | DF_0400 | DF_EXISTS;
        }

        let remaining = &data[header_len..];
        let encrypted = if remaining.len() >= stored_len {
            &remaining[..stored_len]
        } else if stored_len >= header_len && remaining.len() >= stored_len - header_len {
            &remaining[..stored_len - header_len]
        } else {
            bail!("CodeBreaker body is truncated");
        };

        let decrypted = rc4_crypt(&PS2SAVE_CBS_RC4S, encrypted);
        let mut decoder = ZlibDecoder::new(Cursor::new(decrypted));
        let mut body = Vec::new();
        decoder.read_to_end(&mut body)?;
        if body.len() < decompressed_len {
            bail!("CodeBreaker body did not fully decompress");
        }
        body.truncate(decompressed_len);

        let mut files = Vec::new();
        let mut offset = 0_usize;
        while offset < body.len() {
            if body.len() - offset < 64 {
                bail!("CodeBreaker file table is truncated");
            }

            let mut entry_reader = Cursor::new(&body[offset..offset + 64]);
            let mut file_created = [0_u8; 8];
            let mut file_modified = [0_u8; 8];
            entry_reader.read_exact(&mut file_created)?;
            entry_reader.read_exact(&mut file_modified)?;
            let size = entry_reader.read_u32::<LittleEndian>()? as usize;
            let mode = entry_reader.read_u16::<LittleEndian>()?;
            let _h06 = entry_reader.read_u16::<LittleEndian>()?;
            let _h08 = entry_reader.read_u32::<LittleEndian>()?;
            let _h0c = entry_reader.read_u32::<LittleEndian>()?;
            let mut name = [0_u8; 32];
            entry_reader.read_exact(&mut name)?;
            offset += 64;

            let end = offset + size;
            let file_bytes = body
                .get(offset..end)
                .ok_or_else(|| anyhow!("CodeBreaker body is truncated"))?
                .to_vec();
            offset = end;

            let dir_entry = DirEntry {
                mode,
                length: size as u32,
                created: Tod::from_bytes(&file_created),
                modified: Tod::from_bytes(&file_modified),
                name: String::from_utf8_lossy(zero_terminated(&name)).into_owned(),
                ..Default::default()
            };
            if !dir_entry.is_file() {
                bail!("CodeBreaker save contains a subdirectory");
            }
            files.push((dir_entry, file_bytes));
        }

        Ok(Self {
            dirent: DirEntry {
                mode: dir_mode,
                length: files.len() as u32,
                created: Tod::from_bytes(&created),
                modified: Tod::from_bytes(&modified),
                name: String::from_utf8_lossy(zero_terminated(&dirname)).into_owned(),
                ..Default::default()
            },
            files,
        })
    }

    fn load_sps(data: &[u8]) -> Result<Self> {
        let mut reader = Cursor::new(data);
        let mut magic = [0_u8; 17];
        reader.read_exact(&mut magic)?;
        if magic != PS2SAVE_SPS_MAGIC {
            bail!("not a SharkPort/X-Port save file");
        }

        let _save_type = reader.read_u32::<LittleEndian>()?;
        let _dirname_string = read_long_string(&mut reader)?;
        let _datestamp = read_long_string(&mut reader)?;
        let _comment = read_long_string(&mut reader)?;
        let _total_file_length = reader.read_u32::<LittleEndian>()?;

        let header_len = reader.read_u16::<LittleEndian>()? as usize;
        let mut dirname = [0_u8; 64];
        reader.read_exact(&mut dirname)?;
        let dirlen = reader.read_u32::<LittleEndian>()?;
        reader.read_exact(&mut [0_u8; 8])?;
        let dir_mode = reader.read_u16::<LittleEndian>()?.swap_bytes();
        reader.read_exact(&mut [0_u8; 2])?;
        let mut created = [0_u8; 8];
        let mut modified = [0_u8; 8];
        reader.read_exact(&mut created)?;
        reader.read_exact(&mut modified)?;
        if header_len < 98 {
            bail!("SharkPort directory header is too short");
        }
        let mut skip = vec![0_u8; header_len - 98];
        reader.read_exact(&mut skip)?;

        let file_count = dirlen
            .checked_sub(2)
            .ok_or_else(|| anyhow!("SharkPort directory length is invalid"))?
            as usize;
        let mut files = Vec::with_capacity(file_count);
        for _ in 0..file_count {
            let header_len = reader.read_u16::<LittleEndian>()? as usize;
            if header_len < 98 {
                bail!("SharkPort file header is too short");
            }

            let mut name = [0_u8; 64];
            reader.read_exact(&mut name)?;
            let size = reader.read_u32::<LittleEndian>()? as usize;
            reader.read_exact(&mut [0_u8; 8])?;
            let mode = reader.read_u16::<LittleEndian>()?.swap_bytes();
            reader.read_exact(&mut [0_u8; 2])?;
            let mut file_created = [0_u8; 8];
            let mut file_modified = [0_u8; 8];
            reader.read_exact(&mut file_created)?;
            reader.read_exact(&mut file_modified)?;
            let mut skip = vec![0_u8; header_len - 98];
            reader.read_exact(&mut skip)?;

            let mut file_bytes = vec![0_u8; size];
            reader.read_exact(&mut file_bytes)?;
            let entry = DirEntry {
                mode,
                length: size as u32,
                created: Tod::from_bytes(&file_created),
                modified: Tod::from_bytes(&file_modified),
                name: String::from_utf8_lossy(zero_terminated(&name)).into_owned(),
                ..Default::default()
            };
            if !entry.is_file() {
                bail!("SharkPort save contains a subdirectory");
            }
            files.push((entry, file_bytes));
        }

        Ok(Self {
            dirent: DirEntry {
                mode: dir_mode,
                length: file_count as u32,
                created: Tod::from_bytes(&created),
                modified: Tod::from_bytes(&modified),
                name: String::from_utf8_lossy(zero_terminated(&dirname)).into_owned(),
                ..Default::default()
            },
            files,
        })
    }
}

pub fn detect_file_type(data: &[u8]) -> SaveFileType {
    if data.starts_with(PS2SAVE_MAX_MAGIC) {
        return SaveFileType::Max;
    }
    if data.starts_with(PS2SAVE_SPS_MAGIC) {
        return SaveFileType::Sps;
    }
    if data.starts_with(PS2SAVE_CBS_MAGIC) {
        return SaveFileType::Cbs;
    }
    if data.starts_with(PS2SAVE_NPO_MAGIC) {
        return SaveFileType::Npo;
    }

    if data.len() < PS2MC_DIRENT_LENGTH * 3 {
        return SaveFileType::Unknown;
    }

    let dirent = DirEntry::unpack(&data[0..PS2MC_DIRENT_LENGTH]);
    let dot = DirEntry::unpack(&data[PS2MC_DIRENT_LENGTH..PS2MC_DIRENT_LENGTH * 2]);
    let dotdot = DirEntry::unpack(&data[PS2MC_DIRENT_LENGTH * 2..PS2MC_DIRENT_LENGTH * 3]);
    if dirent.is_dir()
        && dot.is_dir()
        && dotdot.is_dir()
        && dirent.length >= 2
        && dot.name == "."
        && dotdot.name == ".."
    {
        SaveFileType::Psu
    } else {
        SaveFileType::Unknown
    }
}

pub fn icon_sys_title(icon_sys: &[u8]) -> Option<(String, String)> {
    if icon_sys.len() < 260 || &icon_sys[0..4] != b"PS2D" {
        return None;
    }

    let title_offset = u16::from_le_bytes([icon_sys[6], icon_sys[7]]) as usize;
    let title_bytes = zero_terminated(&icon_sys[192..260]);
    let split = title_offset.min(title_bytes.len());
    let (left, right) = title_bytes.split_at(split);
    Some((decode_shift_jis(left), decode_shift_jis(right)))
}

fn decode_shift_jis(bytes: &[u8]) -> String {
    let (cow, _, _) = SHIFT_JIS.decode(bytes);
    cow.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn rc4_crypt(state: &[u8; 256], input: &[u8]) -> Vec<u8> {
    let mut s = *state;
    let mut output = input.to_vec();
    let mut j = 0_usize;
    for (index, byte) in output.iter_mut().enumerate() {
        let i = (index + 1) % 256;
        j = (j + s[i] as usize) % 256;
        s.swap(i, j);
        let key = s[(s[i] as usize + s[j] as usize) % 256] as u8;
        *byte ^= key;
    }
    output
}

fn read_long_string(reader: &mut Cursor<&[u8]>) -> Result<Vec<u8>> {
    let length = reader.read_u32::<LittleEndian>()? as usize;
    let mut bytes = vec![0_u8; length];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn sanitize_filename(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let good =
            !ch.is_control() && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
        out.push(if good { ch } else { '_' });
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "save".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fixed_bytes<const N: usize>(input: &[u8]) -> [u8; N] {
    let mut out = [0_u8; N];
    let len = input.len().min(N);
    out[..len].copy_from_slice(&input[..len]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psu_round_trip() {
        let save = SaveFile {
            dirent: DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                length: 1,
                created: Tod::now_jst(),
                modified: Tod::now_jst(),
                name: "BASLUS-20999TEST".to_string(),
                ..Default::default()
            },
            files: vec![(
                DirEntry {
                    mode: DF_RWX | crate::ps2::DF_FILE | DF_0400 | DF_EXISTS,
                    length: 4,
                    created: Tod::now_jst(),
                    modified: Tod::now_jst(),
                    name: "icon.sys".to_string(),
                    ..Default::default()
                },
                b"PS2D".to_vec(),
            )],
        };

        let bytes = save.save_psu().unwrap();
        let restored = SaveFile::from_bytes(&bytes).unwrap();
        assert_eq!(restored.dirent.name, save.dirent.name);
        assert_eq!(restored.files.len(), 1);
        assert_eq!(restored.files[0].0.name, "icon.sys");
        assert_eq!(restored.files[0].1, b"PS2D");
    }

    #[test]
    fn psu_round_trip_with_multiple_files_and_padding() {
        let now = Tod::now_jst();
        let save = SaveFile {
            dirent: DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                length: 3,
                created: now,
                modified: now,
                name: "BASLUS-20312FF090600".to_string(),
                ..Default::default()
            },
            files: vec![
                (
                    DirEntry {
                        mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                        length: 33688,
                        created: now,
                        modified: now,
                        name: "01090600.ico".to_string(),
                        ..Default::default()
                    },
                    vec![0xAB; 33688],
                ),
                (
                    DirEntry {
                        mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                        length: 964,
                        created: now,
                        modified: now,
                        name: "icon.sys".to_string(),
                        ..Default::default()
                    },
                    {
                        let mut icon = vec![0_u8; 964];
                        icon[0..4].copy_from_slice(b"PS2D");
                        icon
                    },
                ),
                (
                    DirEntry {
                        mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                        length: 15744,
                        created: now,
                        modified: now,
                        name: "BASLUS-20312FF090600".to_string(),
                        ..Default::default()
                    },
                    vec![0xCD; 15744],
                ),
            ],
        };

        let bytes = save.save_psu().unwrap();
        let restored = SaveFile::from_bytes(&bytes).unwrap();
        assert_eq!(restored.files.len(), 3);
        assert_eq!(restored.files[0].0.name, "01090600.ico");
        assert_eq!(restored.files[0].1.len(), 33688);
        assert_eq!(restored.files[1].0.name, "icon.sys");
        assert_eq!(restored.files[1].1.len(), 964);
        assert_eq!(restored.files[2].0.name, "BASLUS-20312FF090600");
        assert_eq!(restored.files[2].1.len(), 15744);
    }

    #[test]
    fn max_round_trip() {
        let save = SaveFile {
            dirent: DirEntry {
                mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
                length: 2,
                created: Tod::now_jst(),
                modified: Tod::now_jst(),
                name: "BASLUS-20999TEST".to_string(),
                ..Default::default()
            },
            files: vec![
                (
                    DirEntry {
                        mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                        length: 964,
                        created: Tod::now_jst(),
                        modified: Tod::now_jst(),
                        name: "icon.sys".to_string(),
                        ..Default::default()
                    },
                    {
                        let mut icon = vec![0_u8; 964];
                        icon[0..4].copy_from_slice(b"PS2D");
                        icon
                    },
                ),
                (
                    DirEntry {
                        mode: DF_RWX | DF_FILE | DF_0400 | DF_EXISTS,
                        length: 24,
                        created: Tod::now_jst(),
                        modified: Tod::now_jst(),
                        name: "DATA.BIN".to_string(),
                        ..Default::default()
                    },
                    b"hello hello hello hello".to_vec(),
                ),
            ],
        };

        let bytes = save.save_max().unwrap();
        let restored = SaveFile::from_bytes(&bytes).unwrap();
        assert_eq!(restored.dirent.name, save.dirent.name);
        assert_eq!(restored.files.len(), 2);
        assert_eq!(restored.files[0].0.name, "icon.sys");
        assert_eq!(restored.files[1].0.name, "DATA.BIN");
        assert_eq!(restored.files[1].1, b"hello hello hello hello");
    }
}
