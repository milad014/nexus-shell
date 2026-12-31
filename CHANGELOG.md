# Changelog

## 0.3.0

- Extend the shell grammar with `while` loops, `break`, `continue`, `case`/`esac` pattern selection, and expandable/literal here-documents with quote-sensitive delimiter behavior.
- Add POSIX-style shell function definitions with positional arguments, `return`, and `shift`.
- Expand shell parser, runtime, and CLI integration coverage.
- Add offline Persian speech-to-text powered by TinyASR.
- Add verified model installation with pinned Hugging Face revision and SHA-256 checks.
- Add microphone capture through ALSA arecord.
- Add audio-file transcription through FFmpeg.
- Add JSON output with word-level timestamps.
- Vendor TinyASR source at a recorded upstream revision under its Apache-2.0 license.
- Add public-project documentation, architecture notes, privacy guidance, contribution guide, and CI.

## 0.2.0

- Add local SQLite memory and adaptive command insights.
- Add persistent per-user Agent Runtime over a Unix domain socket.
- Add JSON-RPC memory methods.
