//! Native NetEase Cloud Music (`cloudmusic.exe`) playback reader via incremental
//! `cloudmusic.elog` decoding — inspired by `xiaotang-daozai`'s zero-SMTC approach.
//!
//! Reads `%LOCALAPPDATA%\NetEase\CloudMusic\cloudmusic.elog` read-only with ZERO
//! WinRT/SMTC calls, ZERO process injection, and ZERO interference with NetEase's
//! background track auto-advance. Provides exact `song_id`, instant play/pause state,
//! and real-time progress sync when dragging the seek bar (`setPlayingPosition`).

use crate::win_util::{get_tick_ms, to_wide};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

const MAX_REPLAY_BYTES: u64 = 3 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct NetEaseElogSnapshot {
    pub song_id: u64,
    pub title: String,
    pub artist: String,
    #[allow(dead_code)]
    pub duration_ms: i64,
    pub position_ms: i64,
    pub is_playing: bool,
    pub sampled_at: Instant,
}

/// Deterministic single-byte bijection used by NetEase Cloud Music `cloudmusic.elog`.
#[inline]
pub fn decode_elog_byte(byte: u8) -> u8 {
    let high = byte >> 4;
    let low = byte & 15;
    ((high ^ ((low + 8) & 15)) << 4) | ((byte >> 6) << 2) | (!high & 3)
}

#[derive(Debug, Default, Clone)]
struct ElogPlaybackState {
    song_id: Option<u64>,
    title: String,
    artist: String,
    duration_ms: i64,
    base_pos_ms: i64,
    is_playing: bool,
    ready: bool,
    last_counter: u64,
    observed_tick_ms: u64,
}

impl ElogPlaybackState {
    fn position_at(&self, now_tick_ms: u64) -> i64 {
        let elapsed = if self.is_playing {
            now_tick_ms.saturating_sub(self.observed_tick_ms) as i64
        } else {
            0
        };
        let pos = (self.base_pos_ms + elapsed).max(0);
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }

    fn apply_metadata(&mut self, id: u64, title: String, artist: String, duration_ms: i64) {
        if self.song_id != Some(id) {
            self.song_id = Some(id);
            self.title = title;
            self.artist = artist;
            self.duration_ms = duration_ms.max(0);
            self.base_pos_ms = 0;
            self.ready = false;
        } else {
            if !title.is_empty() {
                self.title = title;
            }
            if !artist.is_empty() {
                self.artist = artist;
            }
            if duration_ms > 0 {
                self.duration_ms = duration_ms;
            }
        }
    }

    fn ingest_line(&mut self, line: &str, expected_pid: u32, now_tick_ms: u64, replay: bool) {
        let Some((header, body)) = line.strip_prefix('[').and_then(|s| s.split_once(']')) else {
            return;
        };
        let mut parts = header.split(':');
        if parts.next().and_then(|s| s.parse::<u32>().ok()) != Some(expected_pid) {
            return;
        }
        // Field 0: pid, Field 1: tid, Field 2: MMDD/HHMMSS, Field 3: monotonic ms tick counter
        let Some(counter) = parts
            .nth(2)
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|c| *c >= self.last_counter)
        else {
            return;
        };

        let event_tick_ms = if replay {
            // `counter` in cloudmusic.elog is Windows `GetTickCount()` (32-bit ms since boot).
            // Recover exact historical tick time relative to `now_tick_ms` when within 12 hours.
            let age_u32 = (now_tick_ms as u32).wrapping_sub(counter as u32) as u64;
            if age_u32 <= 12 * 3600 * 1000 {
                now_tick_ms.saturating_sub(age_u32)
            } else {
                now_tick_ms
            }
        } else {
            now_tick_ms
        };

        if body.contains("\"exitApp\"") {
            *self = Self::default();
            return;
        }

        let Some((_, playing_body)) = body.split_once("【playing】,") else {
            return;
        };
        let Some((event, args)) = playing_body
            .trim()
            .strip_prefix('"')
            .and_then(|s| s.split_once("\","))
        else {
            return;
        };

        if matches!(event, "playOneTrackInPlayingList" | "checkPlayPrivilege") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
                if let Some((id, title, artist, dur_ms)) = extract_track_meta(&val) {
                    if event == "checkPlayPrivilege"
                        && self.song_id.is_some()
                        && self.song_id != Some(id)
                    {
                        return;
                    }
                    self.apply_metadata(id, title, artist, dur_ms);
                    self.last_counter = counter;
                    self.observed_tick_ms = event_tick_ms;
                }
            }
        } else if event == "playingSource" {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
                let id = val
                    .get("playInfo")
                    .and_then(|p| p.get("songId"))
                    .or_else(|| val.get("songId"))
                    .and_then(parse_song_id);
                if let Some(id) = id {
                    if self.song_id != Some(id) {
                        self.apply_metadata(id, String::new(), String::new(), 0);
                    }
                    self.last_counter = counter;
                }
            }
        } else if event.starts_with("native") && event.contains("load完成") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
                if let Some(id) = val.get("songId").and_then(parse_song_id) {
                    if self.song_id != Some(id) {
                        self.apply_metadata(id, String::new(), String::new(), 0);
                    }
                    self.base_pos_ms = 0;
                    self.is_playing = true;
                    self.ready = true;
                    self.last_counter = counter;
                    self.observed_tick_ms = event_tick_ms;
                }
            }
        } else if event == "setPlayingPosition" && self.song_id.is_some() {
            if let Some(secs) = args
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|p| p.is_finite() && (0.0..86400.0).contains(p))
            {
                self.base_pos_ms = (secs * 1000.0).round() as i64;
                self.ready = true;
                self.last_counter = counter;
                self.observed_tick_ms = event_tick_ms;
            }
        } else if event.starts_with("native") && event.ends_with("state") && self.song_id.is_some()
        {
            if let Some(status) = args
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .filter(|s| matches!(s, 1 | 2))
            {
                self.base_pos_ms = self.position_at(event_tick_ms);
                self.is_playing = status == 1;
                self.ready = true;
                self.last_counter = counter;
                self.observed_tick_ms = event_tick_ms;
            }
        }
    }

    fn snapshot(&self, now_tick_ms: u64) -> Option<NetEaseElogSnapshot> {
        let song_id = self.song_id?;
        if !self.ready {
            return None;
        }
        Some(NetEaseElogSnapshot {
            song_id,
            title: self.title.clone(),
            artist: self.artist.clone(),
            duration_ms: self.duration_ms,
            position_ms: self.position_at(now_tick_ms),
            is_playing: self.is_playing,
            sampled_at: Instant::now(),
        })
    }
}

fn parse_song_id(v: &serde_json::Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        .filter(|&id| id > 0)
}

fn extract_track_meta(val: &serde_json::Value) -> Option<(u64, String, String, i64)> {
    let t = val.get("track").unwrap_or(val);
    let id = parse_song_id(t.get("id").or_else(|| t.get("songId"))?)?;
    let title = t
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let artist = t
        .get("artists")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| a.get("name").and_then(|n| n.as_str()))
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();
    let duration_ms = t
        .get("duration")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .filter(|&d| (0..86_400_000).contains(&d))
        .unwrap_or(0);
    Some((id, title, artist, duration_ms))
}

#[derive(Default)]
pub struct NetEaseElogReader {
    pid: u32,
    offset: u64,
    prefix: Vec<u8>,
    carry: Vec<u8>,
    skip_line: bool,
    state: ElogPlaybackState,
}

impl NetEaseElogReader {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Polls `%LOCALAPPDATA%\NetEase\CloudMusic\cloudmusic.elog` incrementally.
    pub fn poll(&mut self) -> Option<NetEaseElogSnapshot> {
        let pid = find_netease_main_pid()?;
        let path = resolve_elog_path()?;
        self.read_from_path(&path, pid, get_tick_ms())
    }

    fn read_from_path(&mut self, path: &Path, pid: u32, now_tick_ms: u64) -> Option<NetEaseElogSnapshot> {
        if self.pid != pid {
            *self = Self {
                pid,
                ..Self::default()
            };
        }
        let mut file = match File::open(path) {
            Ok(f) => f,
            Err(_) => {
                *self = Self {
                    pid,
                    ..Self::default()
                };
                return None;
            }
        };
        let size = file.metadata().ok()?.len();
        if size == 0 {
            *self = Self {
                pid,
                ..Self::default()
            };
            return None;
        }

        let pref_len = 64usize.min(size as usize);
        let mut prefix = vec![0u8; pref_len];
        file.read_exact(&mut prefix).ok()?;
        if size < self.offset || (!self.prefix.is_empty() && !prefix.starts_with(&self.prefix)) {
            *self = Self {
                pid,
                ..Self::default()
            };
        }
        self.prefix = prefix;

        if size > self.offset {
            let replay = self.offset == 0;
            let start = self.offset.max(size.saturating_sub(MAX_REPLAY_BYTES));
            if start > self.offset {
                self.carry.clear();
                self.skip_line = true;
            }
            file.seek(SeekFrom::Start(start)).ok()?;
            let mut buf = vec![0u8; (size - start) as usize];
            file.read_exact(&mut buf).ok()?;
            self.offset = size;
            self.ingest_bytes(&buf, now_tick_ms, replay);
        }

        self.state.snapshot(now_tick_ms)
    }

    fn ingest_bytes(&mut self, bytes: &[u8], now_tick_ms: u64, replay: bool) {
        for byte in bytes.iter().copied().map(decode_elog_byte) {
            if byte == b'\n' {
                if !self.skip_line {
                    if let Ok(line) = std::str::from_utf8(&self.carry) {
                        self.state.ingest_line(line, self.pid, now_tick_ms, replay);
                    }
                }
                self.carry.clear();
                self.skip_line = false;
            } else if !self.skip_line {
                if self.carry.len() < MAX_LINE_BYTES {
                    self.carry.push(byte);
                } else {
                    self.carry.clear();
                    self.skip_line = true;
                }
            }
        }
    }
}

fn resolve_elog_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let p = PathBuf::from(&local)
        .join("NetEase")
        .join("CloudMusic")
        .join("cloudmusic.elog");
    if p.exists() {
        return Some(p);
    }
    let p2 = PathBuf::from(local)
        .join("Netease")
        .join("CloudMusic")
        .join("cloudmusic.elog");
    p2.exists().then_some(p2)
}

fn find_netease_main_pid() -> Option<u32> {
    let cls = to_wide("OrpheusBrowserHost");
    unsafe {
        let hwnd = FindWindowW(cls.as_ptr(), ptr::null());
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (pid != 0).then_some(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_elog(s: &str) -> Vec<u8> {
        let mut inv = [0u8; 256];
        for b in 0u8..=255 {
            inv[decode_elog_byte(b) as usize] = b;
        }
        s.bytes().map(|b| inv[b as usize]).collect()
    }

    fn elog_line(pid: u32, counter: u64, body: &str) -> String {
        format!("[{pid}:100:1231/161212:{counter}:INFO:app.cpp(1231)] [2026-12-31 16:12:12] 【playing】,{body}\n")
    }

    #[test]
    fn elog_tracks_load_pause_seek_and_resume_accurately() {
        let mut reader = NetEaseElogReader {
            pid: 52084,
            ..Default::default()
        };
        let meta = format!(
            "\"checkPlayPrivilege\",{}",
            serde_json::json!({
                "id": "1311604274",
                "name": "给孩子的一首歌",
                "artists": [{"name": "歌手A"}],
                "duration": 420001
            })
        );
        let raw = encode_elog(&format!(
            "{}{}{}",
            elog_line(52084, 100_000, &meta),
            elog_line(
                52084,
                101_000,
                "\"native播放资源load完成，开始播放\",{\"songId\":\"1311604274\"}"
            ),
            elog_line(52084, 102_000, "\"native播放state\",1,\"1311604274_x\"")
        ));
        reader.ingest_bytes(&raw, 105_000, true);
        let snap1 = reader.state.snapshot(105_000).unwrap();
        assert_eq!(snap1.song_id, 1311604274);
        assert_eq!(snap1.title, "给孩子的一首歌");
        assert!(snap1.is_playing);
        assert_eq!(snap1.position_ms, 4000);

        // User drags seek bar to 32.552s
        let seek_raw = encode_elog(&elog_line(52084, 106_000, "\"setPlayingPosition\",32.552"));
        reader.ingest_bytes(&seek_raw, 106_000, false);
        let snap2 = reader.state.snapshot(108_000).unwrap();
        assert_eq!(snap2.position_ms, 34_552);

        // Pause -> position freezes cleanly
        let pause_raw = encode_elog(&elog_line(52084, 109_000, "\"native播放state\",2"));
        reader.ingest_bytes(&pause_raw, 109_000, false);
        let snap3 = reader.state.snapshot(120_000).unwrap();
        assert!(!snap3.is_playing);
        assert_eq!(snap3.position_ms, 35_552);
    }
}
