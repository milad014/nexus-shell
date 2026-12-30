# Third-party notices

NEXUS includes or uses the following third-party components. Their licenses remain applicable to those components.

## TinyASR

- Project: https://github.com/dkaraush/tinyasr
- Copyright: TinyASR contributors
- License: Apache License 2.0
- Vendored source: vendor/tinyasr/
- Upstream revision: see vendor/tinyasr/UPSTREAM_REVISION
- The upstream LICENSE file is retained in vendor/tinyasr/LICENSE.

NEXUS keeps the upstream TinyASR source separate from its own integration code. No changes to upstream TinyASR source files are intended.

## TinyASR model assets

- Publisher: https://huggingface.co/TelegramMessenger/TinyASR
- Persian recognizer: models/fa.tzf.gz
- License: Apache License 2.0, according to the upstream model repository.
- The model is downloaded by the user during nx speech install; it is not included in this source repository.
- The model repository documents training data based primarily on YODAS v3 (CC BY 3.0). See the upstream model card for dataset provenance and attribution.

## Silero VAD

- Project: https://github.com/snakers4/silero-vad
- Model asset: silero_vad.onnx.gz, distributed with the TinyASR model pack.
- License: MIT, according to the TinyASR upstream documentation.
- The model is downloaded by the user during nx speech install; it is not included in this source repository.

## Runtime tools

NEXUS may invoke the following system-installed programs:
- FFmpeg for audio decoding and resampling.
- ALSA arecord for microphone capture.
- curl, gzip, and sha256sum for verified model installation.

These are not vendored or redistributed by this repository. Install them using your Linux distribution's package manager and follow their respective licenses.
