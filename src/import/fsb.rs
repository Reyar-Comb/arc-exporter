use anyhow::{Context, Result, bail, ensure};
use lewton::{
    audio::{PreviousWindowRight, read_audio_packet},
    header::{read_header_ident, read_header_setup},
};
use memchr::memmem;

pub(super) struct VorbisBank<'a> {
    setup_crc: u32,
    frames: usize,
    packets: &'a [u8],
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    bytes
        .split_off(..count)
        .context("truncated Unity sound bank")
}

fn word(bytes: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(bytes, 4)?.try_into()?))
}

impl<'a> VorbisBank<'a> {
    // One stores one Vorbis clip in each FSB5 v1 bank. Packet lengths are little-endian.
    pub fn parse(mut bytes: &'a [u8]) -> Result<Self> {
        ensure!(
            take(&mut bytes, 4)? == b"FSB5" && word(&mut bytes)? == 1,
            "unsupported FSB version"
        );
        ensure!(
            word(&mut bytes)? == 1,
            "expected one clip in the sound bank"
        );
        let headers_len = word(&mut bytes)? as usize;
        let names_len = word(&mut bytes)? as usize;
        let packets_len = word(&mut bytes)? as usize;
        ensure!(word(&mut bytes)? == 15, "expected Vorbis in the sound bank");

        take(&mut bytes, 32)?; // Remaining fixed header, including hash and reserved fields.
        let mut header = take(&mut bytes, headers_len)?;
        take(&mut bytes, names_len)?;
        let packets = take(&mut bytes, packets_len)?;

        let flags = u64::from_le_bytes(take(&mut header, 8)?.try_into()?);
        let frames = (flags >> 34) as usize;
        ensure!(frames > 0, "empty Vorbis sound bank");
        let mut more = flags & 1 != 0;
        let mut setup_crc = None;
        while more {
            let chunk = word(&mut header)?;
            let mut payload = take(&mut header, ((chunk >> 1) & 0x00ff_ffff) as usize)?;
            if chunk >> 25 == 11 {
                setup_crc = Some(word(&mut payload)?);
            }
            more = chunk & 1 != 0;
        }
        Ok(Self {
            setup_crc: setup_crc.context("missing Vorbis setup checksum")?,
            frames,
            packets,
        })
    }

    pub fn decode(&self, player: &[u8], rate: u32, channels: u8) -> Result<Vec<(i16, i16)>> {
        ensure!(channels == 2 && rate > 0, "invalid stereo opening cue");
        let mut ident = [0; 30];
        ident[..7].copy_from_slice(b"\x01vorbis");
        ident[11] = channels;
        ident[12..16].copy_from_slice(&rate.to_le_bytes());
        ident[28..].copy_from_slice(&[0xb8, 1]); // FMOD uses 256/2048-sample Vorbis blocks.
        let ident = read_header_ident(&ident)?;
        let setup = read_header_setup(find_setup(player, self.setup_crc)?, channels, (8, 11))?;

        let mut window = PreviousWindowRight::new();
        let mut pcm = Vec::new();
        let mut packets = self.packets;
        while pcm.len() < self.frames {
            let len = u16::from_le_bytes(take(&mut packets, 2)?.try_into()?);
            ensure!(!matches!(len, 0 | u16::MAX), "early end of Vorbis stream");
            let packet = take(&mut packets, len as usize)?;
            let block = read_audio_packet(&ident, &setup, packet, &mut window)?;
            pcm.extend(
                block[0]
                    .iter()
                    .copied()
                    .zip(block[1].iter().copied())
                    .take(self.frames - pcm.len()),
            );
        }
        Ok(pcm)
    }
}

// FSB stores only a CRC. Match it against complete setup packets in the local player.
fn find_setup(player: &[u8], crc: u32) -> Result<&[u8]> {
    for offset in memmem::find_iter(player, b"\x05vorbis") {
        let bytes = &player[offset..];
        let mut hash = crc32fast::Hasher::new();
        for (i, byte) in bytes.iter().take(u16::MAX as usize).enumerate() {
            hash.update(std::slice::from_ref(byte));
            if hash.clone().finalize() == crc {
                return Ok(&bytes[..=i]);
            }
        }
    }
    bail!("missing Vorbis setup {crc:08x} in UnityPlayer")
}
