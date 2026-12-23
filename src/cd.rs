//! Audio CDs: find CD drives, read the table of contents and the raw audio,
//! eject, and compute the MusicBrainz disc ID used to look the CD up.

/// Bytes in one raw audio sector (1/75 s of 44.1 kHz stereo 16-bit sound).
pub const SECTOR_BYTES: usize = 2352;
/// Sectors per second.
pub const SECTORS_PER_SEC: u32 = 75;

#[derive(Clone, Debug, PartialEq)]
pub struct TocTrack {
    pub number: u8,
    /// Start of the track as logical block address (0 = start of the disc).
    pub lba: u32,
    pub audio: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toc {
    pub first: u8,
    pub last: u8,
    pub tracks: Vec<TocTrack>,
    /// Logical block address where the disc ends.
    pub leadout: u32,
}

impl Toc {
    pub fn audio_tracks(&self) -> Vec<&TocTrack> {
        self.tracks.iter().filter(|t| t.audio).collect()
    }

    /// Where track `i` (index into `tracks`) ends.
    pub fn track_end(&self, i: usize) -> u32 {
        match self.tracks.get(i + 1) {
            // a data session after the music starts 11400 sectors after its end
            Some(next) if !next.audio && self.tracks[i].audio => next.lba.saturating_sub(11_400),
            Some(next) => next.lba,
            None => self.leadout,
        }
    }

    pub fn track_sectors(&self, i: usize) -> u32 {
        self.track_end(i).saturating_sub(self.tracks[i].lba)
    }

    /// The music part as MusicBrainz sees it: (first, last, leadout, offsets),
    /// offsets with the usual 150-sector lead-in added.
    fn audio_layout(&self) -> (u8, u8, u32, Vec<u32>) {
        let audio: Vec<&TocTrack> = self.audio_tracks();
        if audio.is_empty() {
            return (1, 0, self.leadout + 150, Vec::new());
        }
        let first = audio[0].number;
        let last = audio[audio.len() - 1].number;
        // enhanced CD: a data track after the music
        let leadout = match self.tracks.iter().find(|t| t.number > last && !t.audio) {
            Some(data) => data.lba.saturating_sub(11_400),
            None => self.leadout,
        };
        (first, last, leadout + 150, audio.iter().map(|t| t.lba + 150).collect())
    }

    /// The MusicBrainz disc ID.
    pub fn disc_id(&self) -> String {
        let (first, last, leadout, offsets) = self.audio_layout();
        let mut s = format!("{first:02X}{last:02X}{leadout:08X}");
        for i in 0..99 {
            let off = offsets.get(i).copied().unwrap_or(0);
            s.push_str(&format!("{off:08X}"));
        }
        let digest = sha1_smol::Sha1::from(s.as_bytes()).digest().bytes();
        base64_mb(&digest)
    }

    /// The `toc` value for a MusicBrainz lookup by table of contents.
    pub fn toc_param(&self) -> String {
        let (first, last, leadout, offsets) = self.audio_layout();
        let mut parts = vec![first.to_string(), last.to_string(), leadout.to_string()];
        parts.extend(offsets.iter().map(|o| o.to_string()));
        parts.join("+")
    }
}

/// Base64 with the characters MusicBrainz uses in disc IDs.
fn base64_mb(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ABC[(n >> 18) as usize & 63] as char);
        out.push(ABC[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ABC[(n >> 6) as usize & 63] as char } else { '-' });
        out.push(if chunk.len() > 2 { ABC[n as usize & 63] as char } else { '-' });
    }
    out
}

/// Parse the answer of the drive's "read TOC" command (Windows `CDROM_TOC`).
pub fn parse_toc(buf: &[u8]) -> Result<Toc, String> {
    if buf.len() < 4 {
        return Err("TOC zu kurz".into());
    }
    let first = buf[2];
    let last = buf[3];
    if first == 0 || last < first {
        return Err(crate::i18n::t("Keine Titel auf der CD gefunden", "No tracks found on the CD").into());
    }
    let mut tracks = Vec::new();
    let mut leadout = None;
    // entries for each track plus the lead-out (track number 0xAA)
    for k in 0..=(last - first) as usize + 1 {
        let o = 4 + k * 8;
        if o + 8 > buf.len() {
            break;
        }
        let control = buf[o + 1] >> 4;
        let number = buf[o + 2];
        let (m, s, f) = (buf[o + 5] as u32, buf[o + 6] as u32, buf[o + 7] as u32);
        let lba = ((m * 60 + s) * 75 + f).saturating_sub(150);
        if number == 0xAA {
            leadout = Some(lba);
        } else {
            tracks.push(TocTrack { number, lba, audio: control & 0x4 == 0 });
        }
    }
    let leadout = leadout.ok_or_else(|| "TOC ohne Ende".to_string())?;
    Ok(Toc { first, last, tracks, leadout })
}

/// Letters of all CD/DVD drives.
pub fn drives() -> Vec<char> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_CDROM: u32 = 5;
        (b'A'..=b'Z')
            .map(|l| l as char)
            .filter(|l| {
                let root: Vec<u16> = format!("{l}:\\").encode_utf16().chain(Some(0)).collect();
                unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_CDROM }
            })
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    const IOCTL_CDROM_READ_TOC: u32 = 0x0002_4000;
    const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E;
    const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808;
    const IOCTL_STORAGE_LOAD_MEDIA: u32 = 0x002D_480C;
    const CDDA: u32 = 2;

    pub struct Drive(HANDLE);

    // the handle is only ever used from one thread at a time
    unsafe impl Send for Drive {}

    impl Drop for Drive {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn last_error() -> String {
        std::io::Error::last_os_error().to_string()
    }

    impl Drive {
        pub fn open(letter: char) -> Result<Drive, String> {
            let path: Vec<u16> = format!("\\\\.\\{letter}:").encode_utf16().chain(Some(0)).collect();
            let h = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                return Err(crate::tf!("Laufwerk {}: lässt sich nicht öffnen ({})", "Drive {}: cannot be opened ({})", letter, last_error()));
            }
            Ok(Drive(h))
        }

        fn ioctl(&self, code: u32, input: &[u8], output: &mut [u8]) -> Result<usize, String> {
            let mut got = 0u32;
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    code,
                    if input.is_empty() { std::ptr::null() } else { input.as_ptr() as *const c_void },
                    input.len() as u32,
                    if output.is_empty() { std::ptr::null_mut() } else { output.as_mut_ptr() as *mut c_void },
                    output.len() as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 { Err(last_error()) } else { Ok(got as usize) }
        }

        pub fn read_toc(&self) -> Result<Vec<u8>, String> {
            let mut buf = vec![0u8; 804];
            let n = self.ioctl(IOCTL_CDROM_READ_TOC, &[], &mut buf).map_err(|e| {
                crate::tf!("Keine lesbare Audio-CD im Laufwerk ({})", "No readable audio CD in the drive ({})", e)
            })?;
            buf.truncate(n.max(4));
            Ok(buf)
        }

        /// Read `count` raw audio sectors starting at `lba` into `out`.
        pub fn read_audio(&self, lba: u32, count: u32, out: &mut [u8]) -> Result<(), String> {
            let mut info = [0u8; 16];
            info[0..8].copy_from_slice(&(lba as i64 * 2048).to_le_bytes());
            info[8..12].copy_from_slice(&count.to_le_bytes());
            info[12..16].copy_from_slice(&CDDA.to_le_bytes());
            let want = count as usize * super::SECTOR_BYTES;
            let n = self.ioctl(IOCTL_CDROM_RAW_READ, &info, &mut out[..want])?;
            if n < want {
                return Err(format!("{n} / {want} Bytes"));
            }
            Ok(())
        }

        pub fn eject(&self) -> Result<(), String> {
            self.ioctl(IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []).map(|_| ())
        }

        pub fn close_tray(&self) -> Result<(), String> {
            self.ioctl(IOCTL_STORAGE_LOAD_MEDIA, &[], &mut []).map(|_| ())
        }
    }
}

#[cfg(windows)]
pub use win::Drive;

#[cfg(not(windows))]
pub struct Drive;

#[cfg(not(windows))]
impl Drive {
    pub fn open(_letter: char) -> Result<Drive, String> {
        Err(crate::i18n::t("CDs lesen geht nur unter Windows", "Reading CDs only works on Windows").into())
    }
    pub fn read_toc(&self) -> Result<Vec<u8>, String> {
        Err(String::new())
    }
    pub fn read_audio(&self, _lba: u32, _count: u32, _out: &mut [u8]) -> Result<(), String> {
        Err(String::new())
    }
    pub fn eject(&self) -> Result<(), String> {
        Err(String::new())
    }
    pub fn close_tray(&self) -> Result<(), String> {
        Err(String::new())
    }
}

pub fn read_toc(letter: char) -> Result<Toc, String> {
    let d = Drive::open(letter)?;
    parse_toc(&d.read_toc()?)
}

/// Open the tray, or close it when it is open already.
pub fn eject(letter: char) -> Result<(), String> {
    let d = Drive::open(letter)?;
    d.eject().or_else(|_| d.close_tray())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_toc() -> Toc {
        // the example from MusicBrainz' description of the disc ID
        let offsets = [150u32, 15363, 32314, 46592, 63414, 80489];
        Toc {
            first: 1,
            last: 6,
            tracks: offsets.iter().enumerate().map(|(i, o)| TocTrack { number: i as u8 + 1, lba: o - 150, audio: true }).collect(),
            leadout: 95462 - 150,
        }
    }

    #[test]
    fn disc_id_matches_musicbrainz_example() {
        let toc = sample_toc();
        assert_eq!(toc.disc_id(), "49HHV7Eb8UKF3aQiNmu1GR8vKTY-");
        assert_eq!(toc.toc_param(), "1+6+95462+150+15363+32314+46592+63414+80489");
        assert_eq!(toc.track_sectors(0), 15363 - 150);
        assert_eq!(toc.track_sectors(5), 95462 - 80489);
    }

    #[test]
    fn parses_raw_toc() {
        // two audio tracks and the lead-out, in the drive's MSF format
        let mut buf = vec![0u8, 26, 1, 2];
        let entry = |ctrl: u8, num: u8, m: u8, s: u8, f: u8| vec![0, ctrl << 4 | 1, num, 0, 0, m, s, f];
        buf.extend(entry(0, 1, 0, 2, 0)); // 00:02:00 → LBA 0
        buf.extend(entry(0, 2, 3, 20, 10)); // 03:20:10 → LBA 14860
        buf.extend(entry(0, 0xAA, 7, 0, 0)); // 07:00:00 → LBA 31350
        let toc = parse_toc(&buf).unwrap();
        assert_eq!(toc.tracks.len(), 2);
        assert_eq!(toc.tracks[1].lba, (3 * 60 + 20) * 75 + 10 - 150);
        assert_eq!(toc.leadout, 7 * 60 * 75 - 150);
        assert!(toc.tracks.iter().all(|t| t.audio));
    }

    #[test]
    fn enhanced_cd_leaves_out_data_track() {
        let mut toc = sample_toc();
        toc.tracks.push(TocTrack { number: 7, lba: 100_000, audio: false });
        toc.last = 7;
        toc.leadout = 120_000;
        assert_eq!(toc.audio_tracks().len(), 6);
        assert_eq!(toc.track_end(5), 100_000 - 11_400);
        assert!(toc.toc_param().starts_with(&format!("1+6+{}+", 100_000 - 11_400 + 150)));
    }
}
