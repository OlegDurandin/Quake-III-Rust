//! Writing pk3 (zip) archives of stored, uncompressed files: what the
//! game reads fastest ([`q3_common::fs::pk3`] reads them back). No zip64,
//! so an archive stays under 4 GB.

use std::io::{self, Seek, Write};

/// The CRC-32 of zip (IEEE 802.3, reflected).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *v = c;
        }
        t
    });
    !data.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

/// A zip archive being written: [`StoredZip::add`] each file, then
/// [`StoredZip::finish`].
pub struct StoredZip<W: Write + Seek> {
    out: W,
    /// (name, crc, size, offset of the local header)
    entries: Vec<(String, u32, u32, u32)>,
}

fn too_big() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "zip without zip64: over 4 GB")
}

impl<W: Write + Seek> StoredZip<W> {
    pub fn new(out: W) -> StoredZip<W> {
        StoredZip { out, entries: Vec::new() }
    }

    /// Adds file `name` (forward slashes) with contents `data`.
    pub fn add(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let offset = u32::try_from(self.out.stream_position()?).map_err(|_| too_big())?;
        let size = u32::try_from(data.len()).map_err(|_| too_big())?;
        let crc = crc32(data);
        let mut h = Vec::with_capacity(30 + name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0]); // version, flags, stored, time 0
        h.extend_from_slice(&0x0021u16.to_le_bytes()); // date: 1980-01-01
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
        h.extend_from_slice(&(name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(name.as_bytes());
        self.out.write_all(&h)?;
        self.out.write_all(data)?;
        self.entries.push((name.to_owned(), crc, size, offset));
        Ok(())
    }

    /// Writes the central directory; returns the writer.
    pub fn finish(mut self) -> io::Result<W> {
        let start = u32::try_from(self.out.stream_position()?).map_err(|_| too_big())?;
        let mut d = Vec::new();
        for (name, crc, size, offset) in &self.entries {
            d.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            d.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0]); // made by, needed, flags, stored
            d.extend_from_slice(&0x0021u16.to_le_bytes());
            d.extend_from_slice(&crc.to_le_bytes());
            d.extend_from_slice(&size.to_le_bytes());
            d.extend_from_slice(&size.to_le_bytes());
            d.extend_from_slice(&(name.len() as u16).to_le_bytes());
            d.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attributes
            d.extend_from_slice(&0u32.to_le_bytes()); // external attributes
            d.extend_from_slice(&offset.to_le_bytes());
            d.extend_from_slice(name.as_bytes());
        }
        let len = u32::try_from(d.len()).map_err(|_| too_big())?;
        start.checked_add(len).ok_or_else(too_big)?;
        let count = u16::try_from(self.entries.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "over 65535 files"))?;
        d.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        d.extend_from_slice(&[0; 4]); // disks
        d.extend_from_slice(&count.to_le_bytes());
        d.extend_from_slice(&count.to_le_bytes());
        d.extend_from_slice(&len.to_le_bytes());
        d.extend_from_slice(&start.to_le_bytes());
        d.extend_from_slice(&0u16.to_le_bytes());
        self.out.write_all(&d)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_common::fs::pk3::ZipArchive;

    #[test]
    fn crc_of_a_known_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn the_game_reads_it_back() {
        let dir = std::env::temp_dir().join(format!("q3hires-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.pk3");
        let mut z = StoredZip::new(std::fs::File::create(&path).unwrap());
        z.add("textures/a/b_n.tga", b"hello").unwrap();
        z.add("models/c.tga", &[7u8; 1000]).unwrap();
        z.finish().unwrap();
        let a = ZipArchive::open(&path).unwrap();
        let e = a.find("textures/a/b_n.tga").unwrap().clone();
        assert_eq!(a.read(&e).unwrap(), b"hello");
        let e = a.find("models/c.tga").unwrap().clone();
        assert_eq!(e.crc, crc32(&[7u8; 1000]));
        assert_eq!(a.read(&e).unwrap(), vec![7u8; 1000]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
