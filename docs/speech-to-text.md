# Offline speech-to-text

MILI uses [TinyASR](https://github.com/dkaraush/tinyasr) for compact, on-device speech recognition.

## Current scope

- Language pack: Persian (fa).
- Input: microphone capture or an existing audio file.
- Recognition sample format: 16 kHz, mono, float32 PCM.
- Model: quantized INT4 TinyASR Persian model.
- Voice activity detection: Silero VAD.
- Output: recognized text, with optional word timestamps in JSON.
- Network: only required to download the model pack initially; inference is local.

Additional language packs are not exposed by the current MILI CLI yet.

## Install the model

~~~bash
mx speech install --pack fa
mx speech status
~~~

MILI downloads two compressed files from the pinned Hugging Face revision and verifies their SHA-256 hashes before extraction. The Persian archive is about 34.2 MiB and the VAD archive about 1.8 MiB; model files are not stored in Git:

- fa.tzf.gz: Persian recognizer.
- silero_vad.onnx.gz: voice activity detection model.

The extracted models are stored in:

~~~text
~/.local/share/nexus/models/tinyasr/
├── fa.tzf
└── silero_vad.onnx
~~~

The model directory is created with mode 0700; model files are mode 0600. Models are not committed to the MILI repository.

## Record from a microphone

~~~bash
mx listen
mx listen --duration 12
mx listen --duration 10 --language fa --json
~~~

The default duration is eight seconds. Allowed durations are 1–120 seconds. Capture uses the default ALSA input device via arecord, at 16 kHz, mono, signed 16-bit PCM.

Inspect available capture devices:

~~~bash
arecord -l
arecord -L
~~~

If the default input is not correct, configure the ALSA default device before running MILI. The current CLI does not yet expose an explicit device selector.

## Transcribe an audio file

~~~bash
mx transcribe ./recording.wav
mx transcribe ./voice-note.mp3 --language fa
mx transcribe ./meeting.flac --language fa --json
~~~

FFmpeg decodes the input and converts it to 16 kHz mono float32 PCM. The audio stream is fed to TinyASR in chunks; the decoder does not need to load an entire long recording into one audio buffer.

## JSON output

The --json option returns the standard MILI JSON envelope. The data object contains the language, transcript, and recognized words with start/end times:

~~~json
{
  "success": true,
  "data": {
    "language": "fa",
    "text": "نمونه متن تشخیص داده شده",
    "words": [
      { "text": "نمونه", "start": 0.2, "end": 0.7, "join": false }
    ]
  },
  "error": null,
  "metadata": {
    "version": "0.3.0",
    "runtime": "mili-cli"
  }
}
~~~

## Privacy model

- Audio is not uploaded to a cloud service.
- Microphone audio is streamed from arecord into MILI and held in process memory while it is transcribed.
- Existing audio files are read from the path you provide.
- MILI does not save raw microphone recordings.
- MILI does not automatically save transcripts into its memory database.
- If you redirect command output to a file, that file is your own explicit action.

## Troubleshooting

### Models are missing

Run mx speech install --pack fa and mx speech status.

### Download or checksum verification fails

Check network access to Hugging Face and retry the install. MILI refuses to install a model whose downloaded SHA-256 does not match the pinned value.

### FFmpeg is missing

Install it with sudo apt install ffmpeg.

### arecord is missing

Install ALSA utilities with sudo apt install alsa-utils.

### No microphone input

List capture devices with arecord -l, check Linux microphone permissions, and configure the ALSA default capture device. MILI currently records from ALSA's default device.

### Wrong language or empty output

The currently installed pack is Persian-only. Speak Persian clearly and ensure the microphone is receiving audio. Other languages require a matching pack and are not currently selectable in this MILI release.

## Implementation notes

The integration uses the Rust API from the upstream TinyASR source vendored under vendor/tinyasr. The upstream revision is recorded in vendor/tinyasr/UPSTREAM_REVISION. MILI keeps the third-party source separate from its own speech orchestration code in src/speech.rs.

MILI uses four TinyASR worker threads by default. This is a conservative CPU setting for the current desktop target; it can be tuned after real-device benchmarks.
