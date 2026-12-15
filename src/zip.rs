//! Forza archives: ordinary zip containers whose entries are stored (0), deflated (8)
//! or compressed with the Xbox 360's LZX (21).
use crate::rd::{be16, le16, le32};
use anyhow::{anyhow, bail, Context, Result};
use std::io::Read;

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    crc: u32,
    csize: usize,
    size: usize,
    header: usize,
}

pub struct Zip {
    data: Vec<u8>,
    pub entries: Vec<Entry>,
}

impl Zip {
    pub fn parse(data: Vec<u8>) -> Result<Zip> {
        let eocd = (0..data.len().saturating_sub(21))
            .rev()
            .take(66000)
            .find(|&i| data[i..].starts_with(b"PK\x05\x06"))
            .ok_or_else(|| anyhow!("not a zip archive"))?;
        let n = le16(&data, eocd + 10) as usize;
        let mut p = le32(&data, eocd + 16) as usize;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            if p + 46 > data.len() || !data[p..].starts_with(b"PK\x01\x02") {
                bail!("damaged zip directory");
            }
            let nl = le16(&data, p + 28) as usize;
            let name = data.get(p + 46..p + 46 + nl).context("damaged zip directory")?;
            entries.push(Entry {
                name: String::from_utf8_lossy(name).replace('\\', "/"),
                method: le16(&data, p + 10),
                crc: le32(&data, p + 16),
                csize: le32(&data, p + 20) as usize,
                size: le32(&data, p + 24) as usize,
                header: le32(&data, p + 42) as usize,
            });
            p += 46 + nl + le16(&data, p + 30) as usize + le16(&data, p + 32) as usize;
        }
        Ok(Zip { data, entries })
    }

    /// Finds an entry by its path or, failing that, its bare file name (case ignored).
    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)).or_else(|| {
            self.entries
                .iter()
                .find(|e| e.name.rsplit('/').next().unwrap_or("").eq_ignore_ascii_case(name))
        })
    }

    pub fn read(&self, e: &Entry) -> Result<Vec<u8>> {
        self.read_inner(e).with_context(|| format!("reading {}", e.name))
    }

    fn read_inner(&self, e: &Entry) -> Result<Vec<u8>> {
        let d = &self.data;
        if e.header + 30 > d.len() {
            bail!("damaged entry");
        }
        let start = e.header + 30 + le16(d, e.header + 26) as usize + le16(d, e.header + 28) as usize;
        let src = d.get(start..start + e.csize).context("truncated entry")?;
        let out = match e.method {
            0 => src.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(e.size.min(1 << 28));
                flate2::read::DeflateDecoder::new(src).take(e.size as u64).read_to_end(&mut v)?;
                v
            }
            21 => xmem_lzx(src, e.size)?,
            m => bail!("unknown compression method {m}"),
        };
        if out.len() != e.size {
            bail!("got {} bytes, expected {}", out.len(), e.size);
        }
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if crc.sum() != e.crc {
            bail!("checksum mismatch");
        }
        Ok(out)
    }
}

/// XMemDecompressStream with default parameters: LZX, 128 KB window, in blocks of 32 KB.
/// Block header: u16 compressed size, or FF, u16 uncompressed size, u16 compressed size.
pub fn xmem_lzx(src: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut lzx = lzxd::Lzxd::new(lzxd::WindowSize::KB128);
    let mut out = Vec::with_capacity(size.min(1 << 28));
    let mut p = 0;
    while out.len() < size {
        if p + 2 > src.len() {
            bail!("LZX data ends early");
        }
        let (usize_, csize);
        if src[p] == 0xff {
            if p + 5 > src.len() {
                bail!("LZX data ends early");
            }
            usize_ = be16(src, p + 1) as usize;
            csize = be16(src, p + 3) as usize;
            p += 5;
        } else {
            usize_ = 0x8000;
            csize = be16(src, p) as usize;
            p += 2;
        }
        let want = usize_.min(size - out.len());
        if csize == 0 || want == 0 {
            bail!("empty LZX block");
        }
        let block = src.get(p..p + csize).context("LZX data ends early")?;
        p += csize;
        let part = lzx.decompress_next(block, want).map_err(|e| anyhow!("LZX: {e}"))?;
        out.extend_from_slice(part);
    }
    Ok(out)
}
