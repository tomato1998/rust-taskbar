//! Native NetEase Cloud Music (`cloudmusic.exe`) playback reader via incremental
//! `cloudmusic.elog` decoding — inspired by `xiaotang-daozai`'s zero-SMTC approach.
//!
//! Reads `%LOCALAPPDATA%\NetEase\CloudMusic\cloudmusic.elog` read-only with ZERO
//! WinRT/SMTC calls and ZERO process injection. Also includes a silent, zero-flicker
//! minimized-renderer un-throttling guard that lifts NetEase's Chromium renderer out of
//! `IDLE_PRIORITY_CLASS` and Windows 11 EcoQoS (Efficiency Mode) so track auto-advance
//! works instantaneously even when NetEase is minimized to the taskbar.

use crate::win_util::{get_process_name, get_tick_ms, to_wide};
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    GetPriorityClass, OpenProcess, QueryFullProcessImageNameW, SetPriorityClass,
    BELOW_NORMAL_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowThreadProcessId, IsIconic,
};

const MAX_REPLAY_BYTES: u64 = 3 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 256 * 1024;
const TRACK_END_IDLE_GRACE_MS: u64 = 8_000;
const PROCESS_POWER_THROTTLING_INFO_CLASS: u32 = 4;
const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;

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
    track_ended_at_ms: Option<u64>,
    needs_unthrottle: bool,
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

        // Detect window minimize (`size_type:1`) so we can immediately lift Chromium's
        // backgrounded renderer out of IDLE_PRIORITY_CLASS / Windows 11 Efficiency Mode.
        if !replay && body.contains("OnSize ") && body.contains("size_type:1") {
            self.needs_unthrottle = true;
            return;
        }

        // Detect C++ DirectSound track completion (`audio_play_info.cpp: OnEnd:<songId>_..., error:0`)
        // which fires BEFORE the JS renderer receives `native播放结束---`.
        if let Some((_, end_rest)) = body.split_once("OnEnd:") {
            if end_rest.contains("error:0") {
                if !replay {
                    self.needs_unthrottle = true;
                }
                if self.is_playing {
                    self.base_pos_ms = self.position_at(event_tick_ms);
                    self.observed_tick_ms = event_tick_ms;
                    self.track_ended_at_ms = Some(event_tick_ms);
                    self.last_counter = counter;
                }
            }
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
                    self.track_ended_at_ms = None;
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
                    self.track_ended_at_ms = None;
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
                self.track_ended_at_ms = None;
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
                if status == 1 {
                    self.track_ended_at_ms = None;
                }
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
        let ended_idle = self
            .track_ended_at_ms
            .is_some_and(|t| now_tick_ms.saturating_sub(t) >= TRACK_END_IDLE_GRACE_MS);
        let effective_playing = self.is_playing && !ended_idle;
        let effective_pos = if let Some(ended_at) = self.track_ended_at_ms {
            self.position_at(ended_at)
        } else {
            self.position_at(now_tick_ms)
        };
        Some(NetEaseElogSnapshot {
            song_id,
            title: self.title.clone(),
            artist: self.artist.clone(),
            duration_ms: self.duration_ms,
            position_ms: effective_pos,
            is_playing: effective_playing,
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

    /// Returns `true` (and clears the flag) if a minimize or track-end event was just observed,
    /// signalling that NetEase's Chromium renderer should be un-throttled immediately.
    pub fn take_needs_unthrottle(&mut self) -> bool {
        std::mem::take(&mut self.state.needs_unthrottle)
    }

    /// Polls `%LOCALAPPDATA%\NetEase\CloudMusic\cloudmusic.elog` incrementally.
    pub fn poll(&mut self) -> Option<NetEaseElogSnapshot> {
        let (_, pid) = find_netease_window_and_pid()?;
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

/// Fast O(1) lookup for NetEase Cloud Music's main window (`OrpheusBrowserHost`, with tray `icon`
/// fallback) and owning PID — works whether visible, minimized to taskbar, or hidden in system tray.
pub fn find_netease_window_and_pid() -> Option<(HWND, u32)> {
    unsafe {
        let cls = to_wide("OrpheusBrowserHost");
        let hwnd = FindWindowW(cls.as_ptr(), ptr::null());
        if !hwnd.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 {
                return Some((hwnd, pid));
            }
        }
        let tray_cls = to_wide("icon");
        let tray_hwnd = FindWindowW(tray_cls.as_ptr(), ptr::null());
        if !tray_hwnd.is_null() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(tray_hwnd, &mut pid);
            if pid != 0
                && get_process_name(pid)
                    .is_some_and(|name| name.eq_ignore_ascii_case("cloudmusic"))
            {
                return Some((tray_hwnd, pid));
            }
        }
        None
    }
}

/// Returns `true` when NetEase's main window (`OrpheusBrowserHost`) is currently minimized.
pub fn is_netease_minimized() -> bool {
    find_netease_window_and_pid().is_some_and(|(hwnd, _)| unsafe { IsIconic(hwnd) != 0 })
}

#[repr(C)]
struct ProcessPowerThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

type GetProcessInformationFn =
    unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32) -> i32;
type SetProcessInformationFn =
    unsafe extern "system" fn(HANDLE, u32, *const c_void, u32) -> i32;

/// Lifts any `cloudmusic.exe` subprocess (especially Chromium's `--type=renderer`) out of
/// `IDLE_PRIORITY_CLASS` / `BELOW_NORMAL_PRIORITY_CLASS` and explicitly disables Windows 11
/// EcoQoS (Efficiency Mode) so NetEase 3.x never stalls for minutes on `OnEnd` when minimized.
///
/// Zero window manipulation, zero focus stealing, zero UI flicker, and idempotent when already
/// un-throttled. Returns the number of `cloudmusic.exe` processes updated.
pub fn unthrottle_netease_processes() -> usize {
    let mut pids = [0u32; 1024];
    let mut bytes_returned = 0u32;
    let ok = unsafe {
        K32EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * std::mem::size_of::<u32>()) as u32,
            &mut bytes_returned,
        )
    };
    if ok == 0 || bytes_returned == 0 {
        return 0;
    }

    let (get_proc_info, set_proc_info) = unsafe {
        let k32_name = to_wide("kernel32.dll");
        let k32 = GetModuleHandleW(k32_name.as_ptr());
        if k32.is_null() {
            (None, None)
        } else {
            let g = GetProcAddress(k32, c"GetProcessInformation".as_ptr() as *const u8)
                .map(|f| std::mem::transmute::<_, GetProcessInformationFn>(f));
            let s = GetProcAddress(k32, c"SetProcessInformation".as_ptr() as *const u8)
                .map(|f| std::mem::transmute::<_, SetProcessInformationFn>(f));
            (g, s)
        }
    };

    let count = (bytes_returned as usize / std::mem::size_of::<u32>()).min(pids.len());
    let mut updated = 0usize;
    let mut path_buf = [0u16; 512];

    for &pid in &pids[..count] {
        if pid == 0 {
            continue;
        }
        unsafe {
            let h = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION,
                0,
                pid,
            );
            if h.is_null() {
                continue;
            }

            let mut len = path_buf.len() as u32;
            let is_netease = QueryFullProcessImageNameW(h, 0, path_buf.as_mut_ptr(), &mut len) != 0
                && len > 0
                && {
                    let full = String::from_utf16_lossy(&path_buf[..len as usize]);
                    full.rsplit('\\')
                        .next()
                        .is_some_and(|exe| exe.eq_ignore_ascii_case("cloudmusic.exe"))
                };

            if is_netease {
                let mut touched = false;
                let prio = GetPriorityClass(h);
                if (prio == IDLE_PRIORITY_CLASS || prio == BELOW_NORMAL_PRIORITY_CLASS)
                    && SetPriorityClass(h, NORMAL_PRIORITY_CLASS) != 0
                {
                    touched = true;
                }

                if let Some(set_fn) = set_proc_info {
                    let mut need_eco_disable = true;
                    if let Some(get_fn) = get_proc_info {
                        let mut cur = ProcessPowerThrottlingState {
                            version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                            control_mask: 0,
                            state_mask: 0,
                        };
                        if get_fn(
                            h,
                            PROCESS_POWER_THROTTLING_INFO_CLASS,
                            &mut cur as *mut _ as *mut c_void,
                            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
                        ) != 0
                            && (cur.control_mask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) != 0
                            && (cur.state_mask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED) == 0
                        {
                            need_eco_disable = false;
                        }
                    }
                    if need_eco_disable {
                        let disable = ProcessPowerThrottlingState {
                            version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                            control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                            state_mask: 0,
                        };
                        if set_fn(
                            h,
                            PROCESS_POWER_THROTTLING_INFO_CLASS,
                            &disable as *const _ as *const c_void,
                            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
                        ) != 0
                        {
                            touched = true;
                        }
                    }
                }

                if touched {
                    updated += 1;
                }
            }

            CloseHandle(h);
        }
    }

    updated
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

    fn raw_elog_line(pid: u32, counter: u64, src: &str, msg: &str) -> String {
        format!("[{pid}:100:1231/161212:{counter}:INFO:{src}] {msg}\n")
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

    #[test]
    fn elog_detects_minimize_and_on_end_unthrottle_and_recovers_on_next_track() {
        let mut reader = NetEaseElogReader {
            pid: 41012,
            ..Default::default()
        };
        let start = encode_elog(&elog_line(
            41012,
            200_000,
            "\"native播放资源load完成，开始播放\",{\"songId\":\"2526628\"}",
        ));
        reader.ingest_bytes(&start, 200_000, false);
        assert!(!reader.take_needs_unthrottle());
        assert!(reader.state.snapshot(205_000).unwrap().is_playing);

        // Minimize window -> immediately flags un-throttle needed
        let min_line = encode_elog(&raw_elog_line(
            41012,
            206_000,
            "browser_host_placement.cpp(70)",
            "OnSize cx:237, cy:39, size_type:1",
        ));
        reader.ingest_bytes(&min_line, 206_000, false);
        assert!(reader.take_needs_unthrottle());
        assert!(!reader.take_needs_unthrottle());

        // Track finishes -> flags un-throttle, freezes position, hides only after 8s grace
        let end_line = encode_elog(&raw_elog_line(
            41012,
            210_000,
            "audio_play_info.cpp(97)",
            "OnEnd:2526628_Z4YPX2, error:0. err_code:0, acitve error:0",
        ));
        reader.ingest_bytes(&end_line, 210_000, false);
        assert!(reader.take_needs_unthrottle());
        let during_transition = reader.state.snapshot(212_000).unwrap();
        assert!(during_transition.is_playing);
        assert_eq!(during_transition.position_ms, 10_000);
        let after_grace = reader.state.snapshot(219_000).unwrap();
        assert!(!after_grace.is_playing);

        // Next track loads -> resumes playing cleanly from 0ms
        let next_line = encode_elog(&elog_line(
            41012,
            220_000,
            "\"native播放资源load完成，开始播放\",{\"songId\":\"3437729507\"}",
        ));
        reader.ingest_bytes(&next_line, 220_000, false);
        let next_snap = reader.state.snapshot(221_500).unwrap();
        assert_eq!(next_snap.song_id, 3437729507);
        assert!(next_snap.is_playing);
        assert_eq!(next_snap.position_ms, 1_500);
    }
}
