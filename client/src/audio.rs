//! 客户端音效系统，对应 C# `Client/MirSounds/SoundManager` + `SoundList`。
//!
//! - `SoundList.lst` 解析「编号 → 文件名」，缺失编号按原版规则回退计算文件名；
//! - 用 SDL3 `AudioSpecWAV` 解码 `.wav`，转码到设备格式后缓存（对应 `AudioClip`）；
//! - 一条回调式播放流常驻，回调里把当前活跃的 voice 混音后喂给设备，
//!   等价于 C# 每帧 `SoundManager.Update()` 的补料，但由 SDL 音频线程驱动，更稳；
//! - 支持一次性音效、循环音（同编号保留一个实例）、延迟播放、音量与超时回收。

use sdl3::audio::{
    AudioCallback, AudioFormat, AudioSpec, AudioSpecWAV, AudioStream, AudioStreamWithCallback,
};
use sdl3::AudioSubsystem;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 目标设备采样规格：44.1kHz / 单声道 / f32（原版音效多为 44.1kHz，立体声会取平均）。
const DEVICE_FREQ: i32 = 44100;
const DEVICE_CHANNELS: i32 = 1;

/// 一次性音效并发上限（对应 C# `MaxOneShots = 64`）。
const MAX_ONE_SHOTS: usize = 64;
/// 解码缓存回收间隔（对应 C# `CleanIntervalMs = 30s`）。
const CLEAN_INTERVAL: Duration = Duration::from_secs(30);
/// 缓存音效的存活时长（分钟），与 C# `Settings.SoundCleanMinutes` 默认值一致。
const CACHE_TTL: Duration = Duration::from_secs(5 * 60);

/// 一段解码后的音效：单声道 f32 采样（44.1kHz）。
#[derive(Clone)]
struct Clip {
    samples: Arc<Vec<f32>>,
    expire: Instant,
}

/// 一次播放实例，回调里按 cursor 逐帧取采样。
struct Voice {
    samples: Arc<Vec<f32>>,
    cursor: usize,
}

/// 混音器共享状态：主线程负责入队/回收，音频线程在回调里读取并推进 voice。
struct MixerState {
    clips: HashMap<i32, Clip>,
    one_shots: Vec<Voice>,
    loops: HashMap<i32, Voice>,
    delayed: Vec<(Instant, i32)>,
    volume: u8,
    last_clean: Instant,
}

impl MixerState {
    fn new() -> Self {
        Self {
            clips: HashMap::new(),
            one_shots: Vec::new(),
            loops: HashMap::new(),
            delayed: Vec::new(),
            volume: 100,
            last_clean: Instant::now(),
        }
    }
}

/// SDL 音频回调载荷：持有共享状态，每次被设备驱动时合成 requested 帧。
struct Mixer {
    state: Arc<Mutex<MixerState>>,
}

impl AudioCallback<f32> for Mixer {
    fn callback(&mut self, stream: &mut AudioStream, requested: i32) {
        let frames = requested.max(0) as usize;
        let mut out = vec![0.0f32; frames];
        let mut state = match self.state.lock() {
            Ok(s) => s,
            Err(_) => {
                let _ = stream.put_data_f32(&out);
                return;
            }
        };
        let gain = state.volume as f32 / 100.0;

        // 一次性音效：取采样推进 cursor，播完的标记后统一移除。
        let mut finished = Vec::new();
        for (i, voice) in state.one_shots.iter_mut().enumerate() {
            mix_voice(voice, &mut out, gain);
            if voice.cursor >= voice.samples.len() {
                finished.push(i);
            }
        }
        for i in finished.into_iter().rev() {
            state.one_shots.remove(i);
        }

        // 循环音：播到末尾自动回卷，直到 stop(index)。
        for voice in state.loops.values_mut() {
            if voice.cursor >= voice.samples.len() {
                voice.cursor = 0;
            }
            mix_voice(voice, &mut out, gain);
        }

        drop(state);
        let _ = stream.put_data_f32(&out);
    }
}

/// 把一个 voice 的采样累加进输出缓冲（超过 1 的做硬限幅，避免破音）。
fn mix_voice(voice: &mut Voice, out: &mut [f32], gain: f32) {
    for sample in out.iter_mut() {
        if voice.cursor >= voice.samples.len() {
            break;
        }
        *sample += voice.samples[voice.cursor] * gain;
        voice.cursor += 1;
    }
    for sample in out.iter_mut() {
        if *sample > 1.0 { *sample = 1.0; }
        else if *sample < -1.0 { *sample = -1.0; }
    }
}

/// 编号 → 文件名解析表（对应 C# `SoundList.Indexes`）。
pub struct SoundList {
    indexes: HashMap<i32, String>,
}

impl SoundList {
    pub fn load(sound_dir: &Path) -> Self {
        let mut indexes = HashMap::new();
        let path = sound_dir.join("SoundList.lst");
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.split(';').next().unwrap_or("").trim();
                if line.is_empty() { continue; }
                // 原版格式：`10001:  1.wav`，也可能用 Tab 分隔。
                let parts: Vec<&str> = line.split(|c| c == ':' || c == '\t')
                    .map(str::trim).filter(|s| !s.is_empty()).collect();
                if parts.len() < 2 { continue; }
                if let Ok(index) = parts[0].parse::<i32>() {
                    indexes.entry(index).or_insert_with(|| parts[parts.len() - 1].to_string());
                }
            }
        }
        Self { indexes }
    }

    /// 编号 → 文件名；未登记编号按原版规则回退：
    /// `>20000` 为 `M{grp}-{n}`，否则 `{index/10:000}-{index%10}`。
    fn file_name(&self, index: i32) -> String {
        if let Some(name) = self.indexes.get(&index) {
            return name.clone();
        }
        if index > 20000 {
            format!("M{}-{}", (index - 20000) / 10, index % 10)
        } else {
            format!("{:03}-{}", index / 10, index % 10)
        }
    }
}

/// 音效引擎：持有播放流（保活）与共享混音状态。
pub struct SoundEngine {
    sound_dir: PathBuf,
    list: SoundList,
    state: Arc<Mutex<MixerState>>,
    /// 保活字段：drop 时关闭 SDL 音频设备。
    _stream: AudioStreamWithCallback<Mixer>,
}

impl SoundEngine {
    /// 初始化音频设备与常驻播放流。失败（无音频设备/无驱动）时返回 None，游戏静音继续。
    pub fn new(sound_dir: PathBuf, audio: &AudioSubsystem) -> Option<Self> {
        let spec = AudioSpec {
            freq: Some(DEVICE_FREQ),
            channels: Some(DEVICE_CHANNELS),
            format: Some(AudioFormat::f32_sys()),
        };
        let shared = Arc::new(Mutex::new(MixerState::new()));
        let mixer = Mixer { state: Arc::clone(&shared) };
        let stream = audio.open_playback_stream(&spec, mixer).ok()?;
        stream.resume().ok()?;
        let list = SoundList::load(&sound_dir);
        Some(Self { sound_dir, list, state: shared, _stream: stream })
    }

    /// 播放一次性音效。
    pub fn play(&self, index: i32) {
        self.play_ex(index, false, 0);
    }

    /// 播放音效：`loop_sound` 循环播放（同编号只保留一个实例），
    /// `delay_ms > 0` 延迟播放（对应 C# `PlaySound(index, loop, delay)`）。
    pub fn play_ex(&self, index: i32, loop_sound: bool, delay_ms: u32) {
        if index == 0 { return; }
        let mut state = match self.state.lock() { Ok(s) => s, Err(_) => return };
        if delay_ms > 0 {
            state.delayed.push((Instant::now() + Duration::from_millis(delay_ms as u64), index));
            return;
        }
        let clip = self.ensure_clip(&mut state, index);
        let Some(samples) = clip else { return };
        if loop_sound {
            state.loops.insert(index, Voice { samples, cursor: 0 });
        } else {
            if state.one_shots.len() >= MAX_ONE_SHOTS {
                state.one_shots.remove(0);
            }
            state.one_shots.push(Voice { samples, cursor: 0 });
        }
    }

    /// 停止某个循环音（对应 C# `StopSound`）。
    #[allow(dead_code)]
    pub fn stop(&self, index: i32) {
        if let Ok(mut state) = self.state.lock() {
            state.loops.remove(&index);
        }
    }

    /// 设置音效音量 0..100（对应 C# `SoundManager.Vol`）。
    pub fn set_volume(&self, volume: u8) {
        if let Ok(mut state) = self.state.lock() {
            state.volume = volume.min(100);
        }
    }

    /// 每帧调用：处理延迟播放与过期缓存回收（对应 C# `SoundManager.Update`）。
    pub fn update(&self) {
        let now = Instant::now();
        let due: Vec<i32> = {
            let mut state = match self.state.lock() { Ok(s) => s, Err(_) => return };
            let mut due = Vec::new();
            state.delayed.retain(|(at, idx)| {
                if *at <= now { due.push(*idx); false } else { true }
            });
            due
        };
        for index in due {
            self.play(index);
        }
        // 缓存回收与延迟队列处理错开加锁，避免长时间占锁影响音频回调。
        if let Ok(mut state) = self.state.lock() {
            if now.duration_since(state.last_clean) >= CLEAN_INTERVAL {
                state.last_clean = now;
                state.clips.retain(|_, clip| now < clip.expire);
            }
        }
    }

    /// 取（必要时解码并缓存）音效采样。调用时调用方必须持有 state 锁。
    fn ensure_clip(&self, state: &mut MixerState, index: i32) -> Option<Arc<Vec<f32>>> {
        let now = Instant::now();
        if let Some(clip) = state.clips.get(&index) {
            if now < clip.expire {
                return Some(Arc::clone(&clip.samples));
            }
        }
        let name = self.list.file_name(index);
        let path = self.sound_dir.join(&name);
        let samples = decode_wav_mono_f32(&path)?;
        state.clips.insert(index, Clip {
            samples: Arc::clone(&samples),
            expire: now + CACHE_TTL,
        });
        Some(samples)
    }
}

/// 用 SDL3 解码 WAV，并转成 44.1kHz 单声道 f32 采样。
/// 立体声取左右平均；采样率不同用线性插值重采样。
fn decode_wav_mono_f32(path: &Path) -> Option<Arc<Vec<f32>>> {
    let wav = AudioSpecWAV::load_wav(path).ok()?;
    let src_rate = wav.freq;
    let src_channels = wav.channels as usize;
    let raw = wav.buffer();
    let format = wav.format;

    // 先把原始字节解成 f32 采样序列（保留声道交错）。
    let bytes_per_sample = match format {
        AudioFormat::U8 | AudioFormat::S8 => 1,
        AudioFormat::S16LE | AudioFormat::S16BE => 2,
        AudioFormat::S32LE | AudioFormat::S32BE | AudioFormat::F32LE | AudioFormat::F32BE => 4,
        _ => return None,
    };
    let sample_count = raw.len() / bytes_per_sample;
    let mut decoded = Vec::with_capacity(sample_count);
    for i in 0..sample_count {
        let s = &raw[i * bytes_per_sample..(i + 1) * bytes_per_sample];
        let v = match format {
            AudioFormat::U8 => (s[0] as f32 - 128.0) / 128.0,
            AudioFormat::S8 => s[0] as i8 as f32 / 128.0,
            AudioFormat::S16LE => {
                let v = i16::from_le_bytes([s[0], s[1]]);
                v as f32 / 32768.0
            }
            AudioFormat::S16BE => {
                let v = i16::from_be_bytes([s[0], s[1]]);
                v as f32 / 32768.0
            }
            AudioFormat::S32LE => {
                let v = i32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                v as f32 / 2147483648.0
            }
            AudioFormat::S32BE => {
                let v = i32::from_be_bytes([s[0], s[1], s[2], s[3]]);
                v as f32 / 2147483648.0
            }
            AudioFormat::F32LE => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            AudioFormat::F32BE => f32::from_be_bytes([s[0], s[1], s[2], s[3]]),
            _ => 0.0,
        };
        decoded.push(v);
    }

    // 声道归一：取平均到单声道。
    let mono: Vec<f32> = if src_channels <= 1 {
        decoded
    } else {
        decoded.chunks(src_channels)
            .map(|frame| frame.iter().sum::<f32>() / src_channels as f32)
            .collect()
    };

    // 采样率归一：线性插值到 44.1kHz。
    let samples = if src_rate == DEVICE_FREQ || mono.len() < 2 {
        mono
    } else {
        let ratio = src_rate as f64 / DEVICE_FREQ as f64;
        let out_len = (mono.len() as f64 / ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let left = pos.floor() as usize;
            let right = (left + 1).min(mono.len() - 1);
            let t = (pos - left as f64) as f32;
            out.push(mono[left] * (1.0 - t) + mono[right] * t);
        }
        out
    };
    Some(Arc::new(samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_list_parses_and_falls_back() {
        let dir = std::env::temp_dir().join("rustcrystal_sound_test");
        let _ = std::fs::create_dir_all(&dir);
        let lst = dir.join("SoundList.lst");
        std::fs::write(&lst, "; 注释\n10001:  1.wav\n10002:\t2.wav\n").unwrap();
        let list = SoundList::load(&dir);
        assert_eq!(list.file_name(10001), "1.wav");
        assert_eq!(list.file_name(10002), "2.wav");
        // 未登记编号按原版规则回退。
        assert_eq!(list.file_name(10156), "1015-6");
        assert_eq!(list.file_name(20134), "M13-4");
        let _ = std::fs::remove_file(&lst);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn real_wav_decodes_to_non_silent_samples() {
        let sound_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../Crystal/Build/ClientData/Sound");
        if !sound_dir.join("1.wav").exists() { return; }
        let samples = decode_wav_mono_f32(&sound_dir.join("1.wav"))
            .expect("脚步声 1.wav 应能解码");
        assert!(!samples.is_empty());
        assert!(samples.iter().any(|s| s.abs() > 0.01), "解码结果不应全为静音");
    }

    #[test]
    fn mix_voice_clamps_and_advances() {
        let samples = Arc::new(vec![0.5f32, -0.5, 0.25]);
        let mut voice = Voice { samples, cursor: 0 };
        let mut out = vec![0.0f32; 2];
        mix_voice(&mut voice, &mut out, 2.0); // gain 2 → 首个采样 1.0（限幅）
        assert!((out[0] - 1.0).abs() < 1e-6);
        assert_eq!(voice.cursor, 2);
    }
}
