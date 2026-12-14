//! Direct owner for pinned `src/lua/lua_audio.cpp`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::luau::vm::{self, HostCtx, HostError};
use crate::luau::{
    AnyUserData, Error, Lua, MultiValue, Result, Table, Value, with_lent_lua_result,
};
use nux_runtime::{AudioEngine, AudioSound, AudioSource, RuntimeAudioAssetOwners};

use super::userdata_tags::{
    self, HostFn, borrow_tagged, check_tagged_userdata, get_arg, install_methods_and_meta_tag,
    push_cached_method,
};

struct AudioTagsInstalled;

const AUDIO_SOURCE_METHODS_KEY: &str = "nuxie.audio_source.methods";
const AUDIO_SOUND_METHODS_KEY: &str = "nuxie.audio_sound.methods";

fn ensure_audio_tags(vm: &mut vm::Vm) -> std::result::Result<(), vm::Error> {
    if vm.app_data::<AudioTagsInstalled>().is_some() {
        return Ok(());
    }
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_SOURCE,
        AUDIO_SOURCE_METHODS_KEY,
        &[
            ("toBlob", audio_source_to_blob as HostFn),
            ("stream", audio_source_stream),
        ],
        &[
            ("__index", audio_source_index as HostFn),
            ("__namecall", audio_source_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedAudioSource>(
        userdata_tags::AUDIO_SOURCE,
        &[
            ("sampleRate", |source| f64::from(source.0.sample_rate())),
            ("channels", |source| f64::from(source.0.channels())),
        ],
    )?;
    install_methods_and_meta_tag(
        vm,
        userdata_tags::AUDIO_SOUND,
        AUDIO_SOUND_METHODS_KEY,
        &[
            ("play", audio_sound_play as HostFn),
            ("pause", audio_sound_pause),
            ("resume", audio_sound_resume),
            ("stop", audio_sound_stop),
            ("seek", audio_sound_seek),
            ("seekFrame", audio_sound_seek_frame),
            ("completed", audio_sound_completed),
            ("time", audio_sound_time),
            ("timeFrame", audio_sound_time_frame),
        ],
        &[
            ("__index", audio_sound_index as HostFn),
            ("__newindex", audio_sound_newindex),
            ("__namecall", audio_sound_namecall),
        ],
    )?;
    vm.register_direct_fields::<ScriptedAudioSound>(
        userdata_tags::AUDIO_SOUND,
        &[("volume", |sound| f64::from(sound.0.volume()))],
    )?;
    vm.set_app_data(AudioTagsInstalled);
    Ok(())
}

fn create_audio_source(lua: &Lua, source: Arc<AudioSource>) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_audio_tags(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedAudioSource(source), userdata_tags::AUDIO_SOURCE)
}

fn create_audio_sound(lua: &Lua, sound: AudioSound) -> Result<AnyUserData> {
    lua.with_vm(|vm| ensure_audio_tags(vm).map_err(Error::from))?;
    lua.create_tagged_userdata(ScriptedAudioSound(sound), userdata_tags::AUDIO_SOUND)
}

struct ScriptedAudioSource(Arc<AudioSource>);

fn check_audio_source(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedAudioSource>>, HostError> {
    check_tagged_userdata::<ScriptedAudioSource>(ctx, 1, userdata_tags::AUDIO_SOURCE, "AudioSource")
}

fn audio_source_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_source(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"sampleRate".len())? else {
        return push_cached_method(ctx, AUDIO_SOURCE_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"duration" => {
            let v = borrow_tagged(&cell, "AudioSource")?.0.duration();
            ctx.push(f64::from(v))?;
            Ok(1)
        }
        b"sampleRate" => {
            let v = borrow_tagged(&cell, "AudioSource")?.0.sample_rate();
            ctx.push(f64::from(v))?;
            Ok(1)
        }
        b"channels" => {
            let v = borrow_tagged(&cell, "AudioSource")?.0.channels();
            ctx.push(f64::from(v))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_SOURCE_METHODS_KEY, key),
    }
}

fn audio_source_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"toBlob" => audio_source_to_blob(ctx),
        b"stream" => audio_source_stream(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioSource",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn audio_source_to_blob(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_source(ctx)?;
    let rate = get_arg::<u32>(ctx, 2)?;
    let channels = get_arg::<u32>(ctx, 3)?;
    let source = Arc::clone(&borrow_tagged(&cell, "AudioSource")?.0);
    let promise = with_lent_lua_result(ctx, |lua| {
        Ok(
            super::lua_audio_samples::to_blob(lua, &source, rate, channels)?
                .raw()
                .clone(),
        )
    })?;
    ctx.push(promise)?;
    Ok(1)
}

fn audio_source_stream(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_source(ctx)?;
    let rate = get_arg::<u32>(ctx, 2)?;
    let channels = get_arg::<u32>(ctx, 3)?;
    let chunk = get_arg::<u32>(ctx, 4)?;
    let capacity = get_arg::<u32>(ctx, 5)?;
    let source = Arc::clone(&borrow_tagged(&cell, "AudioSource")?.0);
    let promise = with_lent_lua_result(ctx, |lua| {
        Ok(
            super::lua_audio_samples::stream(lua, &source, rate, channels, chunk, capacity)?
                .raw()
                .clone(),
        )
    })?;
    ctx.push(promise)?;
    Ok(1)
}

struct ScriptedAudioSound(AudioSound);

fn check_audio_sound(
    ctx: &mut HostCtx<'_>,
) -> std::result::Result<Rc<RefCell<ScriptedAudioSound>>, HostError> {
    check_tagged_userdata::<ScriptedAudioSound>(ctx, 1, userdata_tags::AUDIO_SOUND, "AudioSound")
}

fn audio_sound_index(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let key = ctx.value(2)?;
    let Some(key_bytes) = userdata_tags::short_key_bytes(ctx, &key, b"volume".len())? else {
        return push_cached_method(ctx, AUDIO_SOUND_METHODS_KEY, key);
    };
    match key_bytes.as_slice() {
        b"volume" => {
            let v = borrow_tagged(&cell, "AudioSound")?.0.volume();
            ctx.push(f64::from(v))?;
            Ok(1)
        }
        _ => push_cached_method(ctx, AUDIO_SOUND_METHODS_KEY, key),
    }
}

fn audio_sound_newindex(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let key_bytes = get_arg::<Vec<u8>>(ctx, 2)?;
    match key_bytes.as_slice() {
        b"volume" => {
            let value = get_arg::<f32>(ctx, 3)?;
            borrow_tagged(&cell, "AudioSound")?.0.set_volume(value);
            Ok(0)
        }
        _ => Err(HostError::new(format!(
            "cannot assign to property '{}' of AudioSound",
            String::from_utf8_lossy(&key_bytes)
        ))),
    }
}

fn audio_sound_namecall(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let method = ctx
        .namecall_method()
        .ok_or_else(|| HostError::new("missing method name"))?;
    match method.as_slice() {
        b"play" => audio_sound_play(ctx),
        b"pause" => audio_sound_pause(ctx),
        b"resume" => audio_sound_resume(ctx),
        b"stop" => audio_sound_stop(ctx),
        b"seek" => audio_sound_seek(ctx),
        b"seekFrame" => audio_sound_seek_frame(ctx),
        b"completed" => audio_sound_completed(ctx),
        b"time" => audio_sound_time(ctx),
        b"timeFrame" => audio_sound_time_frame(ctx),
        _ => Err(HostError::new(format!(
            "attempt to call missing method '{}' of AudioSound",
            String::from_utf8_lossy(&method)
        ))),
    }
}

fn audio_sound_play(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    borrow_tagged(&cell, "AudioSound")?.0.play();
    Ok(0)
}

fn audio_sound_pause(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    borrow_tagged(&cell, "AudioSound")?.0.pause();
    Ok(0)
}

fn audio_sound_resume(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    borrow_tagged(&cell, "AudioSound")?.0.resume();
    Ok(0)
}

fn audio_sound_stop(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let fade_frames = get_arg::<Option<f64>>(ctx, 2)?;
    borrow_tagged(&cell, "AudioSound")?
        .0
        .stop(number_to_frame(fade_frames.unwrap_or(0.0)));
    Ok(0)
}

fn audio_sound_seek(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let seconds = get_arg::<f32>(ctx, 2)?;
    let ok = borrow_tagged(&cell, "AudioSound")?.0.seek_seconds(seconds);
    ctx.push(ok)?;
    Ok(1)
}

fn audio_sound_seek_frame(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let frame = get_arg::<f64>(ctx, 2)?;
    let ok = borrow_tagged(&cell, "AudioSound")?
        .0
        .seek(number_to_frame(frame));
    ctx.push(ok)?;
    Ok(1)
}

fn audio_sound_completed(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let completed = borrow_tagged(&cell, "AudioSound")?.0.completed();
    ctx.push(completed)?;
    Ok(1)
}

fn audio_sound_time(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let seconds = borrow_tagged(&cell, "AudioSound")?.0.time_in_seconds();
    ctx.push(f64::from(seconds))?;
    Ok(1)
}

fn audio_sound_time_frame(ctx: &mut HostCtx<'_>) -> std::result::Result<usize, HostError> {
    let cell = check_audio_sound(ctx)?;
    let frames = borrow_tagged(&cell, "AudioSound")?.0.time_in_frames();
    ctx.push(frames as f64)?;
    Ok(1)
}

#[derive(Clone, Default)]
pub(super) struct ScriptedAudioAssets {
    direct: Rc<RefCell<BTreeMap<String, Vec<Arc<AudioSource>>>>>,
    file_assets: Rc<RefCell<BTreeMap<String, Vec<u32>>>>,
    owners: Rc<RefCell<Option<Arc<RuntimeAudioAssetOwners>>>>,
}

impl ScriptedAudioAssets {
    pub(super) fn install(lua: &Lua) -> Self {
        let assets = Self::default();
        lua.set_app_data(assets.clone());
        assets
    }

    pub(super) fn register(&self, name: &str, source: Arc<AudioSource>) {
        if let Ok(mut direct) = self.direct.try_borrow_mut() {
            direct.entry(name.to_owned()).or_default().push(source);
        }
    }

    pub(super) fn set_file_owners(&self, owners: Arc<RuntimeAudioAssetOwners>) {
        if let Ok(mut slot) = self.owners.try_borrow_mut() {
            *slot = Some(owners);
        }
    }

    pub(super) fn register_file_asset(&self, name: &str, global_id: u32) {
        if let Ok(mut assets) = self.file_assets.try_borrow_mut() {
            assets.entry(name.to_owned()).or_default().push(global_id);
        }
    }

    pub(super) fn lookup(lua: &Lua, name: &str) -> Result<Value> {
        let source = lua.app_data_ref::<Self>().and_then(|assets| {
            let from_file = assets.owners.try_borrow().ok().and_then(|owners| {
                owners.as_ref().and_then(|owners| {
                    assets
                        .file_assets
                        .try_borrow()
                        .ok()
                        .and_then(|file_assets| {
                            file_assets.get(name).and_then(|matches| {
                                matches.iter().find_map(|global_id| owners.get(*global_id))
                            })
                        })
                })
            });
            from_file.or_else(|| {
                assets
                    .direct
                    .try_borrow()
                    .ok()
                    .and_then(|direct| direct.get(name).and_then(|v| v.first()).cloned())
            })
        });
        match source {
            Some(source) => create_audio_source(lua, source).map(Value::UserData),
            None => Ok(Value::Nil),
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn browser_clock() -> Result<(u64, u32)> {
    let clock = super::luau_audio_web::request(serde_json::json!({"op":"processor.clock"}))
        .map_err(crate::luau::Error::runtime)?;
    let frame = clock
        .get("frame")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| crate::luau::Error::runtime("invalid browser audio frame"))?
        .parse::<u64>()
        .map_err(crate::luau::Error::runtime)?;
    let rate = clock
        .get("sampleRate")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value != 0)
        .ok_or_else(|| crate::luau::Error::runtime("invalid browser audio sample rate"))?;
    Ok((frame, rate))
}

pub(super) fn install_audio_global(lua: &Lua) -> Result<()> {
    let audio = lua.create_table();
    audio.set(
        "time",
        lua.create_function(|_, ()| {
            if let Some((frame, rate)) = super::luau_audio_processor_engine::offline_clock() {
                return Ok((frame as f64 / rate as f64) as f32);
            }
            #[cfg(target_arch = "wasm32")]
            {
                let (frame, rate) = browser_clock()?;
                Ok((frame as f64 / rate as f64) as f32)
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                Ok(AudioEngine::runtime_engine().time_in_seconds())
            }
        })?,
    )?;
    audio.set(
        "timeFrame",
        lua.create_function(|_, ()| {
            if let Some((frame, _)) = super::luau_audio_processor_engine::offline_clock() {
                return Ok(frame as f64);
            }
            #[cfg(target_arch = "wasm32")]
            {
                Ok(browser_clock()?.0 as f64)
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                Ok(AudioEngine::runtime_engine().time_in_frames() as f64)
            }
        })?,
    )?;
    audio.set(
        "sampleRate",
        lua.create_function(|_, ()| {
            if let Some((_, rate)) = super::luau_audio_processor_engine::offline_clock() {
                return Ok(rate);
            }
            #[cfg(target_arch = "wasm32")]
            {
                Ok(browser_clock()?.1)
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                Ok(AudioEngine::runtime_engine().sample_rate())
            }
        })?,
    )?;
    install_play_method(lua, &audio, "play", false, true, false)?;
    install_play_method(lua, &audio, "playAtTime", false, false, true)?;
    install_play_method(lua, &audio, "playInTime", false, true, true)?;
    install_play_method(lua, &audio, "playAtFrame", true, false, true)?;
    install_play_method(lua, &audio, "playInFrame", true, true, true)?;
    super::lua_audio_processors::install(lua, &audio)?;
    lua.globals().set("Audio", audio)
}

fn install_play_method(
    lua: &Lua,
    audio: &Table,
    name: &str,
    frames: bool,
    relative: bool,
    has_time: bool,
) -> Result<()> {
    let function = lua.create_function(move |lua, arguments: crate::luau::MultiValue| {
        let Some(Value::UserData(source)) = arguments.front() else {
            return Ok(MultiValue::from_vec(vec![Value::Nil]));
        };
        let Ok(source) = source.borrow::<ScriptedAudioSource>() else {
            return Ok(MultiValue::from_vec(vec![Value::Nil]));
        };
        let source = Arc::clone(&source.0);
        let time = if has_time {
            arguments
                .get(1)
                .and_then(Value::as_number)
                .unwrap_or_default()
        } else {
            0.0
        };
        play_source(lua, source, time, frames, relative)
    })?;
    audio.set(name, function)
}

fn play_source(
    lua: &Lua,
    source: Arc<AudioSource>,
    time: f64,
    frames: bool,
    relative: bool,
) -> Result<MultiValue> {
    let engine = AudioEngine::runtime_engine();
    let sound = if frames {
        let mut start = number_to_frame(time);
        if relative {
            start = start.saturating_add(engine.time_in_frames());
        }
        engine.play(source, start, 0, 0, None)
    } else {
        let mut start = time as f32;
        if relative {
            start += engine.time_in_seconds();
        }
        engine.play_seconds(source, start, 0, 0, None)
    };
    match sound {
        Some(sound) => create_audio_sound(lua, sound)
            .map(|sound| MultiValue::from_vec(vec![Value::UserData(sound)])),
        None => Ok(MultiValue::new()),
    }
}

fn number_to_frame(value: f64) -> u64 {
    if value.is_nan() || value <= 0.0 {
        0
    } else if value >= u64::MAX as f64 {
        u64::MAX
    } else {
        value as u64
    }
}

#[cfg(all(test, feature = "compiler"))]
pub(super) static AUDIO_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::*;

    #[test]
    fn audio_source_sound_and_static_queries_match_the_pinned_lua_surface() {
        let _guard = AUDIO_TEST_LOCK.lock().expect("audio test lock");
        let lua = Lua::new();
        let assets = ScriptedAudioAssets::install(&lua);
        install_audio_global(&lua).expect("Audio global");
        let engine = AudioEngine::make_and_store(1, 4).expect("runtime engine");
        assets.register(
            "tone",
            Arc::new(AudioSource::from_buffered(vec![0.25, 0.5, 0.75, 1.0], 1, 4).expect("source")),
        );
        lua.globals()
            .set(
                "source",
                match ScriptedAudioAssets::lookup(&lua, "tone").expect("lookup") {
                    Value::UserData(source) => source,
                    _ => panic!("audio source userdata"),
                },
            )
            .expect("source global");

        let (duration, sample_rate, volume, seek, frame): (f32, u32, f32, bool, f64) = lua
            .load(
                "local sound = Audio.play(source)\n\
                 sound.volume = 0.1\n\
                 return source.duration, Audio.sampleRate(), sound.volume, sound:seekFrame(2), sound:timeFrame()",
            )
            .eval()
            .expect("audio script");
        assert_eq!(duration, 1.0);
        assert_eq!(sample_rate, 4);
        assert_eq!(volume, 0.1);
        assert!(seek);
        assert_eq!(frame, 0.0);
        assert_eq!(engine.playing_sound_count(), 1);
    }
}
