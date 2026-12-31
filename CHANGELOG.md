# Changelog

## 0.4.0

- Complete the first substantial MILI shell-language expansion: `while`/`until`, `case`, functions, `return`, `shift`, implicit positional `for`, subshells, and brace groups.
- Add here-documents (`<<`, `<<-`) with quoted-delimiter behavior and variable/command expansion.
- Add integer arithmetic expansion and common parameter defaults, assignment, alternate-value, and length operators.
- Add stderr-to-stdout duplication (`2>&1`) and correct single-pass command expansion for external commands.
- Add regression coverage for loop-control status isolation, positional parameters, terminal behavior, and here-document processing.
- Keep the account login shell unchanged pending final compatibility and SSH validation.

## 0.3.0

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
