use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use byteorder::{ByteOrder, LittleEndian};

use crate::ps2::{
    round_up, DirEntry, DF_0400, DF_DIR, DF_EXISTS, DF_FILE, DF_RWX, PS2MC_DIRENT_LENGTH,
};
use crate::save::{icon_sys_title, SaveFile};

const PS2MC_MAGIC: &[u8] = b"Sony PS2 Memory Card Format ";
const PS2MC_FAT_ALLOCATED_BIT: u32 = 0x8000_0000;
const PS2MC_FAT_CHAIN_END: u32 = 0xFFFF_FFFF;
const PS2MC_FAT_CHAIN_END_UNALLOC: u32 = 0x7FFF_FFFF;

#[derive(Clone, Debug)]
pub struct SaveSummary {
    pub root_index: usize,
    pub dirname: String,
    pub title_line1: String,
    pub title_line2: String,
    pub modified: String,
    pub size_bytes: usize,
    pub file_count: usize,
}

#[derive(Clone, Debug)]
struct DirectoryData {
    first_cluster: u32,
    entries: Vec<DirEntry>,
}

pub struct MemoryCardImage {
    path: PathBuf,
    bytes: Vec<u8>,
    page_size: usize,
    pages_per_cluster: usize,
    allocatable_cluster_offset: usize,
    allocatable_cluster_end: usize,
    allocatable_cluster_limit: usize,
    entries_per_cluster: usize,
    cluster_size: usize,
    raw_page_size: usize,
    has_ecc: bool,
    indirect_fat_cluster_list: Vec<u32>,
}

impl MemoryCardImage {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
        if bytes.len() < 0x154 || !bytes.starts_with(PS2MC_MAGIC) {
            bail!("not a PS2 memory card image");
        }

        let page_size = LittleEndian::read_u16(&bytes[40..42]) as usize;
        let pages_per_cluster = LittleEndian::read_u16(&bytes[42..44]) as usize;
        let pages_per_erase_block = LittleEndian::read_u16(&bytes[44..46]) as usize;
        let clusters_per_card = LittleEndian::read_u32(&bytes[48..52]) as usize;
        let allocatable_cluster_offset = LittleEndian::read_u32(&bytes[52..56]) as usize;
        let allocatable_cluster_end = LittleEndian::read_u32(&bytes[56..60]) as usize;
        let good_block1 = LittleEndian::read_u32(&bytes[64..68]) as usize;
        let good_block2 = LittleEndian::read_u32(&bytes[68..72]) as usize;

        let cluster_size = page_size * pages_per_cluster;
        let spare_size = page_size.div_ceil(128) * 4;
        let raw_page_size = page_size + spare_size;
        let pages_per_card = clusters_per_card * pages_per_cluster;
        let no_ecc_len = pages_per_card * page_size;
        let with_ecc_len = pages_per_card * raw_page_size;
        let has_ecc = match bytes.len() {
            len if len == no_ecc_len => false,
            len if len == with_ecc_len => true,
            _ => bail!("unsupported memory card size or ECC layout"),
        };

        let allocatable_cluster_limit = (good_block1.min(good_block2) * pages_per_erase_block)
            / pages_per_cluster
            - allocatable_cluster_offset;
        let entries_per_cluster = cluster_size / 4;
        let indirect_fat_cluster_list = read_indirect_fat_cluster_list(&bytes)?;

        let image = Self {
            path: path.to_path_buf(),
            bytes,
            page_size,
            pages_per_cluster,
            allocatable_cluster_offset,
            allocatable_cluster_end,
            allocatable_cluster_limit,
            entries_per_cluster,
            cluster_size,
            raw_page_size,
            has_ecc,
            indirect_fat_cluster_list,
        };

        image.load_root_directory()?;
        Ok(image)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn list_saves(&self) -> Result<Vec<SaveSummary>> {
        self.collect_saves(false)
    }

    pub fn list_all_saves(&self) -> Result<Vec<SaveSummary>> {
        self.collect_saves(true)
    }

    pub fn export_save_named(&self, dirname: &str) -> Result<SaveFile> {
        let root_index = self.save_index_by_name(dirname)?;
        self.export_save(root_index)
    }

    pub fn delete_save_named(&mut self, dirname: &str) -> Result<()> {
        let root_index = self.save_index_by_name(dirname)?;
        self.delete_save(root_index)
    }

    pub fn free_space_bytes(&self) -> Result<usize> {
        let mut free_clusters = 0_usize;
        for cluster in 0..self.allocatable_cluster_end {
            if self.lookup_fat(cluster)? & PS2MC_FAT_ALLOCATED_BIT == 0 {
                free_clusters += 1;
            }
        }
        Ok(free_clusters * self.cluster_size)
    }

    pub fn allocatable_space_bytes(&self) -> usize {
        self.allocatable_cluster_limit * self.cluster_size
    }

    fn collect_saves(&self, include_without_icon: bool) -> Result<Vec<SaveSummary>> {
        let root = self.load_root_directory()?;
        let mut saves = Vec::new();
        for (root_index, entry) in root.entries.iter().enumerate().skip(2) {
            if !entry.exists() || !entry.is_dir() {
                continue;
            }

            let (title_line1, title_line2) = self
                .read_named_file_in_directory(entry, "icon.sys")?
                .and_then(|icon| icon_sys_title(&icon))
                .map(|(a, b)| (a, b))
                .unwrap_or_default();
            if !include_without_icon && title_line1.is_empty() && title_line2.is_empty() {
                continue;
            }

            let save_file = self.export_save(root_index)?;
            saves.push(SaveSummary {
                root_index,
                dirname: entry.name.clone(),
                title_line1,
                title_line2,
                modified: entry.modified.display(),
                size_bytes: self.directory_size(entry)?,
                file_count: save_file.file_count(),
            });
        }
        Ok(saves)
    }

    fn save_index_by_name(&self, dirname: &str) -> Result<usize> {
        let root = self.load_root_directory()?;
        root.entries
            .iter()
            .enumerate()
            .skip(2)
            .find_map(|(index, entry)| {
                (entry.exists() && entry.is_dir() && entry.name == dirname).then_some(index)
            })
            .ok_or_else(|| anyhow!("save directory not found: {}", dirname))
    }

    pub fn export_save(&self, root_index: usize) -> Result<SaveFile> {
        let root = self.load_root_directory()?;
        let entry = root
            .entries
            .get(root_index)
            .ok_or_else(|| anyhow!("save index is out of range"))?;
        if !entry.exists() || !entry.is_dir() {
            bail!("selected entry is not a save directory");
        }

        let directory = self.load_directory(entry.fat_cluster, entry.length as usize)?;
        let mut files = Vec::new();
        for child in directory.entries.into_iter().skip(2) {
            if !child.exists() {
                continue;
            }
            if !child.is_file() {
                continue;
            }
            let data = self.read_file_bytes(&child)?;
            files.push((child, data));
        }

        let mut dirent = entry.clone();
        dirent.length = files.len() as u32;
        Ok(SaveFile { dirent, files })
    }

    pub fn import_save(&mut self, save: SaveFile) -> Result<()> {
        let mut root = self.load_root_directory()?;
        self.ensure_save_name_available(&root, &save.dirent.name, None)?;

        let dir_slot = root
            .entries
            .iter()
            .enumerate()
            .skip(2)
            .find_map(|(i, entry)| (!entry.exists()).then_some(i))
            .unwrap_or(root.entries.len());

        if dir_slot == root.entries.len() {
            root.entries.push(DirEntry::default());
        }

        self.write_save_into_slot(&mut root, dir_slot, save)
    }

    pub fn replace_save(&mut self, root_index: usize, save: SaveFile) -> Result<()> {
        let mut root = self.load_root_directory()?;
        let existing = root
            .entries
            .get(root_index)
            .cloned()
            .ok_or_else(|| anyhow!("save index is out of range"))?;
        if !existing.exists() || !existing.is_dir() {
            bail!("selected entry is not a save directory");
        }

        self.ensure_save_name_available(&root, &save.dirent.name, Some(root_index))?;
        self.delete_directory_tree(&existing)?;
        self.write_save_into_slot(&mut root, root_index, save)
    }

    fn ensure_save_name_available(
        &self,
        root: &DirectoryData,
        dirname: &str,
        allowed_index: Option<usize>,
    ) -> Result<()> {
        if root
            .entries
            .iter()
            .enumerate()
            .skip(2)
            .any(|(index, entry)| {
                Some(index) != allowed_index
                    && entry.exists()
                    && entry.is_dir()
                    && entry.name == dirname
            })
        {
            bail!("{} already exists on the memory card", dirname);
        }
        Ok(())
    }

    fn write_save_into_slot(
        &mut self,
        root: &mut DirectoryData,
        dir_slot: usize,
        save: SaveFile,
    ) -> Result<()> {
        if dir_slot >= root.entries.len() {
            bail!("save slot is out of range");
        }

        let dir_entry_count = save.files.len() + 2;
        let dir_first_cluster = self.alloc_chain(clusters_for_bytes(
            dir_entry_count * PS2MC_DIRENT_LENGTH,
            self.cluster_size,
        ))?;

        let mut directory_entries = Vec::with_capacity(dir_entry_count);
        directory_entries.push(DirEntry {
            mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
            created: save.dirent.created,
            fat_cluster: 0,
            parent_entry: dir_slot as u32,
            modified: save.dirent.modified,
            name: ".".to_string(),
            ..Default::default()
        });
        directory_entries.push(DirEntry {
            mode: DF_RWX | DF_DIR | DF_0400 | DF_EXISTS,
            created: save.dirent.created,
            modified: save.dirent.modified,
            name: "..".to_string(),
            ..Default::default()
        });

        for (file_entry, data) in save.files {
            let first_cluster = if data.is_empty() {
                PS2MC_FAT_CHAIN_END
            } else {
                let first = self.alloc_chain(clusters_for_bytes(data.len(), self.cluster_size))?;
                self.write_data_chain(first, &data)?;
                first
            };

            let mut imported_entry = file_entry;
            imported_entry.mode = (imported_entry.mode & !DF_DIR) | DF_FILE | DF_EXISTS;
            imported_entry.length = data.len() as u32;
            imported_entry.fat_cluster = first_cluster;
            directory_entries.push(imported_entry);
        }

        self.save_directory(dir_first_cluster, &directory_entries)?;

        root.entries[dir_slot] = DirEntry {
            mode: (save.dirent.mode & !DF_FILE) | DF_DIR | DF_EXISTS,
            length: dir_entry_count as u32,
            created: save.dirent.created,
            fat_cluster: dir_first_cluster,
            modified: save.dirent.modified,
            name: save.dirent.name,
            ..Default::default()
        };
        root.entries[0].length = root.entries.len() as u32;
        self.save_directory(root.first_cluster, &root.entries)?;
        self.flush()
    }

    pub fn delete_save(&mut self, root_index: usize) -> Result<()> {
        let mut root = self.load_root_directory()?;
        let entry = root
            .entries
            .get(root_index)
            .cloned()
            .ok_or_else(|| anyhow!("save index is out of range"))?;
        if !entry.exists() || !entry.is_dir() {
            bail!("selected entry is not a save directory");
        }

        self.delete_directory_tree(&entry)?;
        root.entries[root_index].mode &= !DF_EXISTS;
        self.save_directory(root.first_cluster, &root.entries)?;
        self.flush()
    }

    fn flush(&self) -> Result<()> {
        fs::write(&self.path, &self.bytes)
            .with_context(|| format!("failed to write {}", self.path.display()))
    }

    fn delete_directory_tree(&mut self, entry: &DirEntry) -> Result<()> {
        let directory = self.load_directory(entry.fat_cluster, entry.length as usize)?;
        for child in directory.entries.into_iter().skip(2) {
            if !child.exists() {
                continue;
            }
            if child.is_dir() {
                self.delete_directory_tree(&child)?;
            } else if child.is_file() && child.fat_cluster != PS2MC_FAT_CHAIN_END {
                self.free_chain(child.fat_cluster)?;
            }
        }
        self.free_chain(entry.fat_cluster)
    }

    fn directory_size(&self, entry: &DirEntry) -> Result<usize> {
        let directory = self.load_directory(entry.fat_cluster, entry.length as usize)?;
        let mut total = round_up(
            directory.entries.len() * PS2MC_DIRENT_LENGTH,
            self.cluster_size,
        );
        for child in directory.entries.into_iter().skip(2) {
            if !child.exists() {
                continue;
            }
            if child.is_file() {
                total += round_up(child.length as usize, self.cluster_size);
            } else if child.is_dir() && child.name != "." && child.name != ".." {
                total += self.directory_size(&child)?;
            }
        }
        Ok(total)
    }

    fn read_named_file_in_directory(
        &self,
        dir_entry: &DirEntry,
        name: &str,
    ) -> Result<Option<Vec<u8>>> {
        let directory = self.load_directory(dir_entry.fat_cluster, dir_entry.length as usize)?;
        for entry in directory.entries.into_iter().skip(2) {
            if entry.exists() && entry.is_file() && entry.name == name {
                return self.read_file_bytes(&entry).map(Some);
            }
        }
        Ok(None)
    }

    fn load_root_directory(&self) -> Result<DirectoryData> {
        let root_cluster = self.read_allocatable_cluster(0)?;
        let dot = DirEntry::unpack(&root_cluster[0..PS2MC_DIRENT_LENGTH]);
        let dotdot = DirEntry::unpack(&root_cluster[PS2MC_DIRENT_LENGTH..PS2MC_DIRENT_LENGTH * 2]);
        if dot.name != "." || dotdot.name != ".." || !dot.is_dir() || !dotdot.is_dir() {
            bail!("root directory is damaged");
        }

        let entries = self.load_directory(0, dot.length as usize)?;
        Ok(entries)
    }

    fn load_directory(&self, first_cluster: u32, entry_count: usize) -> Result<DirectoryData> {
        let byte_len = round_up(entry_count * PS2MC_DIRENT_LENGTH, self.cluster_size);
        let bytes = self.read_data_chain(first_cluster, byte_len)?;
        let mut entries = Vec::with_capacity(entry_count);
        for index in 0..entry_count {
            let start = index * PS2MC_DIRENT_LENGTH;
            let end = start + PS2MC_DIRENT_LENGTH;
            entries.push(DirEntry::unpack(&bytes[start..end]));
        }
        Ok(DirectoryData {
            first_cluster,
            entries,
        })
    }

    fn save_directory(&mut self, first_cluster: u32, entries: &[DirEntry]) -> Result<()> {
        let byte_len = round_up(entries.len() * PS2MC_DIRENT_LENGTH, self.cluster_size);
        let mut bytes = vec![0_u8; byte_len.max(self.cluster_size)];
        for (index, entry) in entries.iter().enumerate() {
            let start = index * PS2MC_DIRENT_LENGTH;
            let end = start + PS2MC_DIRENT_LENGTH;
            bytes[start..end].copy_from_slice(&entry.pack());
        }
        self.ensure_chain_len(first_cluster, byte_len)?;
        self.write_data_chain(first_cluster, &bytes)
    }

    fn read_file_bytes(&self, entry: &DirEntry) -> Result<Vec<u8>> {
        if entry.length == 0 {
            return Ok(Vec::new());
        }
        let bytes = self.read_data_chain(
            entry.fat_cluster,
            round_up(entry.length as usize, self.cluster_size),
        )?;
        Ok(bytes[..entry.length as usize].to_vec())
    }

    fn read_data_chain(&self, first_cluster: u32, padded_len: usize) -> Result<Vec<u8>> {
        if padded_len == 0 {
            return Ok(Vec::new());
        }

        let clusters = self.follow_chain(first_cluster)?;
        let need = clusters_for_bytes(padded_len, self.cluster_size);
        if clusters.len() < need {
            bail!("cluster chain is shorter than expected");
        }

        let mut out = Vec::with_capacity(need * self.cluster_size);
        for cluster in clusters.into_iter().take(need) {
            out.extend_from_slice(&self.read_allocatable_cluster(cluster)?);
        }
        Ok(out)
    }

    fn write_data_chain(&mut self, first_cluster: u32, data: &[u8]) -> Result<()> {
        let padded_len = round_up(data.len(), self.cluster_size).max(self.cluster_size);
        self.ensure_chain_len(first_cluster, padded_len)?;
        let clusters = self.follow_chain(first_cluster)?;
        let need = clusters_for_bytes(padded_len, self.cluster_size);
        let mut buffer = vec![0_u8; need * self.cluster_size];
        buffer[..data.len()].copy_from_slice(data);
        for (index, cluster) in clusters.into_iter().take(need).enumerate() {
            let start = index * self.cluster_size;
            let end = start + self.cluster_size;
            self.write_allocatable_cluster(cluster, &buffer[start..end])?;
        }
        Ok(())
    }

    fn ensure_chain_len(&mut self, first_cluster: u32, padded_len: usize) -> Result<()> {
        let need = clusters_for_bytes(padded_len, self.cluster_size);
        let clusters = self.follow_chain(first_cluster)?;
        if clusters.len() >= need {
            return Ok(());
        }

        let mut previous = *clusters
            .last()
            .ok_or_else(|| anyhow!("empty cluster chain"))?;
        for _ in clusters.len()..need {
            let next = self.allocate_cluster()?;
            self.set_fat(previous, next | PS2MC_FAT_ALLOCATED_BIT)?;
            previous = next;
        }
        self.set_fat(previous, PS2MC_FAT_CHAIN_END)
    }

    fn alloc_chain(&mut self, len: usize) -> Result<u32> {
        if len == 0 {
            bail!("cannot allocate an empty cluster chain");
        }
        let first = self.allocate_cluster()?;
        let mut previous = first;
        for _ in 1..len {
            let next = self.allocate_cluster()?;
            self.set_fat(previous, next | PS2MC_FAT_ALLOCATED_BIT)?;
            previous = next;
        }
        self.set_fat(previous, PS2MC_FAT_CHAIN_END)?;
        Ok(first)
    }

    fn free_chain(&mut self, first_cluster: u32) -> Result<()> {
        if first_cluster == PS2MC_FAT_CHAIN_END {
            return Ok(());
        }

        let mut current = first_cluster;
        loop {
            let next = self.lookup_fat(current as usize)?;
            if next == PS2MC_FAT_CHAIN_END {
                self.set_fat(current, PS2MC_FAT_CHAIN_END_UNALLOC)?;
                break;
            }
            if next & PS2MC_FAT_ALLOCATED_BIT == 0 {
                bail!("encountered a corrupt FAT chain while freeing clusters");
            }
            let next_free = next & !PS2MC_FAT_ALLOCATED_BIT;
            self.set_fat(current, next_free)?;
            current = next_free;
        }
        Ok(())
    }

    fn follow_chain(&self, first_cluster: u32) -> Result<Vec<u32>> {
        if first_cluster == PS2MC_FAT_CHAIN_END {
            return Ok(Vec::new());
        }

        let mut current = first_cluster;
        let mut chain = vec![current];
        loop {
            let next = self.lookup_fat(current as usize)?;
            if next == PS2MC_FAT_CHAIN_END {
                break;
            }
            if next & PS2MC_FAT_ALLOCATED_BIT == 0 {
                bail!("encountered a corrupt FAT chain");
            }
            current = next & !PS2MC_FAT_ALLOCATED_BIT;
            chain.push(current);
        }
        Ok(chain)
    }

    fn allocate_cluster(&mut self) -> Result<u32> {
        for cluster in 0..self.allocatable_cluster_limit {
            if self.lookup_fat(cluster)? & PS2MC_FAT_ALLOCATED_BIT == 0 {
                self.set_fat(cluster as u32, PS2MC_FAT_CHAIN_END)?;
                let zero = vec![0_u8; self.cluster_size];
                self.write_allocatable_cluster(cluster as u32, &zero)?;
                return Ok(cluster as u32);
            }
        }
        bail!("memory card is out of space")
    }

    fn lookup_fat(&self, entry_index: usize) -> Result<u32> {
        if entry_index >= self.allocatable_cluster_end {
            bail!("FAT entry index is out of range");
        }
        let offset = entry_index % self.entries_per_cluster;
        let fat_cluster_index = entry_index / self.entries_per_cluster;
        let indirect_offset = fat_cluster_index % self.entries_per_cluster;
        let indirect_cluster_index = fat_cluster_index / self.entries_per_cluster;
        let indirect_cluster = *self
            .indirect_fat_cluster_list
            .get(indirect_cluster_index)
            .ok_or_else(|| anyhow!("indirect FAT index is out of range"))?;
        let indirect_data = self.read_cluster(indirect_cluster as usize)?;
        let fat_cluster =
            LittleEndian::read_u32(&indirect_data[indirect_offset * 4..indirect_offset * 4 + 4])
                as usize;
        let fat_data = self.read_cluster(fat_cluster)?;
        Ok(LittleEndian::read_u32(
            &fat_data[offset * 4..offset * 4 + 4],
        ))
    }

    fn set_fat(&mut self, entry_index: u32, value: u32) -> Result<()> {
        let entry_index = entry_index as usize;
        let offset = entry_index % self.entries_per_cluster;
        let fat_cluster_index = entry_index / self.entries_per_cluster;
        let indirect_offset = fat_cluster_index % self.entries_per_cluster;
        let indirect_cluster_index = fat_cluster_index / self.entries_per_cluster;
        let indirect_cluster = *self
            .indirect_fat_cluster_list
            .get(indirect_cluster_index)
            .ok_or_else(|| anyhow!("indirect FAT index is out of range"))?
            as usize;
        let indirect_data = self.read_cluster(indirect_cluster)?;
        let fat_cluster =
            LittleEndian::read_u32(&indirect_data[indirect_offset * 4..indirect_offset * 4 + 4])
                as usize;
        let mut fat_data = self.read_cluster(fat_cluster)?;
        LittleEndian::write_u32(&mut fat_data[offset * 4..offset * 4 + 4], value);
        self.write_cluster(fat_cluster, &fat_data)
    }

    fn read_allocatable_cluster(&self, cluster: u32) -> Result<Vec<u8>> {
        self.read_cluster(cluster as usize + self.allocatable_cluster_offset)
    }

    fn write_allocatable_cluster(&mut self, cluster: u32, data: &[u8]) -> Result<()> {
        self.write_cluster(cluster as usize + self.allocatable_cluster_offset, data)
    }

    fn read_cluster(&self, cluster: usize) -> Result<Vec<u8>> {
        if !self.has_ecc {
            let start = cluster * self.cluster_size;
            let end = start + self.cluster_size;
            return self
                .bytes
                .get(start..end)
                .ok_or_else(|| anyhow!("cluster offset is out of range"))
                .map(|slice| slice.to_vec());
        }

        let mut out = Vec::with_capacity(self.cluster_size);
        for page in 0..self.pages_per_cluster {
            let page_index = cluster * self.pages_per_cluster + page;
            let start = page_index * self.raw_page_size;
            let end = start + self.page_size;
            out.extend_from_slice(
                self.bytes
                    .get(start..end)
                    .ok_or_else(|| anyhow!("page offset is out of range"))?,
            );
        }
        Ok(out)
    }

    fn write_cluster(&mut self, cluster: usize, data: &[u8]) -> Result<()> {
        if data.len() != self.cluster_size {
            bail!("internal error: wrong cluster size while writing");
        }

        if !self.has_ecc {
            let start = cluster * self.cluster_size;
            let end = start + self.cluster_size;
            self.bytes
                .get_mut(start..end)
                .ok_or_else(|| anyhow!("cluster offset is out of range"))?
                .copy_from_slice(data);
            return Ok(());
        }

        for page in 0..self.pages_per_cluster {
            let page_index = cluster * self.pages_per_cluster + page;
            let raw_start = page_index * self.raw_page_size;
            let raw_end = raw_start + self.raw_page_size;
            let page_start = page * self.page_size;
            let page_end = page_start + self.page_size;
            let raw_page = self
                .bytes
                .get_mut(raw_start..raw_end)
                .ok_or_else(|| anyhow!("page offset is out of range"))?;
            raw_page[..self.page_size].copy_from_slice(&data[page_start..page_end]);
            let ecc = ecc_calculate_page(&data[page_start..page_end]);
            raw_page[self.page_size..self.page_size + ecc.len()].copy_from_slice(&ecc);
            raw_page[self.page_size + ecc.len()..].fill(0);
        }
        Ok(())
    }
}

fn clusters_for_bytes(bytes: usize, cluster_size: usize) -> usize {
    bytes.div_ceil(cluster_size)
}

fn read_indirect_fat_cluster_list(bytes: &[u8]) -> Result<Vec<u32>> {
    // The superblock stores 8 reserved bytes before the 32-entry
    // indirect FAT cluster table.
    let table = bytes
        .get(80..208)
        .ok_or_else(|| anyhow!("memory card superblock is truncated"))?;
    Ok(table
        .chunks_exact(4)
        .map(LittleEndian::read_u32)
        .collect::<Vec<_>>())
}

fn parity_byte(mut value: u8) -> u8 {
    value ^= value >> 1;
    value ^= value >> 2;
    value ^= value >> 4;
    value & 1
}

fn column_parity_mask(byte: u8) -> u8 {
    const MASKS: [u8; 7] = [0x55, 0x33, 0x0f, 0x00, 0xaa, 0xcc, 0xf0];
    let mut mask = 0_u8;
    for (index, candidate) in MASKS.iter().enumerate() {
        mask |= parity_byte(byte & candidate) << index;
    }
    mask
}

fn ecc_calculate(chunk: &[u8]) -> [u8; 3] {
    let mut column = 0x77_u8;
    let mut line0 = 0x7f_u8;
    let mut line1 = 0x7f_u8;
    for (index, byte) in chunk.iter().copied().enumerate() {
        column ^= column_parity_mask(byte);
        if parity_byte(byte) == 1 {
            line0 ^= !(index as u8);
            line1 ^= index as u8;
        }
    }
    [column, line0 & 0x7f, line1]
}

fn ecc_calculate_page(page: &[u8]) -> Vec<u8> {
    let chunk_count = page.len().div_ceil(128);
    let mut out = Vec::with_capacity(chunk_count * 3 + chunk_count);
    for chunk in page.chunks(128) {
        out.extend_from_slice(&ecc_calculate(chunk));
    }
    out.resize(chunk_count * 4, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indirect_fat_table_skips_reserved_gap() {
        let mut header = vec![0_u8; 208];
        header[72..80].fill(0xAA);
        header[80..84].copy_from_slice(&8_u32.to_le_bytes());
        header[84..88].copy_from_slice(&9_u32.to_le_bytes());

        let table = read_indirect_fat_cluster_list(&header).unwrap();
        assert_eq!(table[0], 8);
        assert_eq!(table[1], 9);
    }

    #[test]
    fn ecc_page_layout_matches_ps2_spare_layout() {
        let page = vec![0_u8; 512];
        let spare = ecc_calculate_page(&page);
        assert_eq!(spare.len(), 16);
        assert_eq!(
            spare,
            vec![
                0x77, 0x7f, 0x7f, 0x77, 0x7f, 0x7f, 0x77, 0x7f, 0x7f, 0x77, 0x7f, 0x7f, 0, 0, 0, 0
            ]
        );
    }
}
