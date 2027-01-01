//! A streaming TIFF writer.
//!
//! The `tiff` crate (0.9) writes a compressed image corrupt when it is given
//! as strips (whole-image writes are fine, but a 7200 dpi frame must not be
//! held whole), and it cannot apply a predictor. So the container is written
//! here: strips are compressed and written as the bands arrive, and the
//! directory goes at the end, once every strip's offset is known.
//!
//! Little-endian, classic TIFF (offsets are 32-bit, so a file over 4 GB is
//! refused; an 80-megapixel 16-bit RGB frame is 480 MB). Chunky RGB or grey,
//! (an optional fourth sample is the infrared plane), 8 or 16 bit, optional LZW or Deflate with the horizontal predictor.

use std::io::{self, Seek, SeekFrom, Write};

use crate::settings::Compression;

const BYTE: u16 = 1;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const ASCII: u16 = 2;
const UNDEFINED: u16 = 7;

pub struct TiffWriter<W: Write + Seek> {
    out: W,
    width: u32,
    height: u32,
    channels: u16,
    depth: u16,
    compression: Compression,
    rows_per_strip: u32,
    profile: Option<Vec<u8>>,
    xmp: Option<Vec<u8>>,
    exif: Option<crate::exif::ExifTags>,
    strips: Vec<(u32, u32)>,
    rows_written: u32,
}

impl<W: Write + Seek> TiffWriter<W> {
    pub fn new(mut out: W, width: u32, height: u32, channels: u16, depth: u16, compression: Compression, rows_per_strip: u32, profile: Option<Vec<u8>>) -> io::Result<Self> {
        // Header: byte order, magic, and room for the directory offset.
        out.write_all(b"II*\0\0\0\0\0")?;
        Ok(Self { out, width, height, channels, depth, compression, rows_per_strip, profile, xmp: None, exif: None, strips: Vec::new(), rows_written: 0 })
    }

    /// Embed an XMP packet (tag 700).
    pub fn with_xmp(mut self, xmp: Option<Vec<u8>>) -> Self {
        self.xmp = xmp;
        self
    }

    /// Embed the EXIF tags: the text in IFD0, and the Exif and GPS directories, which
    /// `finish` places in the file.
    pub fn with_exif(mut self, exif: Option<crate::exif::ExifTags>) -> Self {
        self.exif = exif;
        self
    }

    /// Write the next `rows` rows as strips of `rows_per_strip`, compressing
    /// the strips of this call on all cores. `samples` are 8-bit.
    pub fn write_rows_u8(&mut self, rows: u32, samples: &[u8]) -> io::Result<()> {
        self.write_rows(rows, samples.len(), |range| samples[range].to_vec())
    }

    /// The same for 16-bit samples in native order.
    pub fn write_rows_u16(&mut self, rows: u32, samples: &[u16]) -> io::Result<()> {
        self.write_rows(rows, samples.len() * 2, |range| samples[range.start / 2..range.end / 2].iter().flat_map(|x| x.to_le_bytes()).collect())
    }

    /// `bytes_of(range)` yields the little-endian bytes of that byte range of
    /// the band; each strip is predicted, compressed and queued in order.
    fn write_rows(&mut self, rows: u32, total_bytes: usize, bytes_of: impl Fn(std::ops::Range<usize>) -> Vec<u8> + Sync) -> io::Result<()> {
        let row_bytes = self.width as usize * self.channels as usize * (self.depth as usize / 8);
        if total_bytes != rows as usize * row_bytes || self.rows_written + rows > self.height {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "rows do not match the image"));
        }
        // Strip boundaries within this band.
        let strips: Vec<(u32, std::ops::Range<usize>)> = (0..rows)
            .step_by(self.rows_per_strip as usize)
            .map(|r| (self.rows_per_strip.min(rows - r), r as usize * row_bytes..(r + self.rows_per_strip.min(rows - r)) as usize * row_bytes))
            .collect();

        let (compression, step, row_len, depth) = (self.compression, self.channels as usize, self.width as usize * self.channels as usize, self.depth);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(strips.len()).max(1);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut done: Vec<Option<io::Result<Vec<u8>>>> = (0..strips.len()).map(|_| None).collect();
        let (send, recv) = std::sync::mpsc::channel::<(usize, io::Result<Vec<u8>>)>();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let (send, next, strips, bytes_of) = (send.clone(), &next, &strips, &bytes_of);
                scope.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= strips.len() {
                            break;
                        }
                        let _ = send.send((i, compress(bytes_of(strips[i].1.clone()), compression, depth, row_len, step)));
                    }
                });
            }
            drop(send);
            for (i, r) in recv {
                done[i] = Some(r);
            }
        });

        for ((strip_rows, _), result) in strips.iter().zip(done) {
            let bytes = result.ok_or_else(|| io::Error::other("a strip was not compressed"))??;
            let at = self.out.stream_position()?;
            let off = u32::try_from(at).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "TIFF over 4 GB"))?;
            self.out.write_all(&bytes)?;
            // Keep strips word-aligned; the byte count excludes the pad.
            if bytes.len() % 2 == 1 {
                self.out.write_all(&[0])?;
            }
            self.strips.push((off, bytes.len() as u32));
            self.rows_written += strip_rows;
        }
        Ok(())
    }

    /// Write the directory and finish. Fails if rows are missing.
    pub fn finish(mut self) -> io::Result<()> {
        if self.rows_written != self.height {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "fewer rows than the image has"));
        }
        let mut entries: Vec<(u16, u16, u32, Vec<u8>)> = Vec::new();
        let short = |v: u16| v.to_le_bytes().to_vec();
        let shorts = |v: &[u16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        let longs = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();

        entries.push((256, LONG, 1, longs(&[self.width])));
        entries.push((257, LONG, 1, longs(&[self.height])));
        entries.push((258, SHORT, self.channels as u32, shorts(&vec![self.depth; self.channels as usize])));
        entries.push((
            259,
            SHORT,
            1,
            short(match self.compression {
                Compression::None => 1,
                Compression::Lzw => 5,
                Compression::Deflate => 8,
            }),
        ));
        entries.push((262, SHORT, 1, short(if self.channels == 1 { 1 } else { 2 })));
        let n = self.strips.len() as u32;
        entries.push((273, LONG, n, longs(&self.strips.iter().map(|s| s.0).collect::<Vec<_>>())));
        entries.push((277, SHORT, 1, short(self.channels)));
        entries.push((278, LONG, 1, longs(&[self.rows_per_strip])));
        entries.push((279, LONG, n, longs(&self.strips.iter().map(|s| s.1).collect::<Vec<_>>())));
        entries.push((284, SHORT, 1, short(1)));
        let software = concat!("Negative Vibes ", env!("CARGO_PKG_VERSION"), "\0");
        entries.push((305, ASCII, software.len() as u32, software.as_bytes().to_vec()));
        if self.compression != Compression::None {
            entries.push((317, SHORT, 1, short(2))); // horizontal differencing
        }
        if self.channels == 4 {
            // The fourth sample is infrared, which has no TIFF name: "unspecified".
            entries.push((338, SHORT, 1, short(0)));
        }
        if let Some(x) = &self.xmp {
            entries.push((700, BYTE, x.len() as u32, x.clone()));
        }
        if let Some(p) = &self.profile {
            entries.push((34675, UNDEFINED, p.len() as u32, p.clone()));
        }
        // The EXIF tags as the JPEG and PNG blocks have them, with pointers to the two directories.
        let exif = self.exif.take();
        if let Some(tags) = &exif {
            entries.extend(tags.ifd0.iter().map(|e| (e.tag, e.typ, e.count, e.data.clone())));
            entries.push((34665, LONG, 1, vec![0; 4]));
            if tags.gps.is_some() {
                entries.push((34853, LONG, 1, vec![0; 4]));
            }
        }
        entries.sort_by_key(|e| e.0);

        // Values over 4 bytes go after the directory's own entries.
        let ifd_at = self.out.stream_position()?;
        let ifd_at = ifd_at + ifd_at % 2;
        let table_len = 2 + 12 * entries.len() as u64 + 4;
        let mut extra_at = ifd_at + table_len;
        let mut table = Vec::new();
        let mut extra: Vec<u8> = Vec::new();
        table.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (tag, typ, count, value) in &entries {
            table.extend_from_slice(&tag.to_le_bytes());
            table.extend_from_slice(&typ.to_le_bytes());
            table.extend_from_slice(&count.to_le_bytes());
            if value.len() <= 4 {
                let mut inline = value.clone();
                inline.resize(4, 0);
                table.extend_from_slice(&inline);
            } else {
                let off = u32::try_from(extra_at).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "TIFF over 4 GB"))?;
                table.extend_from_slice(&off.to_le_bytes());
                extra.extend_from_slice(value);
                if value.len() % 2 == 1 {
                    extra.push(0);
                }
                extra_at = ifd_at + table_len + extra.len() as u64;
            }
        }
        table.extend_from_slice(&0u32.to_le_bytes()); // no further directory

        // The EXIF directory follows the values, then the GPS directory. Their offsets are
        // from the start of the file, so they are laid out now, and the pointers set.
        if let Some(tags) = &exif {
            if extra.len() % 2 == 1 {
                extra.push(0);
            }
            let offset = |at: u64| u32::try_from(at).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "TIFF over 4 GB"));
            let exif_at = ifd_at + table_len + extra.len() as u64;
            let exif_bytes = crate::exif::ifd(&tags.exif, offset(exif_at)?);
            let gps_at = exif_at + exif_bytes.len() as u64;
            let pointer = |tag: u16| entries.iter().position(|e| e.0 == tag).map(|i| 2 + 12 * i + 8);
            table[pointer(34665).expect("added above")..][..4].copy_from_slice(&offset(exif_at)?.to_le_bytes());
            extra.extend(exif_bytes);
            if let Some(gps) = &tags.gps {
                table[pointer(34853).expect("added above")..][..4].copy_from_slice(&offset(gps_at)?.to_le_bytes());
                extra.extend(crate::exif::ifd(gps, offset(gps_at)?));
            }
        }

        if ifd_at > self.out.stream_position()? {
            self.out.write_all(&[0])?;
        }
        self.out.write_all(&table)?;
        self.out.write_all(&extra)?;
        let ifd = u32::try_from(ifd_at).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "TIFF over 4 GB"))?;
        self.out.seek(SeekFrom::Start(4))?;
        self.out.write_all(&ifd.to_le_bytes())?;
        self.out.flush()
    }
}

/// Predict (for compressed output) and compress one strip of little-endian bytes.
fn compress(mut data: Vec<u8>, compression: Compression, depth: u16, row_len: usize, step: usize) -> io::Result<Vec<u8>> {
    if compression == Compression::None {
        return Ok(data);
    }
    if depth == 16 {
        let mut v: Vec<u16> = data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        predict_u16(&mut v, row_len, step);
        data = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    } else {
        predict_u8(&mut data, row_len, step);
    }
    match compression {
        Compression::None => Ok(data),
        Compression::Deflate => {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
            z.write_all(&data)?;
            z.finish()
        }
        Compression::Lzw => {
            weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8).encode(&data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
        }
    }
}

/// Horizontal differencing: each sample minus the one `step` before it in
/// its row, which makes smooth gradients compress far better.
fn predict_u8(data: &mut [u8], row_len: usize, step: usize) {
    for row in data.chunks_mut(row_len) {
        for i in (step..row.len()).rev() {
            row[i] = row[i].wrapping_sub(row[i - step]);
        }
    }
}

fn predict_u16(data: &mut [u16], row_len: usize, step: usize) {
    for row in data.chunks_mut(row_len) {
        for i in (step..row.len()).rev() {
            row[i] = row[i].wrapping_sub(row[i - step]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differencing_is_undone_by_a_running_sum() {
        let original: Vec<u16> = vec![10, 20, 30, 12, 24, 36, 14, 29, 40, 100, 200, 300];
        let mut d = original.clone();
        predict_u16(&mut d, 6, 3);
        assert_eq!(&d[..3], &[10, 20, 30], "first pixel of a row is kept");
        assert_eq!(&d[3..6], &[2, 4, 6]);
        // Undo like a TIFF reader: running sum along the row.
        for row in d.chunks_mut(6) {
            for i in 3..row.len() {
                row[i] = row[i].wrapping_add(row[i - 3]);
            }
        }
        assert_eq!(d, original);
    }

    #[test]
    fn eight_bit_differencing_wraps() {
        let mut d = vec![250u8, 3];
        predict_u8(&mut d, 2, 1);
        assert_eq!(d, vec![250, 9]); // 3 - 250 mod 256
    }

    /// A small picture with no metadata, written the way raw scans are.
    fn plain_file(channels: u16, depth: u16, compression: Compression) -> Vec<u8> {
        let (w, h) = (7u32, 5u32);
        let mut buf = Vec::new();
        {
            let mut t = TiffWriter::new(std::io::Cursor::new(&mut buf), w, h, channels, depth, compression, 2, None).unwrap();
            let n = (w * h * channels as u32) as usize;
            if depth == 8 {
                t.write_rows_u8(h, &(0..n).map(|i| (i * 37 % 256) as u8).collect::<Vec<u8>>()).unwrap();
            } else {
                t.write_rows_u16(h, &(0..n).map(|i| (i * 997 % 65536) as u16).collect::<Vec<u16>>()).unwrap();
            }
            t.finish().unwrap();
        }
        buf
    }

    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3))
    }

    #[test]
    fn without_metadata_the_bytes_are_as_before() {
        let got: Vec<(usize, u64)> =
            [plain_file(3, 8, Compression::None), plain_file(1, 16, Compression::Deflate), plain_file(3, 16, Compression::Lzw)].iter().map(|b| (b.len(), fnv(b))).collect();
        // Measured before the EXIF tags went into TIFF, so raw scans are unchanged.
        assert_eq!(got, vec![(304, 9492034598837287961), (254, 15896783003458374937), (304, 16018042091469678924)]);
    }

    const W: u32 = 7;
    const H: u32 = 5;

    /// A picture written with `meta`'s EXIF tags, and its samples as little-endian bytes.
    fn picture(channels: u16, depth: u16, compression: Compression, meta: Option<&crate::metadata::Metadata>) -> (Vec<u8>, Vec<u8>) {
        let n = (W * H * channels as u32) as usize;
        let bytes: Vec<u8> = if depth == 8 { (0..n).map(|i| (i * 37 % 256) as u8).collect() } else { (0..n).flat_map(|i| ((i * 997 % 65536) as u16).to_le_bytes()).collect() };
        let mut buf = Vec::new();
        {
            let exif = meta.and_then(crate::exif::exif_tags);
            let mut t = TiffWriter::new(std::io::Cursor::new(&mut buf), W, H, channels, depth, compression, 2, None).unwrap().with_xmp(None).with_exif(exif);
            if depth == 8 {
                t.write_rows_u8(H, &bytes).unwrap();
            } else {
                t.write_rows_u16(H, &bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<u16>>()).unwrap();
            }
            t.finish().unwrap();
        }
        (buf, bytes)
    }

    /// The entries of the directory at `at`: (tag, type, count, value bytes). Every value and
    /// directory must lie inside the file and start on a word boundary.
    fn read_ifd(b: &[u8], at: usize) -> Vec<(u16, u16, u32, Vec<u8>)> {
        let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        assert!(at.is_multiple_of(2) && at + 2 <= b.len(), "directory at {at} is misplaced");
        let n = u16_at(at) as usize;
        assert!(at + 2 + 12 * n + 4 <= b.len(), "directory at {at} runs past the end");
        (0..n)
            .map(|i| {
                let e = at + 2 + 12 * i;
                let (tag, typ, count) = (u16_at(e), u16_at(e + 2), u32_at(e + 4));
                let unit = match typ {
                    1 | 2 | 7 => 1,
                    3 => 2,
                    4 => 4,
                    5 => 8,
                    t => panic!("unexpected type {t}"),
                };
                let size = count as usize * unit;
                let value = if size <= 4 {
                    e + 8
                } else {
                    let off = u32_at(e + 8) as usize;
                    assert!(off.is_multiple_of(2), "tag {tag} starts off a word boundary");
                    assert!(off + size <= b.len(), "tag {tag} points past the end of the file");
                    off
                };
                (tag, typ, count, b[value..value + size].to_vec())
            })
            .collect()
    }

    fn value(tags: &[(u16, u16, u32, Vec<u8>)], tag: u16) -> Option<&[u8]> {
        tags.iter().find(|t| t.0 == tag).map(|t| t.3.as_slice())
    }

    fn pointer(tags: &[(u16, u16, u32, Vec<u8>)], tag: u16) -> Option<usize> {
        value(tags, tag).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize)
    }

    fn ascending(tags: &[(u16, u16, u32, Vec<u8>)]) -> bool {
        tags.windows(2).all(|w| w[0].0 < w[1].0)
    }

    /// The raw strips of an uncompressed file, joined.
    fn strip_bytes(file: &[u8], ifd0: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let longs = |v: &[u8]| v.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<u32>>();
        let (offs, counts) = (longs(value(ifd0, 273).unwrap()), longs(value(ifd0, 279).unwrap()));
        offs.iter().zip(counts).flat_map(|(o, c)| file[*o as usize..][..c as usize].to_vec()).collect()
    }

    /// What a TIFF reader makes of the file, compared with the samples written.
    fn decodes_to(file: &[u8], bytes: &[u8], depth: u16) {
        let mut d = tiff::decoder::Decoder::new(std::io::Cursor::new(file)).unwrap().with_limits(tiff::decoder::Limits::unlimited());
        match d.read_image().unwrap() {
            tiff::decoder::DecodingResult::U8(v) => assert_eq!((depth, v.as_slice()), (8, bytes)),
            tiff::decoder::DecodingResult::U16(v) => assert_eq!((depth, v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>().as_slice()), (16, bytes)),
            _ => panic!("unexpected sample type"),
        }
    }

    fn full_metadata() -> crate::metadata::Metadata {
        crate::metadata::Metadata {
            title: "Beach at Skagen".into(),
            caption: "Not used for the description".into(),
            creator: "Jo Lindqvist".into(),
            copyright: "© 1987 Jo".into(),
            scanner: "OpticFilm 8200i".into(),
            date_taken: "1987-06-15".into(),
            gps: "57.7,10.6".into(),
            ..Default::default()
        }
    }

    #[test]
    fn every_layout_reads_back_with_its_pixels() {
        for (channels, depth, compression) in [(3, 8, Compression::None), (1, 16, Compression::Deflate), (3, 16, Compression::Lzw)] {
            for meta in [None, Some(crate::metadata::Metadata { date_taken: "1987-06-15".into(), ..Default::default() }), Some(full_metadata())] {
                let (file, bytes) = picture(channels, depth, compression, meta.as_ref());
                let ifd0 = read_ifd(&file, u32::from_le_bytes([file[4], file[5], file[6], file[7]]) as usize);
                assert!(ascending(&ifd0), "tags out of order: {:?}", ifd0.iter().map(|t| t.0).collect::<Vec<_>>());
                decodes_to(&file, &bytes, depth);
                if compression == Compression::None {
                    assert_eq!(strip_bytes(&file, &ifd0), bytes);
                }
            }
        }
    }

    #[test]
    fn the_date_alone_goes_into_an_exif_directory() {
        let meta = crate::metadata::Metadata { date_taken: "1987-06-15".into(), ..Default::default() };
        let (file, _) = picture(3, 8, Compression::None, Some(&meta));
        let ifd0 = read_ifd(&file, u32::from_le_bytes([file[4], file[5], file[6], file[7]]) as usize);
        assert!(value(&ifd0, 270).is_none() && value(&ifd0, 272).is_none() && value(&ifd0, 34853).is_none());
        let exif = read_ifd(&file, pointer(&ifd0, 34665).expect("an EXIF directory"));
        assert_eq!(value(&exif, 0x9003).unwrap(), b"1987:06:15 12:00:00\0");
        assert_eq!(value(&exif, 0x9004).unwrap(), b"1987:06:15 12:00:00\0");
        assert_eq!(value(&exif, 0x9000).unwrap(), b"0230");
    }

    #[test]
    fn everything_goes_into_the_tiff_with_gps_and_utf8() {
        let (file, _) = picture(3, 16, Compression::Deflate, Some(&full_metadata()));
        let ifd0 = read_ifd(&file, u32::from_le_bytes([file[4], file[5], file[6], file[7]]) as usize);
        assert!(ascending(&ifd0));
        assert_eq!(value(&ifd0, 270).unwrap(), b"Beach at Skagen\0", "the title wins over the caption");
        assert_eq!(value(&ifd0, 272).unwrap(), b"OpticFilm 8200i\0");
        assert_eq!(value(&ifd0, 315).unwrap(), b"Jo Lindqvist\0");
        assert_eq!(value(&ifd0, 33432).unwrap(), "© 1987 Jo\0".as_bytes());
        let exif = read_ifd(&file, pointer(&ifd0, 34665).unwrap());
        assert!(ascending(&exif));
        assert_eq!(value(&exif, 0x9003).unwrap(), b"1987:06:15 12:00:00\0");
        let gps = read_ifd(&file, pointer(&ifd0, 34853).unwrap());
        assert!(ascending(&gps));
        assert_eq!((value(&gps, 1).unwrap(), value(&gps, 3).unwrap()), (b"N\0".as_slice(), b"E\0".as_slice()));
        assert_eq!(gps.iter().find(|t| t.0 == 2).map(|t| t.2), Some(3), "latitude is three rationals");
    }

    #[test]
    fn the_store_reads_a_file_with_metadata() {
        let dir = std::env::temp_dir().join(format!("nv-tiff-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (channels, depth, compression) in [(3, 8, Compression::None), (1, 16, Compression::Deflate), (3, 16, Compression::Lzw)] {
            let (file, bytes) = picture(channels, depth, compression, Some(&full_metadata()));
            let path = dir.join(format!("{channels}-{depth}.tif"));
            std::fs::write(&path, &file).unwrap();
            let buf = nv_store::RawReader::read(&path).expect("the store reads it");
            assert_eq!((buf.width as u32, buf.effective_height() as u32, buf.channels as u16, buf.depth as u16), (W, H, channels, depth));
            assert!(buf.as_bytes() == bytes.as_slice(), "{channels} channels, {depth} bit");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn embed_metadata_off_embeds_nothing() {
        let s = crate::settings::ExportSettings { embed_metadata: false, metadata: full_metadata(), ..Default::default() };
        assert!(crate::encode::exif_tags_for(&s).is_none());
        let on = crate::settings::ExportSettings { metadata: full_metadata(), ..Default::default() };
        assert!(crate::encode::exif_tags_for(&on).is_some());
    }

    /// With NV_META_OUT set to a folder, writes one TIFF and one PNG with full metadata there,
    /// for reading with other programs. Does nothing otherwise.
    #[test]
    fn write_meta_samples_when_asked() {
        let Some(dir) = std::env::var_os("NV_META_OUT") else { return };
        let dir = std::path::PathBuf::from(dir);
        let (file, _) = picture(3, 16, Compression::Deflate, Some(&full_metadata()));
        std::fs::write(dir.join("sample.tif"), file).unwrap();
        let bytes: Vec<u8> = (0..W * H * 3).map(|i| (i * 37 % 256) as u8).collect();
        let mut info = png::Info::with_size(W, H);
        info.color_type = png::ColorType::Rgb;
        info.bit_depth = png::BitDepth::Eight;
        info.exif_metadata = crate::exif::exif_block(&full_metadata()).map(std::borrow::Cow::Owned);
        let encoder = png::Encoder::with_info(std::io::BufWriter::new(std::fs::File::create(dir.join("sample.png")).unwrap()), info).unwrap();
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }
}
