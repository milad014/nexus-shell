# Getting started

## Build

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils zsh
git clone https://github.com/milad014/nexus-shell.git
cd nexus-shell
cargo test --locked
cargo build --release --locked
install -Dm755 target/release/nx "$HOME/.local/bin/nx"
~~~

Add $HOME/.local/bin to PATH if it is not already present.

## First-run checks

~~~bash
nx doctor
nx memory status
nx speech status
nx daemon start
nx daemon status
~~~

## Enable Zsh integration

Add this to ~/.zshrc:

~~~zsh
source "$HOME/Projects/nexus-shell/shell/zsh/nexus.zsh"
~~~

Change the path to the directory where you cloned NEXUS.

## Try local memory

~~~bash
nx memory add --kind note --title "First note" --content "NEXUS local memory is working."
nx recall "First note"
~~~

## Try speech recognition

~~~bash
nx speech install --pack fa
nx listen --duration 8
~~~

The first model download requires internet access. Subsequent transcription runs locally.

## Stop the runtime

~~~bash
nx daemon stop
~~~
