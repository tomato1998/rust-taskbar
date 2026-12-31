use crate::audio_session;
use crate::config::{AppConfig, ModuleDisplayMode};
use crate::http_client::{http_get_utf8, url_encode};
use crate::model::{DisplayItem, InterruptEvent, ModuleId, ModuleSnapshot, StateHub, TextSpan};
use crate::netease_elog::{self, NetEaseElogReader};
use crate::smtc;
use crate::win_util::{find_process_window_title_any, get_tick_ms};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_ms: i64,
    pub text: String,
    pub translation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedLyrics {
    pub song_id: u64,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone)]
struct MediaState {
    song_id: Option<u64>,
    title: String,
    artist: String,
    is_playing: bool,
    position_ms: i64,
    has_exact_pos: bool,
    sampled_at: Instant,
    is_netease: bool,
}

pub fn spawn_lyrics_collector(
    cfg: Arc<RwLock<AppConfig>>,
    hub: Arc<StateHub>,
    cache_dir: PathBuf,
    stop: Arc<AtomicBool>,
    on_updated: Arc<dyn Fn() + Send + Sync>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let _ = fs::create_dir_all(&cache_dir);
        let mut last_track_key = String::new();
        let mut current_lines: Vec<LyricLine> = Vec::new();
        let mut last_emitted_text = String::new();
        let mut last_poll = Instant::now() - Duration::from_secs(10);
        let mut cached_media: Option<MediaState> = None;
        let mut local_play_pos_ms: i64 = 0;
        let mut last_loop_instant = Instant::now();
        let mut last_netease_sound_at: Option<Instant> = None;
        let mut elog_reader = NetEaseElogReader::default();
        let mut last_unthrottle_check = Instant::now() - Duration::from_secs(10);
        let mut delayed_unthrottle_at: Option<Instant> = None;

        while !stop.load(Ordering::Relaxed) {
            let loop_dt_ms = last_loop_instant.elapsed().as_millis() as i64;
            last_loop_instant = Instant::now();

            let (enabled, display_mode, notify_secs, show_trans, offset_ms, prefer_netease_only) = {
                let c = cfg.read().ok();
                c.map(|g| {
                    (
                        g.modules.lyrics.playback.enabled,
                        g.modules.lyrics.playback.display_mode,
                        g.modules.lyrics.playback.notify_secs,
                        g.modules.lyrics.show_translation,
                        g.modules.lyrics.lyric_offset_ms,
                        g.modules.lyrics.prefer_netease_only,
                    )
                })
                .unwrap_or((true, ModuleDisplayMode::AlwaysWhenActive, 10, true, 0, false))
            };

            if !enabled {
                std::thread::sleep(Duration::from_millis(800));
                continue;
            }

            // Poll NetEase native `cloudmusic.elog` (zero SMTC, exact seek/play/pause/songId)
            // every 250ms — incremental file size check takes <0.05ms when idle!
            if last_poll.elapsed() >= Duration::from_millis(250) {
                last_poll = Instant::now();
                cached_media = poll_media_state(
                    prefer_netease_only,
                    &mut elog_reader,
                    &mut last_netease_sound_at,
                );

                // Keep NetEase's Chromium renderer out of IDLE_PRIORITY_CLASS + Windows 11
                // Efficiency Mode (EcoQoS) so minimized playback auto-advances in <1s!
                let urgent_unthrottle = elog_reader.take_needs_unthrottle();
                let netease_active = cached_media.as_ref().is_some_and(|m| m.is_netease);
                if urgent_unthrottle {
                    let _ = netease_elog::unthrottle_netease_processes();
                    last_unthrottle_check = Instant::now();
                    // Chromium may apply SetProcessBackgrounded(true) ~200-500ms after OnSize(1)
                    delayed_unthrottle_at = Some(Instant::now() + Duration::from_millis(750));
                } else if delayed_unthrottle_at.is_some_and(|t| Instant::now() >= t) {
                    let _ = netease_elog::unthrottle_netease_processes();
                    last_unthrottle_check = Instant::now();
                    delayed_unthrottle_at = None;
                } else if last_unthrottle_check.elapsed() >= Duration::from_millis(2500)
                    && (netease_active || netease_elog::is_netease_minimized())
                {
                    let _ = netease_elog::unthrottle_netease_processes();
                    last_unthrottle_check = Instant::now();
                }
            }

            if let Some(ref media) = cached_media {
                if !media.is_playing {
                    if !last_emitted_text.is_empty() {
                        last_emitted_text.clear();
                        hub.update_snapshot(ModuleSnapshot::empty(ModuleId::Lyrics));
                        on_updated();
                    }
                    std::thread::sleep(Duration::from_millis(260));
                    continue;
                }

                let track_key = if let Some(id) = media.song_id {
                    format!("id:{id}")
                } else {
                    format!("{}||{}", media.title, media.artist)
                };
                let mut track_changed = false;
                if track_key != last_track_key {
                    last_track_key = track_key;
                    track_changed = true;
                    local_play_pos_ms = media.position_ms;
                    current_lines = resolve_lyrics_for_track(
                        media.song_id,
                        &media.title,
                        &media.artist,
                        &cache_dir,
                    );
                }

                // When Lyrics is configured as EventOnly ("歌曲播放作为通知事件"), emit a timed
                // notification on track change / playback start!
                if track_changed && display_mode == ModuleDisplayMode::EventOnly {
                    let song_label = if media.artist.is_empty() {
                        media.title.clone()
                    } else {
                        format!("{} - {}", media.title, media.artist)
                    };
                    hub.push_interrupt(InterruptEvent {
                        module: ModuleId::Lyrics,
                        badge: if media.is_netease {
                            "网易云".to_string()
                        } else {
                            "正在播放".to_string()
                        },
                        badge_color: ModuleId::Lyrics.default_badge_color(),
                        item: DisplayItem {
                            id: "lyric-event".to_string(),
                            spans: vec![TextSpan::primary(song_label)],
                            click_process: Some("cloudmusic".to_string()),
                            alert: false,
                        },
                        items: Vec::new(),
                        duration_secs: notify_secs,
                        priority_override: 0,
                        play_sound: false,
                    });
                    on_updated();
                }

                // Exact position from `cloudmusic.elog` (or non-NetEase SMTC) syncs seek immediately;
                // fallback local clock advances smoothly when only window title + WASAPI are available.
                let pos_ms = if media.has_exact_pos {
                    let elapsed = media.sampled_at.elapsed().as_millis() as i64;
                    local_play_pos_ms = media.position_ms + elapsed;
                    (local_play_pos_ms + offset_ms).max(0)
                } else {
                    local_play_pos_ms += loop_dt_ms.clamp(0, 1000);
                    (local_play_pos_ms + offset_ms).max(0)
                };

                let (display_line, trans_line) = if let Some(line) = find_active_lyric(&current_lines, pos_ms) {
                    (line.text.clone(), if show_trans { line.translation.clone() } else { None })
                } else {
                    let fallback = if media.artist.is_empty() {
                        media.title.clone()
                    } else {
                        format!("{} - {}", media.title, media.artist)
                    };
                    (fallback, None)
                };

                let sig = format!("{}|{}", display_line, trans_line.as_deref().unwrap_or(""));
                if sig != last_emitted_text {
                    last_emitted_text = sig;
                    let mut spans = vec![TextSpan::primary(display_line)];
                    if let Some(tr) = trans_line {
                        if !tr.trim().is_empty() {
                            spans.push(TextSpan::secondary(format!("  ·  {}", tr.trim())));
                        }
                    }
                    let snap = ModuleSnapshot {
                        module: ModuleId::Lyrics,
                        badge: if media.is_netease {
                            "网易云".to_string()
                        } else {
                            "歌词".to_string()
                        },
                        badge_color: ModuleId::Lyrics.default_badge_color(),
                        items: vec![DisplayItem {
                            id: "lyric".to_string(),
                            spans,
                            click_process: Some("cloudmusic".to_string()),
                            alert: false,
                        }],
                        has_active_work: true,
                        unread_count: 0,
                        updated_at_ms: get_tick_ms(),
                    };
                    hub.update_snapshot(snap);
                    on_updated();
                }

                std::thread::sleep(Duration::from_millis(160));
            } else {
                if !last_emitted_text.is_empty() {
                    last_emitted_text.clear();
                    hub.update_snapshot(ModuleSnapshot::empty(ModuleId::Lyrics));
                    on_updated();
                }
                std::thread::sleep(Duration::from_millis(600));
            }
        }
        smtc::release_thread_cache();
    })
}

fn poll_media_state(
    prefer_netease_only: bool,
    elog_reader: &mut NetEaseElogReader,
    last_netease_sound_at: &mut Option<Instant>,
) -> Option<MediaState> {
    // 1. STRICT ZERO-SMTC isolation for NetEase Cloud Music (`cloudmusic.exe`):
    //    - Primary: O(1) `FindWindowW("OrpheusBrowserHost")` + native incremental `cloudmusic.elog`
    //      decoding (exact `song_id`, instant play/pause, real-time seek sync, ZERO SMTC calls).
    //    - Fallback: passive kernel `GetWindowTextW` + WASAPI peak meter (still ZERO SMTC).
    if netease_elog::find_netease_window_and_pid().is_some() {
        smtc::release_thread_cache();
        if let Some(elog) = elog_reader.poll() {
            let (mut title, mut artist) = (elog.title, elog.artist);
            if title.is_empty() || artist.is_empty() {
                if let Some(raw_title) = find_process_window_title_any("cloudmusic") {
                    let (wt, wa) = split_song_artist(&raw_title);
                    if title.is_empty() {
                        title = wt;
                    }
                    if artist.is_empty() {
                        artist = wa;
                    }
                }
            }
            return Some(MediaState {
                song_id: Some(elog.song_id),
                title,
                artist,
                is_playing: elog.is_playing,
                position_ms: elog.position_ms,
                has_exact_pos: true,
                sampled_at: elog.sampled_at,
                is_netease: true,
            });
        }

        if let Some(raw_title) = find_process_window_title_any("cloudmusic") {
            let (title, artist) = split_song_artist(&raw_title);
            if !title.is_empty() {
                let is_playing = match audio_session::probe_process_audio("cloudmusic") {
                    Some((active, has_peak)) => {
                        if has_peak {
                            *last_netease_sound_at = Some(Instant::now());
                            true
                        } else if active {
                            last_netease_sound_at
                                .is_some_and(|t| t.elapsed() <= Duration::from_secs(4))
                        } else {
                            false
                        }
                    }
                    None => false,
                };
                return Some(MediaState {
                    song_id: None,
                    title,
                    artist,
                    is_playing,
                    position_ms: 0,
                    has_exact_pos: false,
                    sampled_at: Instant::now(),
                    is_netease: true,
                });
            }
        }
        // NetEase is open (paused or switching tracks): never fall through to SMTC!
        return None;
    }

    elog_reader.reset();

    if prefer_netease_only {
        return None;
    }

    // 2. Optional fallback for non-NetEase players ONLY when NetEase is not running.
    let sessions = smtc::poll_smtc_sessions(false);
    for s in sessions {
        let low = s.app_id.to_ascii_lowercase();
        let is_netease = low.contains("cloudmusic") || low.contains("netease");
        if is_netease {
            continue;
        }
        if s.is_playing && !s.title.is_empty() {
            return Some(MediaState {
                song_id: None,
                title: s.title,
                artist: s.artist,
                is_playing: true,
                position_ms: s.position_ms,
                has_exact_pos: s.position_ms > 0,
                sampled_at: Instant::now(),
                is_netease: false,
            });
        }
    }

    None
}

fn split_song_artist(title: &str) -> (String, String) {
    if let Some((song, artist)) = title.rsplit_once(" - ") {
        (song.trim().to_string(), artist.trim().to_string())
    } else {
        (title.trim().to_string(), String::new())
    }
}

fn resolve_lyrics_for_track(
    exact_song_id: Option<u64>,
    title: &str,
    artist: &str,
    cache_dir: &Path,
) -> Vec<LyricLine> {
    let song_id = exact_song_id
        .filter(|&id| id > 0)
        .or_else(|| lookup_netease_local_song_id(title, artist))
        .or_else(|| search_netease_song_id(title, artist));

    let Some(id) = song_id else {
        return Vec::new();
    };

    let cache_file = cache_dir.join(format!("{id}.json"));
    if let Ok(raw) = fs::read_to_string(&cache_file) {
        if let Ok(cached) = serde_json::from_str::<CachedLyrics>(&raw) {
            if !cached.lines.is_empty() {
                return cached.lines;
            }
        }
    }

    let lines = fetch_netease_lyrics(id);
    if !lines.is_empty() {
        let cached = CachedLyrics {
            song_id: id,
            lines: lines.clone(),
        };
        if let Ok(txt) = serde_json::to_string(&cached) {
            let _ = fs::write(&cache_file, txt);
        }
    }
    lines
}

/// Scans NetEase Cloud Music local `playingList` and `history` JSON files to map `(title, artist)`
/// to exact NetEase `track.id` offline with zero search latency.
fn lookup_netease_local_song_id(title: &str, artist: &str) -> Option<u64> {
    let local_app = std::env::var("LOCALAPPDATA").ok()?;
    let base = PathBuf::from(local_app)
        .join("Netease")
        .join("CloudMusic")
        .join("webdata")
        .join("file");

    let norm_title = title.trim().to_ascii_lowercase();
    let norm_artist = artist.trim().to_ascii_lowercase();

    for fname in ["playingList", "history"] {
        let p = base.join(fname);
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };

        let items = if let Some(arr) = val.get("list").and_then(|v| v.as_array()) {
            arr
        } else if let Some(arr) = val.as_array() {
            arr
        } else {
            continue;
        };

        let mut fallback_id = None;
        for entry in items {
            let track = entry.get("track").unwrap_or(entry);
            let name = track
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if name.is_empty() || name != norm_title {
                continue;
            }
            let id = track
                .get("id")
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
            let Some(id) = id else { continue };

            if norm_artist.is_empty() {
                return Some(id);
            }
            let artists_match = track
                .get("artists")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter().any(|a| {
                        a.get("name")
                            .and_then(|n| n.as_str())
                            .map(|s| {
                                let al = s.to_ascii_lowercase();
                                al.contains(&norm_artist) || norm_artist.contains(&al)
                            })
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
            if artists_match {
                return Some(id);
            }
            if fallback_id.is_none() {
                fallback_id = Some(id);
            }
        }
        if fallback_id.is_some() {
            return fallback_id;
        }
    }
    None
}

fn search_netease_song_id(title: &str, artist: &str) -> Option<u64> {
    let q = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} {artist}")
    };
    let url = format!(
        "https://music.163.com/api/search/get/web?s={}&type=1&limit=6",
        url_encode(&q)
    );
    let body = http_get_utf8(
        &url,
        &[
            ("Referer", "https://music.163.com/"),
            ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"),
        ],
        4500,
    )
    .ok()?;
    let val: serde_json::Value = serde_json::from_str(&body).ok()?;
    let songs = val.get("result")?.get("songs")?.as_array()?;
    let norm_t = title.trim().to_ascii_lowercase();
    let norm_a = artist.trim().to_ascii_lowercase();

    // Prefer exact title + artist match over blind first result
    for s in songs {
        let name = s
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let artist_ok = norm_a.is_empty()
            || s.get("artists")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter().any(|a| {
                        a.get("name")
                            .and_then(|n| n.as_str())
                            .map(|x| {
                                let xl = x.trim().to_ascii_lowercase();
                                xl.contains(&norm_a) || norm_a.contains(&xl)
                            })
                            .unwrap_or(false)
                    })
                })
                .unwrap_or(false);
        if name == norm_t && artist_ok {
            if let Some(id) = s.get("id").and_then(|v| v.as_u64()) {
                return Some(id);
            }
        }
    }
    songs.first()?.get("id")?.as_u64()
}

fn fetch_netease_lyrics(song_id: u64) -> Vec<LyricLine> {
    // `os=pc&lv=-1&kv=-1&tv=-1&yv=1` is required for newer/VIP tracks (without `os=pc&lv=-1`,
    // `/api/song/lyric` returns an empty `lrc.lyric` string for many modern songs!).
    let url = format!(
        "https://music.163.com/api/song/lyric?os=pc&id={song_id}&lv=-1&kv=-1&tv=-1&yv=1"
    );
    let Ok(body) = http_get_utf8(
        &url,
        &[
            ("Referer", "https://music.163.com/"),
            ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"),
        ],
        4500,
    ) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Vec::new();
    };
    let lrc = val
        .get("lrc")
        .and_then(|v| v.get("lyric"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let tlyric = val
        .get("tlyric")
        .and_then(|v| v.get("lyric"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let parsed = parse_lrc_with_translation(lrc, tlyric);
    if !parsed.is_empty() {
        return parsed;
    }
    // Fallback to YRC word-by-word lyrics when standard LRC is absent
    let yrc = val
        .get("yrc")
        .and_then(|v| v.get("lyric"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    parse_yrc_with_translation(yrc, tlyric)
}

/// Parses NetEase YRC word-timed lines: `[start_ms,dur_ms](w_start,w_dur,0)字...`
pub fn parse_yrc_with_translation(yrc_raw: &str, trans_raw: &str) -> Vec<LyricLine> {
    let mut base = Vec::new();
    for raw_line in yrc_raw.lines() {
        let line = raw_line.trim();
        if !line.starts_with('[') {
            continue;
        }
        let Some(close) = line.find(']') else {
            continue;
        };
        let header = &line[1..close];
        let Some((ms_s, _dur_s)) = header.split_once(',') else {
            continue;
        };
        let Ok(ms) = ms_s.trim().parse::<i64>() else {
            continue;
        };
        // Strip `(num,num,num)` word timing tokens to reconstruct clean line text
        let body = &line[close + 1..];
        let mut text = String::new();
        let mut rest = body;
        while let Some(open_p) = rest.find('(') {
            text.push_str(&rest[..open_p]);
            if let Some(close_p) = rest[open_p..].find(')') {
                rest = &rest[open_p + close_p + 1..];
            } else {
                rest = "";
                break;
            }
        }
        text.push_str(rest);
        let clean = text.trim().to_string();
        if !clean.is_empty() {
            base.push((ms, clean));
        }
    }
    base.sort_by_key(|(ms, _)| *ms);
    let trans = parse_lrc(trans_raw);
    base.into_iter()
        .map(|(ms, text)| {
            let matched_trans = trans
                .iter()
                .min_by_key(|(tms, _)| (tms - ms).abs())
                .filter(|(tms, _)| (tms - ms).abs() <= 450)
                .map(|(_, tt)| tt.clone());
            LyricLine {
                time_ms: ms,
                text,
                translation: matched_trans,
            }
        })
        .collect()
}

pub fn parse_lrc(raw: &str) -> Vec<(i64, String)> {
    let raw = raw.trim_start_matches('\u{feff}');
    // Respect embedded LRC `[offset:ms]` tag (positive = display earlier, matching Daozai)
    let file_offset_ms = raw
        .lines()
        .find_map(|l| {
            let tag = l.trim().strip_prefix('[')?.strip_suffix(']')?;
            let (k, v) = tag.split_once(':')?;
            if k.eq_ignore_ascii_case("offset") {
                v.trim().parse::<i64>().ok().filter(|ms| ms.abs() <= 60_000)
            } else {
                None
            }
        })
        .unwrap_or(0);

    let mut out = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..close];
            if let Some(ms) = parse_lrc_timestamp(tag) {
                stamps.push((ms - file_offset_ms).max(0));
                rest = &rest[close + 1..];
            } else {
                // Metadata tag like [ar:...], [ti:...], [offset:...], skip line
                stamps.clear();
                break;
            }
        }
        let text = rest.trim();
        if !stamps.is_empty() && !text.is_empty() {
            for ms in stamps {
                out.push((ms, text.to_string()));
            }
        }
    }
    out.sort_by_key(|(ms, _)| *ms);
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<i64> {
    let mut parts = tag.split(':');
    let mins: i64 = parts.next()?.trim().parse().ok()?;
    let sec_part = parts.next()?.trim();
    let extra_frac = parts.next().map(|s| s.trim());
    if parts.next().is_some() {
        return None;
    }
    let (secs, frac_str) = if let Some(ef) = extra_frac {
        (sec_part.parse::<i64>().ok()?, Some(ef))
    } else if let Some((s, f)) = sec_part.split_once('.').or_else(|| sec_part.split_once(',')) {
        (s.trim().parse::<i64>().ok()?, Some(f.trim()))
    } else {
        (sec_part.parse::<i64>().ok()?, None)
    };
    let frac_ms = match frac_str {
        None | Some("") => 0,
        Some(ft) => match ft.len() {
            1 => ft.parse::<i64>().ok()? * 100,
            2 => ft.parse::<i64>().ok()? * 10,
            _ => ft[..3].parse::<i64>().ok()?,
        },
    };
    Some(mins * 60_000 + secs * 1000 + frac_ms)
}

pub fn parse_lrc_with_translation(lrc_raw: &str, trans_raw: &str) -> Vec<LyricLine> {
    let base = parse_lrc(lrc_raw);
    let trans = parse_lrc(trans_raw);

    base.into_iter()
        .map(|(ms, text)| {
            let matched_trans = trans
                .iter()
                .min_by_key(|(tms, _)| (tms - ms).abs())
                .filter(|(tms, _)| (tms - ms).abs() <= 450)
                .map(|(_, tt)| tt.clone());
            LyricLine {
                time_ms: ms,
                text,
                translation: matched_trans,
            }
        })
        .collect()
}

pub fn find_active_lyric(lines: &[LyricLine], pos_ms: i64) -> Option<&LyricLine> {
    if lines.is_empty() {
        return None;
    }
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        lines.first()
    } else {
        lines.get(idx - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_timestamp_lrc_and_translation() {
        let lrc = "[ti:Test]\n[00:05.20]First line\n[00:10.500][01:02.15]Chorus line\n";
        let trans = "[00:05.25]第一句\n[00:10.50]副歌\n";
        let parsed = parse_lrc_with_translation(lrc, trans);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].time_ms, 5200);
        assert_eq!(parsed[0].translation.as_deref(), Some("第一句"));
        assert_eq!(parsed[1].time_ms, 10500);
        assert_eq!(parsed[1].text, "Chorus line");
        assert_eq!(parsed[2].time_ms, 62150);

        assert_eq!(find_active_lyric(&parsed, 12000).unwrap().text, "Chorus line");
        assert_eq!(find_active_lyric(&parsed, 6000).unwrap().text, "First line");
    }

    #[test]
    fn parses_yrc_word_timed_lyrics_fallback() {
        let yrc = "[3990,2100](3990,500,0)害(4490,600,0)羞(5090,400,0)的(5490,600,0)天\n[7470,1800](7470,450,0)涨红了脸\n";
        let parsed = parse_yrc_with_translation(yrc, "");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].time_ms, 3990);
        assert_eq!(parsed[0].text, "害羞的天");
        assert_eq!(parsed[1].time_ms, 7470);
        assert_eq!(parsed[1].text, "涨红了脸");
    }
}
