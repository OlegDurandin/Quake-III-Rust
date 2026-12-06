//! Reading pk3 (zip) archives. Replaces `unzip.c`.
//!
//! Only what Quake needs: the central directory, stored and deflated
//! entries, CRC values for the pak checksums.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use q3_shared::latin1;

/// One file inside an archive.
#[derive(Debug, Clone)]
pub struct ZipEntry {
    /// Name as stored in the archive, lowercased (`Q_strlwr`).
    pub name: String,
    pub crc: u32,
    pub method: u16,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    /// Offset of the local file header.
    pub header_offset: u64,
}

/// An open zip archive.
#[derive(Debug)]
pub struct ZipArchive {
    path: PathBuf,
    file: Mutex<File>,
    /// Entries in central directory order.
    entries: Vec<ZipEntry>,
    /// Normalised name -> index into `entries`.
    index: HashMap<String, usize>,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Normalises a game path for lookups: lowercase, `\` and `:` become `/`
/// (the equivalence `FS_FilenameCompare` uses).
pub fn normalize_name(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\\' | ':' => '/',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

impl ZipArchive {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let len = file.seek(SeekFrom::End(0))?;

        // find the end of central directory record in the last 64k + 22 bytes
        let tail_len = len.min(0xFFFF + 22);
        file.seek(SeekFrom::Start(len - tail_len))?;
        let mut tail = vec![0u8; tail_len as usize];
        file.read_exact(&mut tail)?;
        let eocd = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|&i| u32_at(&tail, i) == 0x0605_4b50)
            .ok_or_else(|| invalid("no end of central directory"))?;
        let count = u16_at(&tail, eocd + 10) as usize;
        let cd_size = u32_at(&tail, eocd + 12) as u64;
        let cd_offset = u32_at(&tail, eocd + 16) as u64;

        file.seek(SeekFrom::Start(cd_offset))?;
        let mut cd = vec![0u8; cd_size as usize];
        file.read_exact(&mut cd)?;

        let mut entries = Vec::with_capacity(count);
        let mut p = 0usize;
        for _ in 0..count {
            if p + 46 > cd.len() || u32_at(&cd, p) != 0x0201_4b50 {
                return Err(invalid("bad central directory"));
            }
            let method = u16_at(&cd, p + 10);
            let crc = u32_at(&cd, p + 16);
            let csize = u32_at(&cd, p + 20) as u64;
            let usize_ = u32_at(&cd, p + 24) as u64;
            let name_len = u16_at(&cd, p + 28) as usize;
            let extra_len = u16_at(&cd, p + 30) as usize;
            let comment_len = u16_at(&cd, p + 32) as usize;
            let offset = u32_at(&cd, p + 42) as u64;
            let name_end = p + 46 + name_len;
            if name_end > cd.len() {
                return Err(invalid("bad central directory name"));
            }
            // unzip.c truncates names to MAX_ZPATH (256) characters
            let raw = &cd[p + 46..name_end];
            let raw = &raw[..raw.len().min(255)];
            let name = latin1::decode(raw).to_ascii_lowercase();
            entries.push(ZipEntry {
                name,
                crc,
                method,
                compressed_size: csize,
                uncompressed_size: usize_,
                header_offset: offset,
            });
            p = name_end + extra_len + comment_len;
        }

        // later duplicates replace earlier ones: the C code inserts at the
        // head of its hash chains, so the last duplicate is found first
        let mut index = HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            index.insert(normalize_name(&e.name), i);
        }

        Ok(Self { path: path.to_owned(), file: Mutex::new(file), entries, index })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    pub fn find(&self, name: &str) -> Option<&ZipEntry> {
        self.index.get(&normalize_name(name)).map(|&i| &self.entries[i])
    }

    /// Reads and decompresses an entry.
    pub fn read(&self, entry: &ZipEntry) -> io::Result<Vec<u8>> {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        file.seek(SeekFrom::Start(entry.header_offset))?;
        let mut hdr = [0u8; 30];
        file.read_exact(&mut hdr)?;
        if u32_at(&hdr, 0) != 0x0403_4b50 {
            return Err(invalid("bad local header"));
        }
        let skip = u16_at(&hdr, 26) as i64 + u16_at(&hdr, 28) as i64;
        file.seek(SeekFrom::Current(skip))?;
        let mut data = vec![0u8; entry.compressed_size as usize];
        file.read_exact(&mut data)?;
        drop(file);

        match entry.method {
            0 => Ok(data),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(
                &data,
                entry.uncompressed_size as usize,
            )
            .map_err(|e| invalid(&format!("inflate failed: {e:?}"))),
            m => Err(invalid(&format!("unsupported compression method {m}"))),
        }
    }
}
