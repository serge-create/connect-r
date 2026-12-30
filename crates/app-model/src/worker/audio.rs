use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::warn;
use crate::events::AppEvent;

use super::EventSink;

enum AudioCmd {
    Play {
        message_id: String,
        path: PathBuf,
    },
    TogglePause,
    Stop,
}

pub(super) struct AudioController {
    cmd_tx: std::sync::mpsc::Sender<AudioCmd>,
    playing_id: Arc<Mutex<Option<String>>>,
}

impl AudioController {
    pub(super) fn new(sink: EventSink) -> Self {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<AudioCmd>();
        let playing_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let pid_c = playing_id.clone();
        let _ = std::thread::Builder::new()
            .name("slint-connect-audio".to_string())
            .spawn(move || audio_worker(cmd_rx, pid_c, sink));
        Self { cmd_tx, playing_id }
    }

    pub(super) fn current_playing(&self) -> Option<String> {
        self.playing_id.lock().ok().and_then(|g| g.clone())
    }

    pub(super) fn stop(&mut self) {
        let _ = self.cmd_tx.send(AudioCmd::Stop);
    }

    pub(super) fn toggle_file(&mut self, message_id: String, path: PathBuf) {
        if self.current_playing().as_deref() == Some(message_id.as_str()) {
            let _ = self.cmd_tx.send(AudioCmd::TogglePause);
            return;
        }
        let _ = self.cmd_tx.send(AudioCmd::Play { message_id, path });
    }
}

fn audio_worker(
    cmd_rx: std::sync::mpsc::Receiver<AudioCmd>,
    playing_id: Arc<Mutex<Option<String>>>,
    event_sink: EventSink,
) {
    let mut output: Option<(rodio::OutputStream, rodio::OutputStreamHandle)> = None;
    let mut sink: Option<rodio::Sink> = None;
    let mut active_id: Option<String> = None;

    let clear_active = |active_id: &mut Option<String>,
                        playing_id: &Arc<Mutex<Option<String>>>,
                        event_sink: &EventSink| {
        if let Some(old_id) = active_id.take() {
            if let Ok(mut g) = playing_id.lock() {
                if g.as_deref() == Some(old_id.as_str()) {
                    *g = None;
                }
            }
            event_sink(AppEvent::AudioStateChanged {
                message_id: old_id,
                playing: false,
                paused: false,
            });
        }
    };

    let emit_fallback = |message_id: String,
                         path: PathBuf,
                         err: String,
                         playing_id: &Arc<Mutex<Option<String>>>,
                         event_sink: &EventSink| {
        warn!(error = %err, path = %path.display(), "audio playback failed; falling back to system player");
        if let Ok(mut g) = playing_id.lock() {
            if g.as_deref() == Some(message_id.as_str()) {
                *g = None;
            }
        }
        event_sink(AppEvent::AudioStateChanged {
            message_id,
            playing: false,
            paused: false,
        });
        event_sink(AppEvent::InfoToast(
            "Формат не поддерживается встроенным плеером — открываю в системе".to_string(),
        ));
        event_sink(AppEvent::FileReadyToOpen(path));
    };

    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(120)) {
            Ok(AudioCmd::Play { message_id, path }) => {
                if let Some(old_sink) = sink.take() {
                    old_sink.stop();
                }
                clear_active(&mut active_id, &playing_id, &event_sink);

                let file = match std::fs::File::open(&path) {
                    Ok(f) => f,
                    Err(e) => {
                        emit_fallback(message_id, path, e.to_string(), &playing_id, &event_sink);
                        continue;
                    }
                };
                let source = match rodio::Decoder::new(std::io::BufReader::new(file)) {
                    Ok(s) => s,
                    Err(e) => {
                        emit_fallback(message_id, path, e.to_string(), &playing_id, &event_sink);
                        continue;
                    }
                };
                if output.is_none() {
                    match rodio::OutputStream::try_default() {
                        Ok(o) => output = Some(o),
                        Err(e) => {
                            emit_fallback(message_id, path, e.to_string(), &playing_id, &event_sink);
                            continue;
                        }
                    }
                }
                let Some((_, ref handle)) = output else {
                    emit_fallback(
                        message_id,
                        path,
                        "Аудиоустройство недоступно".to_string(),
                        &playing_id,
                        &event_sink,
                    );
                    continue;
                };
                match rodio::Sink::try_new(handle) {
                    Ok(new_sink) => {
                        new_sink.append(source);
                        new_sink.play();
                        sink = Some(new_sink);
                        active_id = Some(message_id.clone());
                        if let Ok(mut g) = playing_id.lock() {
                            *g = Some(message_id.clone());
                        }
                        event_sink(AppEvent::AudioStateChanged {
                            message_id,
                            playing: true,
                            paused: false,
                        });
                    }
                    Err(e) => {
                        emit_fallback(message_id, path, e.to_string(), &playing_id, &event_sink);
                    }
                }
            }
            Ok(AudioCmd::TogglePause) => {
                if let (Some(ref s), Some(ref mid)) = (&sink, &active_id) {
                    let now_paused = !s.is_paused();
                    if now_paused {
                        s.pause();
                    } else {
                        s.play();
                    }
                    event_sink(AppEvent::AudioStateChanged {
                        message_id: mid.clone(),
                        playing: !now_paused,
                        paused: now_paused,
                    });
                }
            }
            Ok(AudioCmd::Stop) => {
                if let Some(old_sink) = sink.take() {
                    old_sink.stop();
                }
                clear_active(&mut active_id, &playing_id, &event_sink);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(ref s) = sink {
                    if s.empty() {
                        sink = None;
                        clear_active(&mut active_id, &playing_id, &event_sink);
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(old_sink) = sink.take() {
                    old_sink.stop();
                }
                break;
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn audio_controller_falls_back_to_system_player_on_invalid_file() {
        let events: Arc<Mutex<Vec<AppEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_c = events.clone();
        let sink: EventSink = Arc::new(move |ev| {
            ev_c.lock().unwrap().push(ev);
        });
        let mut ctrl = AudioController::new(sink);
        let tmp = tempfile::tempdir().unwrap();
        let bad_audio = tmp.path().join("broken.ogg");
        std::fs::write(&bad_audio, b"not valid audio data").unwrap();

        ctrl.toggle_file("msg-audio-1".to_string(), bad_audio.clone());
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut saw_fallback = false;
        let mut saw_stopped = false;
        while Instant::now() < deadline {
            {
                let guard = events.lock().unwrap();
                saw_fallback = guard
                    .iter()
                    .any(|e| matches!(e, AppEvent::FileReadyToOpen(p) if p == &bad_audio));
                saw_stopped = guard.iter().any(|e| {
                    matches!(
                        e,
                        AppEvent::AudioStateChanged {
                            message_id,
                            playing: false,
                            paused: false
                        } if message_id == "msg-audio-1"
                    )
                });
            }
            if saw_fallback && saw_stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_fallback, "expected FileReadyToOpen fallback event");
        assert!(saw_stopped, "expected AudioStateChanged stopped event");
        assert!(ctrl.current_playing().is_none());
        ctrl.stop();
    }
}
