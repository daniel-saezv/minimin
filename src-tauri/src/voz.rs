//! «Coma escucha»: pulsas el micrófono del Hilo, hablas y Coma lo entiende
//! sin red. El audio se graba en memoria solo mientras escucha, se pasa a
//! texto con whisper.cpp (modelo «small», ~190 MB, que se descarga la
//! primera vez que usas la voz) y se borra. Lo dicho va al Hilo como si lo
//! hubieras escrito: «recuérdame…», «¿dónde está…?» o una pregunta.
//!
//! Y al revés: «Leer en voz alta» en una respuesta usa las voces que ya
//! trae Windows (también sin red).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::coma::{pet_state, Coma};
use crate::hilo::HILO;
use crate::model::{self, ModelSpec};

/// Whisper small multilingüe, cuantizado (~190 MB, MIT). Entiende bien el
/// español y en CPU tarda un par de segundos por frase.
pub const EAR: ModelSpec = ModelSpec {
    id: "voz",
    short: "oído",
    file: "ggml-small-q5_1.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
    sha256: None,
};

const MAX_SECONDS: f32 = 30.0;
/// Silencio tras hablar que da la frase por terminada.
const END_SILENCE: f32 = 1.2;
/// Si en este rato no dices nada, deja de escuchar.
const NOTHING_SAID: f32 = 6.0;

#[derive(Clone, Serialize)]
pub struct VoiceEvent {
    /// "escuchando", "pensando", "listo", "error"
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

fn emit(app: &AppHandle, state: &'static str, text: Option<String>) {
    let _ = app.emit_to(HILO, "hilo://voz", VoiceEvent { state, text });
}

fn whisper_exe(app: &AppHandle) -> Option<PathBuf> {
    let p = app.path().resource_dir().ok()?.join("whisper").join(if cfg!(windows) { "whisper-cli.exe" } else { "whisper-cli" });
    p.exists().then_some(p)
}

/// Se puede hablar con Coma en este equipo (hay whisper y micrófono).
pub fn available(app: &AppHandle) -> bool {
    cfg!(windows) && whisper_exe(app).is_some()
}

static DOWNLOADING: AtomicBool = AtomicBool::new(false);
static PROGRESS: AtomicU8 = AtomicU8::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static LISTENING: AtomicBool = AtomicBool::new(false);

fn ear_ready(app: &AppHandle) -> bool {
    model::is_ready(&app.state::<Coma>().model_dir, &EAR)
}

fn download_ear(app: &AppHandle) {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let dir = app.state::<Coma>().model_dir.clone();
        let r = model::download(&dir, &EAR, None, |p| PROGRESS.store(p.percent(), Ordering::Relaxed)).await;
        DOWNLOADING.store(false, Ordering::SeqCst);
        match r {
            Ok(_) => crate::cards::note(&app, "pregunta", "Ya puedo oírte: toca el micrófono del Hilo y háblame.".into(), None),
            Err(e) => eprintln!("descarga del oído: {e}"),
        }
    });
}

/// Empieza a escuchar. Termina sola al callarte, o con `voice_stop`.
#[tauri::command]
pub async fn voice_start(app: AppHandle) -> Result<(), String> {
    if !available(&app) {
        return Err("En este equipo todavía no puedo oír.".into());
    }
    if !ear_ready(&app) {
        download_ear(&app);
        return Err(format!(
            "Estoy aprendiendo a oír ({}%, unos 190 MB). Te aviso en «Lo que hice hoy» cuando pueda.",
            PROGRESS.load(Ordering::Relaxed)
        ));
    }
    if LISTENING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    STOP.store(false, Ordering::SeqCst);
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(record());
    });
    emit(&app, "escuchando", None);
    pet_state(&app, "awake");
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = rx.await.unwrap_or_else(|_| Err("el micrófono se cerró".into()));
        LISTENING.store(false, Ordering::SeqCst);
        match result {
            Ok(samples) if samples.is_empty() => {
                pet_state(&app2, "idle");
                emit(&app2, "error", Some("No te he oído. ¿Lo intentas otra vez?".into()));
            }
            Ok(samples) => {
                emit(&app2, "pensando", None);
                pet_state(&app2, "thinking");
                let app3 = app2.clone();
                let text = tauri::async_runtime::spawn_blocking(move || transcribe(&app3, &samples)).await.unwrap_or_else(|e| Err(e.to_string()));
                pet_state(&app2, "idle");
                match text {
                    Ok(t) if !t.is_empty() => emit(&app2, "listo", Some(t)),
                    Ok(_) => emit(&app2, "error", Some("No te he entendido. ¿Lo repites?".into())),
                    Err(e) => emit(&app2, "error", Some(format!("No he podido entenderte: {e}"))),
                }
            }
            Err(e) => {
                pet_state(&app2, "idle");
                emit(&app2, "error", Some(format!("No puedo usar el micrófono: {e}")));
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn voice_stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// Mientras escucha: nivel de voz por tramos de 100 ms para saber cuándo
/// empiezas y cuándo has terminado. Devuelve audio mono a 16 kHz.
#[cfg(windows)]
fn record() -> Result<Vec<f32>, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::Arc;

    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("no hay micrófono")?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let config = supported.config();
    let buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let err = |e| eprintln!("micrófono: {e}");
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            let b = buf.clone();
            device.build_input_stream(config, move |d: &[f32], _: &_| push_mono(&b, d.iter().copied(), channels), err, None)
        }
        cpal::SampleFormat::I16 => {
            let b = buf.clone();
            device.build_input_stream(config, move |d: &[i16], _: &_| push_mono(&b, d.iter().map(|s| *s as f32 / 32768.0), channels), err, None)
        }
        cpal::SampleFormat::I32 => {
            let b = buf.clone();
            device.build_input_stream(config, move |d: &[i32], _: &_| push_mono(&b, d.iter().map(|s| *s as f32 / 2_147_483_648.0), channels), err, None)
        }
        f => return Err(format!("formato de audio no soportado ({f:?})")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;

    let step = (rate / 10) as usize;
    let mut vad = Vad::default();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let (len, rms) = {
            let b = buf.lock().unwrap();
            let tail = &b[b.len().saturating_sub(step)..];
            (b.len(), (tail.iter().map(|x| x * x).sum::<f32>() / tail.len().max(1) as f32).sqrt())
        };
        let secs = len as f32 / rate as f32;
        if STOP.load(Ordering::SeqCst) || vad.done(rms, secs) || secs >= MAX_SECONDS {
            break;
        }
    }
    drop(stream);
    if !vad.spoke {
        return Ok(Vec::new());
    }
    let audio = buf.lock().unwrap().clone();
    Ok(resample(&audio, rate, 16_000))
}

#[cfg(not(windows))]
fn record() -> Result<Vec<f32>, String> {
    Err("solo en Windows por ahora".into())
}

#[cfg(windows)]
fn push_mono(buf: &std::sync::Arc<Mutex<Vec<f32>>>, data: impl Iterator<Item = f32>, channels: usize) {
    let mut b = buf.lock().unwrap();
    let mut acc = 0.0;
    for (i, s) in data.enumerate() {
        acc += s;
        if (i + 1) % channels.max(1) == 0 {
            b.push(acc / channels.max(1) as f32);
            acc = 0.0;
        }
    }
}

/// Detector de voz por energía, con el ruido de fondo medido al empezar.
#[derive(Default)]
pub struct Vad {
    floor: Option<f32>,
    first: Vec<f32>,
    pub spoke: bool,
    last_voice: f32,
}

impl Vad {
    /// `true` cuando ya está: hablaste y llevas un rato callado, o no dices nada.
    pub fn done(&mut self, rms: f32, secs: f32) -> bool {
        if self.floor.is_none() {
            self.first.push(rms);
            if self.first.len() >= 3 {
                let mut f = self.first.clone();
                f.sort_by(f32::total_cmp);
                self.floor = Some(f[f.len() / 2]);
            }
            return false;
        }
        let threshold = (self.floor.unwrap() * 3.0).max(0.012);
        if rms > threshold {
            self.spoke = true;
            self.last_voice = secs;
        }
        if self.spoke { secs - self.last_voice >= END_SILENCE } else { secs >= NOTHING_SAID }
    }
}

/// Cambio de frecuencia lineal (suficiente para voz).
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n = (input.len() as f64 / ratio) as usize;
    (0..n)
        .map(|i| {
            let x = i as f64 * ratio;
            let j = x as usize;
            let t = (x - j as f64) as f32;
            let a = input[j];
            let b = *input.get(j + 1).unwrap_or(&a);
            a + (b - a) * t
        })
        .collect()
}

/// WAV PCM de 16 bits, mono.
pub fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// Pasa el audio a texto con whisper-cli. El WAV temporal se borra.
fn transcribe(app: &AppHandle, samples: &[f32]) -> Result<String, String> {
    let exe = whisper_exe(app).ok_or("falta whisper")?;
    let model = model::model_path(&app.state::<Coma>().model_dir, &EAR);
    run_whisper(&exe, &model, samples)
}

pub fn run_whisper(exe: &std::path::Path, model: &std::path::Path, samples: &[f32]) -> Result<String, String> {
    let file = std::env::temp_dir().join(format!("coma-voz-{}.wav", std::process::id()));
    std::fs::write(&file, wav(samples, 16_000)).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map(|n| n.get().clamp(2, 8)).unwrap_or(4);
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("-m").arg(model).arg("-f").arg(&file).args(["-l", "es", "-nt", "-np", "-t", &threads.to_string()]);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output();
    let _ = std::fs::remove_file(&file);
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("error").to_string());
    }
    Ok(clean(&String::from_utf8_lossy(&out.stdout)))
}

/// Quita las marcas que whisper pone a los silencios y sonidos.
pub fn clean(raw: &str) -> String {
    let joined = raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    let mut depth = 0;
    for c in joined.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// Leer en voz alta

#[cfg(windows)]
static PLAYER: Mutex<Option<windows::Media::Playback::MediaPlayer>> = Mutex::new(None);

/// Lee un texto con una voz española de Windows (o la que haya).
#[cfg(windows)]
pub fn speak(text: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::MediaPlayer;
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    let e = |e: windows::core::Error| e.message().to_string();
    let synth = SpeechSynthesizer::new().map_err(e)?;
    if let Ok(voices) = SpeechSynthesizer::AllVoices() {
        let es = voices.into_iter().find(|v| v.Language().map(|l| l.to_string_lossy().starts_with("es")).unwrap_or(false));
        if let Some(v) = es {
            let _ = synth.SetVoice(&v);
        }
    }
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text)).map_err(e)?.join().map_err(e)?;
    let source = MediaSource::CreateFromStream(&stream, &stream.ContentType().map_err(e)?).map_err(e)?;
    let player = MediaPlayer::new().map_err(e)?;
    player.SetSource(&source).map_err(e)?;
    player.Play().map_err(e)?;
    // Se guarda para que siga sonando (y para poder callarla).
    if let Some(old) = PLAYER.lock().unwrap().replace(player) {
        let _ = old.Pause();
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn speak(_text: &str) -> Result<(), String> {
    Err("Todavía no sé leer en voz alta en este sistema.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_end_of_a_sentence() {
        let mut v = Vad::default();
        let mut t = 0.0;
        let mut step = |rms: f32, v: &mut Vad| {
            t += 0.1;
            v.done(rms, t)
        };
        for _ in 0..5 {
            assert!(!step(0.002, &mut v));
        }
        for _ in 0..10 {
            assert!(!step(0.1, &mut v));
        }
        assert!(v.spoke);
        let mut ended = false;
        for _ in 0..13 {
            ended = step(0.002, &mut v);
        }
        assert!(ended);
    }

    #[test]
    fn gives_up_if_nothing_is_said() {
        let mut v = Vad::default();
        let ended = (1..=61).any(|i| v.done(0.003, i as f32 * 0.1));
        assert!(ended && !v.spoke);
    }

    #[test]
    fn resamples_and_writes_wav() {
        let a: Vec<f32> = (0..48_000).map(|i| (i as f32 / 10.0).sin() * 0.5).collect();
        let b = resample(&a, 48_000, 16_000);
        assert_eq!(b.len(), 16_000);
        let w = wav(&b, 16_000);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(w.len(), 44 + 32_000);
    }

    #[test]
    fn cleans_whisper_marks() {
        assert_eq!(clean(" Recuérdame llamar a mamá mañana. [Música]\n"), "Recuérdame llamar a mamá mañana.");
        assert_eq!(clean("(risas) Hola"), "Hola");
    }

    /// whisper de verdad con una frase dicha por la voz de Windows. Lo
    /// ejecuta la CI (necesita MINIMIN_WHISPER_DIR y el modelo).
    #[test]
    #[ignore]
    fn understands_a_spoken_sentence() {
        let exe = PathBuf::from(std::env::var("MINIMIN_WHISPER_DIR").expect("MINIMIN_WHISPER_DIR")).join("whisper-cli.exe");
        let model = model::model_path(std::path::Path::new(&std::env::var("MINIMIN_MODEL_DIR").unwrap()), &EAR);
        let (audio, spanish) = spoken("Recuérdame llamar al taller el martes a las diez.");
        let t0 = std::time::Instant::now();
        let text = run_whisper(&exe, &model, &audio).expect("whisper");
        println!("VOZ: «{text}» en {:.1}s ({:.1}s de audio, voz española: {spanish})", t0.elapsed().as_secs_f32(), audio.len() as f32 / 16_000.0);
        let f = crate::text::fold(&text);
        // Sin voz española en el runner, la inglesa lo pronuncia mal: basta con que oiga algo.
        assert!(!f.is_empty());
        if spanish {
            assert!(f.contains("taller") && f.contains("martes"));
        }
    }

    /// Sintetiza una frase con Windows y la devuelve a 16 kHz mono.
    #[cfg(windows)]
    fn spoken(text: &str) -> (Vec<f32>, bool) {
        use windows::core::HSTRING;
        use windows::Media::SpeechSynthesis::SpeechSynthesizer;
        use windows::Storage::Streams::DataReader;
        let synth = SpeechSynthesizer::new().unwrap();
        let voices = SpeechSynthesizer::AllVoices().unwrap();
        let names: Vec<String> = voices.clone().into_iter().map(|v| format!("{} ({})", v.DisplayName().unwrap().to_string_lossy(), v.Language().unwrap().to_string_lossy())).collect();
        println!("voces de Windows: {names:?}");
        let es = voices.into_iter().find(|v| v.Language().map(|l| l.to_string_lossy().starts_with("es")).unwrap_or(false));
        if let Some(v) = &es {
            synth.SetVoice(v).unwrap();
        }
        let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text)).unwrap().join().unwrap();
        let size = stream.Size().unwrap() as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).unwrap()).unwrap();
        reader.LoadAsync(size).unwrap().join().unwrap();
        let mut bytes = vec![0u8; size as usize];
        reader.ReadBytes(&mut bytes).unwrap();
        // WAV de Windows: cabecera estándar; se buscan «fmt » y «data».
        let find = |tag: &[u8]| bytes.windows(4).position(|w| w == tag).unwrap();
        let fmt = find(b"fmt ");
        let channels = u16::from_le_bytes([bytes[fmt + 10], bytes[fmt + 11]]) as usize;
        let rate = u32::from_le_bytes(bytes[fmt + 12..fmt + 16].try_into().unwrap());
        let data = find(b"data") + 8;
        let pcm: Vec<f32> = bytes[data..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
        let mono: Vec<f32> = pcm.chunks(channels.max(1)).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
        (resample(&mono, rate, 16_000), es.is_some())
    }

    #[cfg(not(windows))]
    fn spoken(_text: &str) -> (Vec<f32>, bool) {
        unimplemented!("solo en Windows")
    }
}
