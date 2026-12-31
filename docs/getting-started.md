# Getting started

## Build

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils zsh
git clone https://github.com/milad014/nexus-shell.git
cd nexus-shell
cargo test --locked
cargo build --release --locked
install -Dm755 target/release/mx "$HOME/.local/bin/mx"
~~~

Add $HOME/.local/bin to PATH if it is not already present.

## First-run checks

~~~bash
mx doctor
mx
mx plugin install history autocomplete autosuggestions syntax-highlighting
mx memory status
mx speech status
mx daemon start
mx daemon status
~~~

Launching mx in a terminal opens the split-pane workspace. Use Ctrl+P for the Command Palette, Ctrl+B to split a pane, and Ctrl+Tab to switch panes. Run mx shell for the line-oriented shell.

## Enable Zsh integration

Add this to ~/.zshrc:

~~~zsh
source "$HOME/Projects/nexus-shell/shell/zsh/mili.zsh"
~~~

Change the path to the directory where you cloned MILI.

## Try local memory

~~~bash
mx memory add --kind note --title "First note" --content "MILI local memory is working."
mx recall "First note"
~~~

## Try speech recognition

~~~bash
mx speech install --pack fa
mx listen --duration 8
~~~

The first model download requires internet access. Subsequent transcription runs locally.

## Stop the runtime

~~~bash
mx daemon stop
~~~
