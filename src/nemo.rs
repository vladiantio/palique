//! Minimal FFI bindings for the NeMo-Speech.cpp streaming ASR C ABI.
//!
//! The runtime is installed in user space by `install.sh` and loaded with
//! `dlopen` so builds without it still compile and Whisper keeps working.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::sync::Arc;

use libloading::Library;

use crate::config;

const OK: i32 = 0;

#[repr(C)]
struct BackendConfig {
    size: usize,
    gpu: i32,
}

#[repr(C)]
struct ModelConfig {
    size: usize,
    path: *const c_char,
    name: *const c_char,
}

#[repr(C)]
struct StreamingConfig {
    size: usize,
    chunk_size: f32,
    ctc_left_padding: f32,
    ctc_right_padding: f32,
    rnnt_right_context: i32,
}

#[repr(C)]
struct EndpointingConfig {
    size: usize,
    enable: u8,
    vad_based: u8,
    stop_history_eou_ms: i32,
}

#[repr(C)]
struct RecognizerConfig {
    size: usize,
    backend: *const BackendConfig,
    model: *const ModelConfig,
    streaming: *const StreamingConfig,
    decoder: *const c_void,
    vad: *const c_void,
    endpointing: *const EndpointingConfig,
    postproc: *const c_void,
    diar: *const c_void,
    batching: *const c_void,
    salm: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SpeechContext {
    size: usize,
    phrases: *const *const c_char,
    phrase_count: usize,
    boost: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RecognitionOptions {
    size: usize,
    request_id: *const c_char,
    language_code: *const c_char,
    interim_results: u8,
    enable_word_time_offsets: u8,
    enable_automatic_punctuation: u8,
    verbatim_transcripts: u8,
    profanity_filter: u8,
    stop_history_eou_ms: i32,
    speech_contexts: *const SpeechContext,
    speech_context_count: usize,
    max_alternatives: i32,
    enable_speaker_diarization: u8,
    max_speaker_count: i32,
}

type CreateFn = unsafe extern "C" fn(*const RecognizerConfig, *mut *mut c_void) -> i32;
type DestroyFn = unsafe extern "C" fn(*mut c_void);
type OptionsDefaultFn = unsafe extern "C" fn() -> RecognitionOptions;
type StreamingRecognizeFn =
    unsafe extern "C" fn(*mut c_void, *const RecognitionOptions, *mut *mut c_void) -> i32;
type StreamPushFn = unsafe extern "C" fn(*mut c_void, *const f32, usize, i32) -> i32;
type StreamFinishFn = unsafe extern "C" fn(*mut c_void) -> i32;
type StreamNextFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> i32;
type StreamCloseFn = unsafe extern "C" fn(*mut c_void);
type ResultIsFinalFn = unsafe extern "C" fn(*const c_void) -> u8;
type ResultTranscriptFn = unsafe extern "C" fn(*const c_void, usize) -> *const c_char;
type ResultDestroyFn = unsafe extern "C" fn(*mut c_void);
type LastErrorFn = unsafe extern "C" fn() -> *const c_char;
type VersionFn = unsafe extern "C" fn() -> *const c_char;

struct NemoApi {
    _lib: Library,
    create: CreateFn,
    destroy: DestroyFn,
    options_default: OptionsDefaultFn,
    streaming_recognize: StreamingRecognizeFn,
    stream_push: StreamPushFn,
    stream_finish: StreamFinishFn,
    stream_next: StreamNextFn,
    stream_close: StreamCloseFn,
    result_is_final: ResultIsFinalFn,
    result_transcript: ResultTranscriptFn,
    result_destroy: ResultDestroyFn,
    last_error: LastErrorFn,
    version: String,
}

impl NemoApi {
    fn load() -> Result<Self, String> {
        let dir = config::nemo_sdk_dir();
        let candidates = [
            dir.join("lib/libnemo_speech_asr_c.so"),
            dir.join("lib/libnemo_speech_asr_c.so.2"),
        ];
        let path = candidates
            .iter()
            .find(|p| p.is_file())
            .cloned()
            .ok_or_else(|| {
                format!(
                    "NeMo-Speech.cpp runtime not found in {}; run `./install.sh` to install it (the streaming backend needs it)",
                    dir.display()
                )
            })?;
        // SAFETY: loading a shared library executes its initializers; the path
        // is a trusted runtime installed in the user's XDG data directory.
        let lib = unsafe { Library::new(&path) }
            .map_err(|e| format!("could not load {}: {e}", path.display()))?;
        unsafe fn sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
            // SAFETY: the caller names a symbol with the C ABI type expected.
            let symbol = unsafe { lib.get::<T>(name) }
                .map_err(|e| format!("missing symbol in NeMo-Speech.cpp runtime: {e}"))?;
            Ok(*symbol)
        }
        // SAFETY: the signatures mirror include/nemo_speech/asr.h (ABI v1/v2).
        let create = unsafe { sym::<CreateFn>(&lib, b"nemo_speech_asr_create\0")? };
        let destroy = unsafe { sym::<DestroyFn>(&lib, b"nemo_speech_asr_destroy\0")? };
        let options_default = unsafe {
            sym::<OptionsDefaultFn>(&lib, b"nemo_speech_asr_recognition_options_default\0")?
        };
        let streaming_recognize =
            unsafe { sym::<StreamingRecognizeFn>(&lib, b"nemo_speech_asr_streaming_recognize\0")? };
        let stream_push =
            unsafe { sym::<StreamPushFn>(&lib, b"nemo_speech_asr_stream_push_f32\0")? };
        let stream_finish =
            unsafe { sym::<StreamFinishFn>(&lib, b"nemo_speech_asr_stream_finish\0")? };
        let stream_next = unsafe { sym::<StreamNextFn>(&lib, b"nemo_speech_asr_stream_next\0")? };
        let stream_close =
            unsafe { sym::<StreamCloseFn>(&lib, b"nemo_speech_asr_stream_close\0")? };
        let result_is_final =
            unsafe { sym::<ResultIsFinalFn>(&lib, b"nemo_speech_asr_result_is_final\0")? };
        let result_transcript =
            unsafe { sym::<ResultTranscriptFn>(&lib, b"nemo_speech_asr_result_transcript\0")? };
        let result_destroy =
            unsafe { sym::<ResultDestroyFn>(&lib, b"nemo_speech_asr_result_destroy\0")? };
        let last_error = unsafe { sym::<LastErrorFn>(&lib, b"nemo_speech_asr_last_error\0")? };
        let version_fn = unsafe { sym::<VersionFn>(&lib, b"nemo_speech_asr_version\0")? };
        let version = unsafe {
            let ptr = version_fn();
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        Ok(Self {
            _lib: lib,
            create,
            destroy,
            options_default,
            streaming_recognize,
            stream_push,
            stream_finish,
            stream_next,
            stream_close,
            result_is_final,
            result_transcript,
            result_destroy,
            last_error,
            version,
        })
    }

    fn last_error(&self) -> String {
        // SAFETY: returns a thread-local C string owned by the runtime.
        let ptr = unsafe { (self.last_error)() };
        if ptr.is_null() {
            "unknown error".to_string()
        } else {
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
    }
}

pub struct NemoRecognizer {
    api: Arc<NemoApi>,
    ptr: *mut c_void,
}

impl NemoRecognizer {
    /// Loads a streaming GGUF model. `gpu >= 0` selects a CUDA device; `-1` uses CPU.
    pub fn load(path: &Path, gpu: i32, chunk_ms: u32, endpoint_ms: u32) -> Result<Self, String> {
        let right_context = chunk_to_right_context(chunk_ms)
            .ok_or_else(|| format!("unsupported streaming.chunk_ms: {chunk_ms}"))?;
        let api = Arc::new(NemoApi::load()?);
        let path_str = path
            .to_str()
            .ok_or("the model path is not UTF-8")?
            .to_string();
        let path_c = CString::new(path_str).map_err(|_| "invalid model path")?;

        let backend = BackendConfig {
            size: std::mem::size_of::<BackendConfig>(),
            gpu,
        };
        let model = ModelConfig {
            size: std::mem::size_of::<ModelConfig>(),
            path: path_c.as_ptr(),
            name: std::ptr::null(),
        };
        let streaming = StreamingConfig {
            size: std::mem::size_of::<StreamingConfig>(),
            chunk_size: 0.16,
            ctc_left_padding: 1.92,
            ctc_right_padding: 1.92,
            rnnt_right_context: right_context,
        };
        let endpointing = EndpointingConfig {
            size: std::mem::size_of::<EndpointingConfig>(),
            enable: 1,
            vad_based: 0,
            stop_history_eou_ms: endpoint_ms as i32,
        };
        let cfg = RecognizerConfig {
            size: std::mem::size_of::<RecognizerConfig>(),
            backend: &backend,
            model: &model,
            streaming: &streaming,
            decoder: std::ptr::null(),
            vad: std::ptr::null(),
            endpointing: &endpointing,
            postproc: std::ptr::null(),
            diar: std::ptr::null(),
            batching: std::ptr::null(),
            salm: std::ptr::null(),
        };
        let mut ptr: *mut c_void = std::ptr::null_mut();
        // SAFETY: config structs outlive the call and follow the C ABI layout.
        let status = unsafe { (api.create)(&cfg, &mut ptr) };
        if status != OK || ptr.is_null() {
            let where_ = if gpu >= 0 { "GPU" } else { "CPU" };
            return Err(format!(
                "NeMo-Speech could not load the model on {where_}: {}",
                api.last_error()
            ));
        }
        Ok(Self { api, ptr })
    }

    pub fn version(&self) -> &str {
        &self.api.version
    }

    pub fn create_stream(
        &self,
        language: Option<&str>,
        endpoint_ms: u32,
    ) -> Result<NemoStream, String> {
        let lang_c = match language {
            Some(lang) => Some(CString::new(lang).map_err(|_| "invalid language code")?),
            None => None,
        };
        // SAFETY: plain C ABI function returning a POD options struct by value.
        let mut opts = unsafe { (self.api.options_default)() };
        opts.interim_results = 1;
        opts.language_code = lang_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        opts.stop_history_eou_ms = endpoint_ms as i32;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        // SAFETY: `opts` matches the C struct layout and lives for the call.
        let status = unsafe { (self.api.streaming_recognize)(self.ptr, &opts, &mut ptr) };
        if status != OK || ptr.is_null() {
            return Err(format!(
                "NeMo-Speech could not start streaming: {}",
                self.api.last_error()
            ));
        }
        Ok(NemoStream {
            api: Arc::clone(&self.api),
            ptr,
            finished: false,
        })
    }
}

impl Drop for NemoRecognizer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: pointer came from nemo_speech_asr_create and is destroyed once.
            unsafe { (self.api.destroy)(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

pub struct NemoStream {
    api: Arc<NemoApi>,
    ptr: *mut c_void,
    finished: bool,
}

impl NemoStream {
    pub fn push(&mut self, samples: &[f32]) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        // SAFETY: `ptr` is a live stream and the slice is valid for the call.
        let status =
            unsafe { (self.api.stream_push)(self.ptr, samples.as_ptr(), samples.len(), 16_000) };
        if status != OK {
            return Err(format!(
                "NeMo-Speech stream push failed: {}",
                self.api.last_error()
            ));
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        // SAFETY: `ptr` is a live stream.
        let status = unsafe { (self.api.stream_finish)(self.ptr) };
        self.finished = true;
        if status != OK {
            return Err(format!(
                "NeMo-Speech stream finish failed: {}",
                self.api.last_error()
            ));
        }
        Ok(())
    }

    /// Pulls the next available result: `Some((is_final, text))` or `None`.
    pub fn next(&mut self) -> Result<Option<(bool, String)>, String> {
        let mut result: *mut c_void = std::ptr::null_mut();
        // SAFETY: `ptr` is a live stream; the returned result is owned by us.
        let status = unsafe { (self.api.stream_next)(self.ptr, &mut result) };
        if status != OK {
            return Err(format!(
                "NeMo-Speech stream next failed: {}",
                self.api.last_error()
            ));
        }
        if result.is_null() {
            return Ok(None);
        }
        // SAFETY: accessors borrow the result, which lives until destroy below.
        let is_final = unsafe { (self.api.result_is_final)(result) != 0 };
        let text = unsafe {
            let ptr = (self.api.result_transcript)(result, 0);
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };
        // SAFETY: result was created by the runtime and is destroyed exactly once.
        unsafe { (self.api.result_destroy)(result) };
        Ok(Some((is_final, text)))
    }
}

impl Drop for NemoStream {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: pointer came from streaming_recognize and is closed once.
            unsafe { (self.api.stream_close)(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

/// Maps the configured streaming latency to the RNNT right-context frames
/// (80 ms each): latency = (right_context + 1) * 80 ms.
pub fn chunk_to_right_context(chunk_ms: u32) -> Option<i32> {
    match chunk_ms {
        80 => Some(0),
        160 => Some(1),
        320 => Some(3),
        560 => Some(6),
        1120 => Some(13),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_struct_sizes_match_the_c_abi() {
        assert_eq!(std::mem::size_of::<BackendConfig>(), 16);
        assert_eq!(std::mem::size_of::<ModelConfig>(), 24);
        assert_eq!(std::mem::size_of::<StreamingConfig>(), 24);
        assert_eq!(
            std::mem::offset_of!(StreamingConfig, rnnt_right_context),
            20
        );
        assert_eq!(std::mem::size_of::<EndpointingConfig>(), 16);
        assert_eq!(
            std::mem::offset_of!(EndpointingConfig, stop_history_eou_ms),
            12
        );
        assert_eq!(std::mem::size_of::<RecognizerConfig>(), 88);
        assert_eq!(std::mem::size_of::<RecognitionOptions>(), 72);
        assert_eq!(std::mem::offset_of!(RecognitionOptions, language_code), 16);
        assert_eq!(
            std::mem::offset_of!(RecognitionOptions, interim_results),
            24
        );
        assert_eq!(
            std::mem::offset_of!(RecognitionOptions, stop_history_eou_ms),
            32
        );
    }

    #[test]
    fn maps_chunk_latency_to_right_context() {
        assert_eq!(chunk_to_right_context(80), Some(0));
        assert_eq!(chunk_to_right_context(160), Some(1));
        assert_eq!(chunk_to_right_context(320), Some(3));
        assert_eq!(chunk_to_right_context(560), Some(6));
        assert_eq!(chunk_to_right_context(1120), Some(13));
        assert_eq!(chunk_to_right_context(240), None);
    }
}
