# راهنمای فارسی NEXUS

NEXUS یک محیط توسعه محلی و هوشمند برای لینوکس است. هدف آن فقط تغییر ظاهر ترمینال نیست؛ بلکه می‌خواهد تاریخچه قابل جست‌وجو، حافظه محلی، تحلیل خطا، پیشنهادهای هوشمند و ابزارهای صوتی را در یک هسته قابل توسعه جمع کند.

## نصب

پیش‌نیازها در اوبونتو:

~~~bash
sudo apt update
sudo apt install -y build-essential curl gzip ffmpeg alsa-utils zsh
~~~

ساخت و نصب:

~~~bash
cargo test --locked
cargo build --release --locked
install -Dm755 target/release/nx "$HOME/.local/bin/nx"
~~~

## تبدیل گفتار به متن

ابتدا مدل فارسی را فقط یک‌بار دانلود کن:

~~~bash
nx speech install --pack fa
nx speech status
~~~

ضبط از میکروفون برای ۸ ثانیه:

~~~bash
nx listen
nx listen --duration 15
~~~

تبدیل فایل صوتی:

~~~bash
nx transcribe ./voice-note.wav
nx transcribe ./meeting.mp3 --language fa --json
~~~

پردازش با TinyASR به‌صورت محلی انجام می‌شود. فایل صوتی ضبط‌شده توسط NEXUS ذخیره نمی‌شود و متن تشخیص‌داده‌شده هم خودکار وارد حافظه دستورات نمی‌شود.

## حافظه محلی

~~~bash
nx memory status
nx memory pause
nx memory resume
nx recall "cargo build"
nx why last
nx insights
~~~

پایگاه داده در مسیر زیر قرار دارد:

~~~text
~/.local/share/nexus/memory.db
~~~

## مستندات بیشتر

- [راهنمای اصلی انگلیسی](../README.md)
- [راهنمای گفتار به متن](speech-to-text.md)
- [معماری سیستم](architecture/system-overview.md)
- [حریم خصوصی و امنیت](privacy-and-security.md)
