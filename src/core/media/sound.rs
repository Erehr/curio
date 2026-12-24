//! Sound as numbers: the loudness a waveform draws, and the samples that tell which recordings are alike.

use std::path::Path;

use crate::core::media::reader;

/// How many peaks a waveform keeps; thumbnails and the audio player share them.
pub const WAVE_POINTS: usize = 480;
/// Low sample rate: only the loudness is wanted, and measuring stays quick.
const WAVE_RATE: u32 = 4000;

/// Loudness peaks (0-255, loudest = 255) measured once and kept in the cache.
pub fn waveform(src: &Path, cache: &Path, key: &str) -> Result<Vec<u8>, String> {
    let out = cache.join(format!("{key}.wave"));
    if let Ok(b) = std::fs::read(&out) {
        if !b.is_empty() {
            return Ok(b);
        }
    }
    let peaks = reader::sound(src, WAVE_RATE, None, Peaks::default, Peaks::feed)?.finish(WAVE_POINTS);
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let tmp = cache.join(format!("{key}.{:016x}.tmp", fastrand::u64(..)));
    if std::fs::write(&tmp, &peaks).is_err() || std::fs::rename(&tmp, &out).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(peaks)
}

/// The first `seconds` of a sound as mono 16-bit samples at `rate`.
pub fn pcm(src: &Path, rate: u32, seconds: u32) -> Result<Vec<i16>, String> {
    let bytes = reader::sound(src, rate, Some(seconds), Vec::new, |all: &mut Vec<u8>, part| all.extend_from_slice(part))?;
    Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

/// Blocks kept while a sound streams in; past this, neighbours are merged and each block covers twice the samples.
const PEAK_BLOCKS: usize = 8192;

/// The loudest sample of each block of 16-bit audio, for a sound of unknown length read as it is decoded.
#[derive(Default)]
pub struct Peaks {
    blocks: Vec<u16>,
    per: usize,
    fill: usize,
    carry: Option<u8>,
}

impl Peaks {
    pub fn feed(&mut self, mut pcm: &[u8]) {
        if let Some(lo) = self.carry.take() {
            let Some((&hi, rest)) = pcm.split_first() else {
                self.carry = Some(lo);
                return;
            };
            self.sample(i16::from_le_bytes([lo, hi]));
            pcm = rest;
        }
        let mut it = pcm.chunks_exact(2);
        for b in &mut it {
            self.sample(i16::from_le_bytes([b[0], b[1]]));
        }
        self.carry = it.remainder().first().copied();
    }

    fn sample(&mut self, v: i16) {
        let v = v.unsigned_abs();
        match self.blocks.last_mut() {
            Some(last) if self.fill > 0 => *last = (*last).max(v),
            _ => self.blocks.push(v),
        }
        self.fill += 1;
        if self.fill >= self.per.max(1) {
            self.fill = 0;
            if self.blocks.len() >= PEAK_BLOCKS {
                self.blocks = self.blocks.chunks(2).map(|p| p.iter().copied().max().unwrap_or(0)).collect();
                self.per = self.per.max(1) * 2;
            }
        }
    }

    pub fn finish(&self, points: usize) -> Vec<u8> {
        let n = self.blocks.len();
        let points = points.max(1).min(n.max(1));
        let mut top = vec![0u32; points];
        for (i, v) in self.blocks.iter().enumerate() {
            let slot = i * points / n.max(1);
            top[slot] = top[slot].max(*v as u32);
        }
        let max = top.iter().copied().max().unwrap_or(0).max(1);
        top.into_iter().map(|v| (v * 255 / max) as u8).collect()
    }
}
